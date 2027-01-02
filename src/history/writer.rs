//! Dedicated background writer thread owning the sole read-write SQLite
//! connection. Separates bounded non-blocking frame submission from reliable
//! control commands (`Reconfigure`, `Clear`, `Flush`, `Stop`), releases the
//! writer lock when disabled, and degrades gracefully on DB/disk errors.
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};

use rusqlite::Connection;

use super::{
    model::{GapMarker, HistoryConfig, HistoryStatus, SystemFrame, WriterMode},
    retention,
    storage::{self, LockResult, WriterLock},
};

const MAX_QUEUED_FRAMES: usize = 128;

enum ControlMsg {
    Reconfigure(HistoryConfig),
    Clear {
        generation: u64,
        ack: SyncSender<Result<(), String>>,
    },
    Flush {
        ack: SyncSender<()>,
    },
    Stop,
}

#[derive(Default)]
struct WriterQueue {
    frames: VecDeque<(u64, Box<SystemFrame>)>,
    gaps: VecDeque<(u64, GapMarker)>,
    controls: VecDeque<ControlMsg>,
    closed: bool,
}

#[derive(Clone)]
pub struct WriterHandle {
    queue: Arc<(Mutex<WriterQueue>, Condvar)>,
    clear_gen: Arc<AtomicU64>,
    status: Arc<RwLock<HistoryStatus>>,
    dropped: Arc<AtomicU64>,
}

pub struct WriterGuard {
    pub handle: WriterHandle,
    thread: Option<JoinHandle<()>>,
}

impl WriterGuard {
    pub fn shutdown(mut self, timeout: Duration) {
        let (ack_tx, ack_rx) = sync_channel(1);
        self.handle.push_control(ControlMsg::Flush { ack: ack_tx });
        let _ = ack_rx.recv_timeout(timeout);
        self.handle.push_control(ControlMsg::Stop);
        if let Some(handle) = self.thread.take() {
            crate::common::join_until(handle, std::time::Instant::now() + timeout);
        }
    }
}

impl WriterHandle {
    fn push_control(&self, msg: ControlMsg) {
        let (lock, cv) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        if q.closed {
            return;
        }
        q.controls.push_back(msg);
        cv.notify_one();
    }

    /// Non-blocking enqueue. Never blocks sampling or rendering.
    pub fn submit_frame(&self, frame: SystemFrame) -> bool {
        let generation = self.clear_gen.load(Ordering::Acquire);
        let (lock, cv) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        if q.closed || q.frames.len() >= MAX_QUEUED_FRAMES {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        q.frames.push_back((generation, Box::new(frame)));
        cv.notify_one();
        true
    }

    /// Non-blocking enqueue of an explicit gap marker.
    pub fn submit_gap(&self, gap: GapMarker) {
        if gap.end_ms <= gap.start_ms {
            return;
        }
        let generation = self.clear_gen.load(Ordering::Acquire);
        let (lock, cv) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        if q.closed || q.gaps.len() >= MAX_QUEUED_FRAMES {
            return;
        }
        q.gaps.push_back((generation, gap));
        cv.notify_one();
    }

    pub fn reconfigure(&self, config: HistoryConfig) {
        self.push_control(ControlMsg::Reconfigure(config));
    }

    /// Advances the clear generation and purges queued frames immediately
    /// under lock so previously queued frames can never write back after clear.
    pub fn clear(&self, timeout: Duration) -> Result<(), String> {
        let generation = self
            .clear_gen
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let (ack_tx, ack_rx) = sync_channel(1);
        {
            let (lock, cv) = &*self.queue;
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed {
                return Err("writer unavailable".to_owned());
            }
            q.frames.clear();
            q.gaps.clear();
            q.controls.push_back(ControlMsg::Clear {
                generation,
                ack: ack_tx,
            });
            cv.notify_one();
        }
        ack_rx
            .recv_timeout(timeout)
            .map_err(|_| "clear timed out".to_owned())?
    }

    pub fn status(&self) -> HistoryStatus {
        let mut s = self
            .status
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        s.dropped_samples = s
            .dropped_samples
            .saturating_add(self.dropped.load(Ordering::Relaxed));
        s
    }

    pub fn add_dropped(&self, count: u64) {
        if count > 0 {
            self.dropped.fetch_add(count, Ordering::Relaxed);
        }
    }

    pub fn reset_dropped(&self) {
        self.dropped.store(0, Ordering::Relaxed);
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Spawns the history writer thread targeting `db_path`.
pub fn spawn_writer(db_path: PathBuf, config: HistoryConfig) -> WriterGuard {
    let queue = Arc::new((Mutex::new(WriterQueue::default()), Condvar::new()));
    let clear_gen = Arc::new(AtomicU64::new(0));
    let dropped = Arc::new(AtomicU64::new(0));
    let status = Arc::new(RwLock::new(HistoryStatus {
        enabled: config.enabled,
        mode: if config.enabled {
            WriterMode::Writing
        } else {
            WriterMode::Disabled
        },
        db_path: Some(db_path.clone()),
        max_size_bytes: config.max_size_bytes(),
        ..HistoryStatus::default()
    }));

    let handle = WriterHandle {
        queue: queue.clone(),
        clear_gen: clear_gen.clone(),
        status: status.clone(),
        dropped,
    };

    let thread = thread::Builder::new()
        .name("history-writer".into())
        .spawn(move || run_writer(db_path, config, queue, clear_gen, status))
        .ok();

    WriterGuard { handle, thread }
}

struct WriterState {
    db_path: PathBuf,
    config: HistoryConfig,
    lock: Option<WriterLock>,
    conn: Option<Connection>,
    mode: WriterMode,
    owner_pid: Option<u32>,
    last_error: Option<String>,
    quota_paused: bool,
    commits_since_maint: usize,
}

impl WriterState {
    fn close_writer(&mut self) {
        if let Some(conn) = self.conn.take() {
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
        }
        self.lock = None;
        self.owner_pid = None;
        self.quota_paused = false;
    }

    fn open_if_needed(&mut self) {
        if !self.config.enabled {
            self.close_writer();
            self.mode = WriterMode::Disabled;
            return;
        }
        if self.conn.is_some() {
            return;
        }
        let dir = self.db_path.parent().unwrap_or(self.db_path.as_path());
        match storage::acquire_writer_lock(dir) {
            LockResult::Acquired(lock) => {
                self.lock = Some(lock);
                self.owner_pid = Some(std::process::id());
                match storage::open_rw(&self.db_path) {
                    Ok(conn) => {
                        self.conn = Some(conn);
                        self.mode = WriterMode::Writing;
                        self.last_error = None;
                        self.run_maintenance();
                    }
                    Err(err) => {
                        self.mode = WriterMode::ReadOnlyError;
                        self.last_error = Some(err.to_string());
                        tracing::warn!(%err, path = %self.db_path.display(), "history DB open failed; keeping live monitoring active");
                    }
                }
            }
            LockResult::Busy(owner) => {
                self.lock = None;
                self.owner_pid = owner;
                self.mode = WriterMode::ReadOnlyOtherWriter;
                self.last_error = None;
                tracing::info!(
                    ?owner,
                    "history directory locked by another writer; opening read-only"
                );
            }
            LockResult::Failed(err) => {
                self.lock = None;
                self.mode = WriterMode::ReadOnlyError;
                self.last_error = Some(err.to_string());
                tracing::warn!(%err, "history lock acquisition failed");
            }
        }
    }

    fn refresh_status(&self, shared: &Arc<RwLock<HistoryStatus>>) {
        let storage_bytes = storage::measure_storage_bytes(&self.db_path);
        let range = self
            .conn
            .as_ref()
            .and_then(|c| storage::db_range(c).ok().flatten())
            .or_else(|| {
                self.db_path
                    .exists()
                    .then(|| {
                        storage::open_ro(&self.db_path)
                            .ok()
                            .and_then(|c| storage::db_range(&c).ok().flatten())
                    })
                    .flatten()
            });
        let mut s = shared.write().unwrap_or_else(|e| e.into_inner());
        s.enabled = self.config.enabled;
        s.mode = if !self.config.enabled {
            WriterMode::Disabled
        } else if self.quota_paused && self.mode == WriterMode::Writing {
            WriterMode::QuotaPaused
        } else {
            self.mode
        };
        s.db_path = Some(self.db_path.clone());
        s.storage_bytes = storage_bytes;
        s.max_size_bytes = self.config.max_size_bytes();
        s.range_start_ms = range.map(|(a, _)| a);
        s.range_end_ms = range.map(|(_, b)| b);
        s.owner_pid = self.owner_pid;
        s.last_error.clone_from(&self.last_error);
    }

    fn commit_gap(&mut self, gap: GapMarker) {
        if !self.config.enabled || self.mode != WriterMode::Writing || self.quota_paused {
            return;
        }
        let Some(conn) = self.conn.as_ref() else {
            return;
        };
        if let Err(err) = storage::write_gap(conn, gap) {
            tracing::warn!(%err, "history gap write failed");
        }
    }

    fn commit(&mut self, frame: &SystemFrame) {
        if !self.config.enabled || self.mode != WriterMode::Writing || self.quota_paused {
            return;
        }
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        match storage::write_frame(conn, frame) {
            Ok(()) => {
                self.last_error = None;
                self.commits_since_maint += 1;
                if self.commits_since_maint >= 60 {
                    self.run_maintenance();
                }
            }
            Err(err) => {
                let text = err.to_string();
                let is_corrupt = matches!(
                    err.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
                );
                let is_full =
                    matches!(err.sqlite_error_code(), Some(rusqlite::ErrorCode::DiskFull));
                self.last_error = Some(text);
                if is_corrupt {
                    self.mode = WriterMode::ReadOnlyError;
                    self.conn = None;
                } else if is_full {
                    self.quota_paused = true;
                }
                tracing::warn!(%err, is_corrupt, is_full, "history write failed");
            }
        }
    }

    fn run_maintenance(&mut self) {
        self.commits_since_maint = 0;
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        let now = now_ms();
        if let Err(err) = retention::downsample_expired(conn, now, self.config, 60) {
            tracing::warn!(%err, "history downsample failed");
        }
        match retention::enforce_retention(conn, &self.db_path, now, self.config) {
            Ok(res) => {
                self.quota_paused = res.over_limit;
                if res.over_limit {
                    self.last_error = Some("storage quota exceeded".to_owned());
                } else if self.last_error.as_deref() == Some("storage quota exceeded") {
                    self.last_error = None;
                }
            }
            Err(err) => {
                tracing::warn!(%err, "history retention failed");
            }
        }
    }

    fn clear(&mut self) -> Result<(), String> {
        let Some(conn) = self.conn.as_ref() else {
            return match self.mode {
                WriterMode::ReadOnlyOtherWriter => Err("locked by another instance".to_owned()),
                WriterMode::Disabled => {
                    let dir = self.db_path.parent().unwrap_or(self.db_path.as_path());
                    match storage::acquire_writer_lock(dir) {
                        LockResult::Acquired(_lock) => {
                            if !self.db_path.exists() {
                                return Ok(());
                            }
                            let conn =
                                storage::open_rw(&self.db_path).map_err(|e| e.to_string())?;
                            storage::clear_all(&conn).map_err(|e| e.to_string())?;
                            self.quota_paused = false;
                            self.last_error = None;
                            Ok(())
                        }
                        LockResult::Busy(_) => Err("locked by another instance".to_owned()),
                        LockResult::Failed(e) => Err(e.to_string()),
                    }
                }
                _ => Err(self
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "history unavailable".to_owned())),
            };
        };
        storage::clear_all(conn).map_err(|e| e.to_string())?;
        self.quota_paused = false;
        self.last_error = None;
        Ok(())
    }
}

enum NextWork {
    Control(ControlMsg),
    Frame(u64, Box<SystemFrame>),
    Gap(u64, GapMarker),
}

fn pop_next(queue: &(Mutex<WriterQueue>, Condvar)) -> NextWork {
    let (lock, cv) = queue;
    let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        // Prioritize Clear/Reconfigure ahead of stale data frames, while letting
        // Flush/Stop drain queued frames first so shutdown persists everything.
        if let Some(front) = q.controls.front() {
            let urgent = matches!(front, ControlMsg::Clear { .. } | ControlMsg::Reconfigure(_));
            if urgent || (q.frames.is_empty() && q.gaps.is_empty()) {
                return NextWork::Control(q.controls.pop_front().unwrap());
            }
        }
        if let Some((gen_id, gap)) = q.gaps.pop_front() {
            return NextWork::Gap(gen_id, gap);
        }
        if let Some((gen_id, frame)) = q.frames.pop_front() {
            return NextWork::Frame(gen_id, frame);
        }
        q = cv.wait(q).unwrap_or_else(|e| e.into_inner());
    }
}

fn run_writer(
    db_path: PathBuf,
    config: HistoryConfig,
    queue: Arc<(Mutex<WriterQueue>, Condvar)>,
    clear_gen: Arc<AtomicU64>,
    shared_status: Arc<RwLock<HistoryStatus>>,
) {
    let mut state = WriterState {
        db_path,
        config,
        lock: None,
        conn: None,
        mode: WriterMode::Disabled,
        owner_pid: None,
        last_error: None,
        quota_paused: false,
        commits_since_maint: 0,
    };
    state.open_if_needed();
    state.refresh_status(&shared_status);

    loop {
        match pop_next(&queue) {
            NextWork::Gap(generation, gap) => {
                if generation != clear_gen.load(Ordering::Acquire) {
                    continue;
                }
                state.commit_gap(gap);
            }
            NextWork::Frame(generation, frame) => {
                if generation != clear_gen.load(Ordering::Acquire) {
                    continue;
                }
                state.commit(&frame);
                state.refresh_status(&shared_status);
            }
            NextWork::Control(ControlMsg::Reconfigure(next)) => {
                let was_enabled = state.config.enabled;
                state.config = next;
                if next.enabled && !was_enabled {
                    state.open_if_needed();
                } else if !next.enabled {
                    state.close_writer();
                    state.mode = WriterMode::Disabled;
                } else {
                    state.run_maintenance();
                }
                state.refresh_status(&shared_status);
            }
            NextWork::Control(ControlMsg::Clear { generation, ack }) => {
                let res = if generation == clear_gen.load(Ordering::Acquire) {
                    state.clear()
                } else {
                    Ok(())
                };
                state.refresh_status(&shared_status);
                let _ = ack.try_send(res);
            }
            NextWork::Control(ControlMsg::Flush { ack }) => {
                if let Some(conn) = state.conn.as_ref() {
                    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
                }
                state.refresh_status(&shared_status);
                let _ = ack.try_send(());
            }
            NextWork::Control(ControlMsg::Stop) => break,
        }
    }

    {
        let (lock, _) = &*queue;
        lock.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
    }
    state.close_writer();
    state.refresh_status(&shared_status);
}

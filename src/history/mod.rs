//! Automatic resource history: bounded ingestion, in-memory recent buffer,
//! watermarked half-open window aggregation, round-robin process ranking,
//! SQLite persistence, retention/downsampling, and async read-only queries.
pub mod aggregate;
pub mod collector;
pub mod model;
pub mod query;
pub mod ranking;
pub mod recent;
pub mod retention;
pub mod storage;
pub mod writer;

use std::{
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};

pub use model::{
    GapMarker, GapReason, Granularity, HistoryConfig, HistoryStatus, MetricKind, RawEvent,
    RawSource, WriterMode, ZOOM_PRESETS_MS,
};
pub use query::{
    DetailScope, InstantSnapshot, IntervalStats, OverlayTarget, ProcessGroupStats,
    ProcessSnapshotRow, QueryRequest, QueryResponse,
};

use aggregate::WindowAssembler;
use collector::Collector;
use query::QueryRunner;
use recent::RecentBuffer;
use writer::{WriterGuard, WriterHandle};

#[derive(Default)]
struct QueryInbox {
    pending: Option<QueryRequest>,
    invalidate: bool,
    stop: bool,
}

struct IngestPipeline {
    config: HistoryConfig,
    collector: Collector,
    assembler: WindowAssembler,
    disabled_at_ms: Option<i64>,
}

/// Top-level coordinator running two dedicated background threads (writer +
/// query) plus a synchronous, lock-guarded ingestion pipeline driven directly
/// by the app's single sample-feed consumer thread (no redundant bridge hop).
pub struct HistoryService {
    db_path: Option<PathBuf>,
    recent: Arc<RwLock<RecentBuffer>>,
    pipeline: Arc<Mutex<IngestPipeline>>,
    query_inbox: Arc<(Mutex<QueryInbox>, Condvar)>,
    latest_result: Arc<Mutex<Option<QueryResponse>>>,
    latest_seq: Arc<AtomicU64>,
    writer: WriterGuard,
    query_thread: Option<JoinHandle<()>>,
    paused: Arc<AtomicBool>,
    config: Arc<RwLock<HistoryConfig>>,
}

#[derive(Clone)]
pub struct IngestHandle {
    pipeline: Arc<Mutex<IngestPipeline>>,
    recent: Arc<RwLock<RecentBuffer>>,
    writer: WriterHandle,
    paused: Arc<AtomicBool>,
    config: Arc<RwLock<HistoryConfig>>,
}

impl IngestHandle {
    pub fn config(&self) -> HistoryConfig {
        *self.config.read().unwrap_or_else(|e| e.into_inner())
    }

    /// Processes a projected sample event synchronously on the caller's thread
    /// (the app's sample feed consumer), updating `RecentBuffer` and submitting
    /// any sealed frames to the non-blocking writer queue.
    pub fn push_event(&self, event: RawEvent) {
        if self.paused.load(Ordering::Acquire) {
            return;
        }
        let mut pipe = self.pipeline.lock().unwrap_or_else(|e| e.into_inner());
        if !pipe.config.enabled {
            return;
        }
        if let Some(accepted) = pipe.collector.accept(event) {
            let emitted = pipe.assembler.ingest(&accepted);
            let gap = accepted.gap;
            drop(pipe);
            if let Some(g) = gap {
                self.writer.submit_gap(g);
            }
            for frame in emitted {
                self.writer.submit_frame(frame);
            }
            self.recent
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .push(accepted);
        }
    }

    pub fn record_dropped(&self, count: u64) {
        if count == 0 {
            return;
        }
        self.writer.add_dropped(count);
        self.pipeline
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .assembler
            .add_dropped(count);
        self.recent
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .record_dropped(count);
    }
}

fn wall_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn new_session_id() -> String {
    let ts = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{ts:x}-{}", std::process::id())
}

impl HistoryService {
    pub fn start(config: HistoryConfig) -> Self {
        let db_path = storage::default_db_path();
        Self::start_at(db_path, config)
    }

    pub fn start_at(db_path: Option<PathBuf>, config: HistoryConfig) -> Self {
        let effective_db = db_path.unwrap_or_else(|| PathBuf::from("history.sqlite"));
        let session_id = new_session_id();
        let recent = Arc::new(RwLock::new(RecentBuffer::new(
            session_id.clone(),
            config.recent_ms(),
        )));
        let paused = Arc::new(AtomicBool::new(!config.enabled));
        let writer = writer::spawn_writer(effective_db.clone(), config);
        let pipeline = Arc::new(Mutex::new(IngestPipeline {
            config,
            collector: Collector::new(session_id.clone()),
            assembler: WindowAssembler::new(session_id, config.interval_ms(), config.process_limit),
            disabled_at_ms: (!config.enabled).then(wall_now_ms),
        }));

        let query_inbox = Arc::new((Mutex::new(QueryInbox::default()), Condvar::new()));
        let latest_result: Arc<Mutex<Option<QueryResponse>>> = Arc::new(Mutex::new(None));
        let latest_seq = Arc::new(AtomicU64::new(0));
        let inbox_for_q = query_inbox.clone();
        let result_for_q = latest_result.clone();
        let latest_for_q = latest_seq.clone();
        let recent_for_q = recent.clone();
        let db_for_q = Some(effective_db.clone());
        let query_thread = thread::Builder::new()
            .name("history-query".into())
            .spawn(move || {
                let mut runner = QueryRunner::new(db_for_q);
                let (lock, cv) = &*inbox_for_q;
                loop {
                    let (req, invalidate, stop) = {
                        let mut inbox = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while inbox.pending.is_none() && !inbox.invalidate && !inbox.stop {
                            inbox = cv.wait(inbox).unwrap_or_else(|e| e.into_inner());
                        }
                        let stop = inbox.stop;
                        let inv = std::mem::take(&mut inbox.invalidate);
                        let req = if stop { None } else { inbox.pending.take() };
                        (req, inv, stop)
                    };
                    if stop {
                        break;
                    }
                    if invalidate {
                        runner.invalidate();
                    }
                    if let Some(req) = req {
                        if req.seq < latest_for_q.load(Ordering::Acquire) {
                            continue;
                        }
                        let resp = runner.execute(&recent_for_q, &req);
                        if req.seq >= latest_for_q.load(Ordering::Acquire) {
                            *result_for_q.lock().unwrap_or_else(|e| e.into_inner()) = Some(resp);
                        }
                    }
                }
            })
            .ok();

        Self {
            db_path: Some(effective_db),
            recent,
            pipeline,
            query_inbox,
            latest_result,
            latest_seq,
            writer,
            query_thread,
            paused,
            config: Arc::new(RwLock::new(config)),
        }
    }

    pub fn ingest_handle(&self) -> IngestHandle {
        IngestHandle {
            pipeline: self.pipeline.clone(),
            recent: self.recent.clone(),
            writer: self.writer.handle.clone(),
            paused: self.paused.clone(),
            config: self.config.clone(),
        }
    }

    pub fn reconfigure(&self, next: HistoryConfig) {
        *self.config.write().unwrap_or_else(|e| e.into_inner()) = next;
        self.paused.store(!next.enabled, Ordering::Release);
        let (flushed, disabled_gap) = {
            let mut pipe = self.pipeline.lock().unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            let mut gap = None;
            if !next.enabled && pipe.config.enabled {
                out.extend(pipe.assembler.flush_partial());
                pipe.collector.new_segment();
                pipe.disabled_at_ms = Some(wall_now_ms());
            } else if next.enabled && !pipe.config.enabled {
                if let Some(start_ms) = pipe.disabled_at_ms.take() {
                    let end_ms = wall_now_ms();
                    if end_ms > start_ms {
                        gap = Some(GapMarker {
                            start_ms,
                            end_ms,
                            reason: GapReason::Disabled,
                        });
                    }
                }
                pipe.collector.new_segment();
            }
            out.extend(
                pipe.assembler
                    .reconfigure(next.interval_ms(), next.process_limit),
            );
            pipe.config = next;
            (out, gap)
        };
        for frame in flushed {
            self.writer.handle.submit_frame(frame);
        }
        {
            let mut buf = self.recent.write().unwrap_or_else(|e| e.into_inner());
            buf.set_max_span_ms(next.recent_ms());
            if let Some(g) = disabled_gap {
                buf.record_gap(g);
            }
        }
        self.writer.handle.reconfigure(next);
        if let Some(g) = disabled_gap {
            self.writer.handle.submit_gap(g);
        }
    }

    /// Submits an async query; assigns and returns the monotonic request sequence
    /// so UI state shares a single source of truth for discarding stale responses.
    /// Uses a latest-slot mailbox so rapid bursts never drop the newest request.
    pub fn request_query(&self, mut req: QueryRequest) -> u64 {
        let (lock, cv) = &*self.query_inbox;
        let mut inbox = lock.lock().unwrap_or_else(|e| e.into_inner());
        let seq = self
            .latest_seq
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        req.seq = seq;
        inbox.pending = Some(req);
        cv.notify_one();
        seq
    }

    /// Polls for the newest completed query response matching the latest issued `seq`.
    pub fn try_query_result(&self) -> Option<QueryResponse> {
        let target = self.latest_seq.load(Ordering::Acquire);
        let mut slot = self.latest_result.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|r| r.seq >= target) {
            slot.take()
        } else {
            None
        }
    }

    /// Closes the query thread's read-only SQLite connection to release page
    /// cache memory after leaving the History tab. Reopened lazily on next query.
    pub fn release_query_cache(&self) {
        let (lock, cv) = &*self.query_inbox;
        let mut inbox = lock.lock().unwrap_or_else(|e| e.into_inner());
        inbox.invalidate = true;
        cv.notify_one();
    }

    /// Returns current history status merged with in-memory recent range.
    pub fn status(&self) -> HistoryStatus {
        let mut status = self.writer.handle.status();
        let (recent_range, recent_dropped) = {
            let buf = self.recent.read().unwrap_or_else(|e| e.into_inner());
            (buf.range(), buf.dropped())
        };
        status.dropped_samples = status.dropped_samples.max(recent_dropped);
        if let Some((rs, re)) = recent_range {
            status.range_start_ms = Some(status.range_start_ms.map_or(rs, |s| s.min(rs)));
            status.range_end_ms = Some(status.range_end_ms.map_or(re, |e| e.max(re)));
        }
        status.db_path = status.db_path.or_else(|| self.db_path.clone());
        status
    }

    /// Synchronously resets the ingest pipeline and in-memory cache, clears
    /// pending writer frames, wipes SQLite, and invalidates the RO query handle.
    pub fn clear(&self, readonly: bool) -> Result<(), String> {
        if readonly {
            return Err("readonly".to_owned());
        }
        {
            let mut pipe = self.pipeline.lock().unwrap_or_else(|e| e.into_inner());
            pipe.assembler.discard();
            pipe.collector.reset();
        }
        self.recent
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.writer.handle.reset_dropped();
        let result = self.writer.handle.clear(Duration::from_secs(5));
        self.release_query_cache();
        result
    }

    /// Bounded graceful shutdown: flushes partial active windows synchronously
    /// and drains the writer thread within a bounded deadline.
    pub fn shutdown(mut self) {
        let deadline = std::time::Instant::now() + Duration::from_millis(800);
        let flushed = {
            let mut pipe = self.pipeline.lock().unwrap_or_else(|e| e.into_inner());
            pipe.assembler.flush_partial()
        };
        for frame in flushed {
            self.writer.handle.submit_frame(frame);
        }
        {
            let (lock, cv) = &*self.query_inbox;
            let mut inbox = lock.lock().unwrap_or_else(|e| e.into_inner());
            inbox.stop = true;
            inbox.pending = None;
            cv.notify_one();
        }
        if let Some(t) = self.query_thread.take() {
            crate::common::join_until(t, deadline);
        }
        let remaining = deadline
            .saturating_duration_since(std::time::Instant::now())
            .max(Duration::from_millis(200));
        self.writer.shutdown(remaining);
    }
}

#[cfg(test)]
mod tests;

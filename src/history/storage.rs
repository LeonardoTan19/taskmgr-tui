//! SQLite persistence layer for automatic resource history.
//! Schema v1 uses four core tables (`system_samples`, `device_samples`,
//! `process_instances`, `process_samples`) plus session metadata, with a
//! per-directory exclusive lock file so only one TUI writes at a time.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use super::model::{
    Coverage, DeviceFrame, DeviceKind, GapMarker, GapReason, Granularity, MetricKind, ProcessFrame,
    Stat, SystemFrame,
};

pub const SCHEMA_VERSION: i64 = 1;
pub const DB_FILE_NAME: &str = "history.sqlite";
pub const LOCK_FILE_NAME: &str = "history.lock";

pub fn default_history_dir() -> Option<PathBuf> {
    crate::common::data_dir().map(|d| d.join("history"))
}

pub fn default_db_path() -> Option<PathBuf> {
    default_history_dir().map(|d| d.join(DB_FILE_NAME))
}

/// Exclusive per-directory writer lock. Released when dropped.
pub struct WriterLock {
    _file: File,
}

pub enum LockResult {
    Acquired(WriterLock),
    Busy(Option<u32>),
    Failed(io::Error),
}

pub fn acquire_writer_lock(dir: &Path) -> LockResult {
    if let Err(err) = fs::create_dir_all(dir) {
        return LockResult::Failed(err);
    }
    let path = dir.join(LOCK_FILE_NAME);
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = match opts.open(&path) {
        Ok(f) => f,
        Err(err) => return LockResult::Failed(err),
    };

    match try_lock_exclusive(&file) {
        Ok(true) => {
            let pid = std::process::id();
            let _ = file.set_len(0);
            let _ = file.seek(SeekFrom::Start(0));
            let _ = write!(file, "{pid}");
            let _ = file.flush();
            LockResult::Acquired(WriterLock { _file: file })
        }
        Ok(false) => {
            let mut text = String::new();
            let _ = file.seek(SeekFrom::Start(0));
            let _ = file.read_to_string(&mut text);
            let owner = text.trim().parse::<u32>().ok();
            LockResult::Busy(owner)
        }
        Err(err) => LockResult::Failed(err),
    }
}

#[cfg(unix)]
fn try_lock_exclusive(file: &File) -> io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: valid file descriptor owned by `file`.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    if err.kind() == io::ErrorKind::WouldBlock || err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(false)
    } else {
        Err(err)
    }
}

#[cfg(windows)]
fn try_lock_exclusive(file: &File) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::ERROR_LOCK_VIOLATION,
        Storage::FileSystem::{LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx},
        System::IO::OVERLAPPED,
    };
    // Lock a byte well past the PID text at offset 0 so other instances can
    // still read the owner PID on Windows, where byte-range locks are mandatory.
    let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
    overlapped.Anonymous.Anonymous.Offset = 0x1000;
    // SAFETY: valid handle owned by `file`, OVERLAPPED selects offset 0x1000.
    let ok = unsafe {
        LockFileEx(
            file.as_raw_handle() as _,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if ok != 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) {
        Ok(false)
    } else {
        Err(err)
    }
}

/// Measures the database file plus SQLite WAL/SHM/journal sidecar files.
pub fn measure_storage_bytes(db_path: &Path) -> u64 {
    let base = db_path.as_os_str().to_string_lossy();
    let mut total = 0u64;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let p = PathBuf::from(format!("{base}{suffix}"));
        if let Ok(meta) = fs::metadata(&p) {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// Opens the database read-write and initializes schema v1 if needed.
/// Never overwrites or truncates a corrupt file.
pub fn open_rw(db_path: &Path) -> rusqlite::Result<Connection> {
    if let Some(parent) = db_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let conn = Connection::open(db_path)?;
    conn.busy_timeout(Duration::from_millis(2000))?;
    // Verify the file is readable SQLite before modifying pragmas.
    let version: i64 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Integer,
            format!("unsupported history schema version {version}").into(),
        ));
    }
    if version == 0 {
        let _ = conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;");
    }
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;",
    )?;
    init_schema(&conn)?;
    Ok(conn)
}

/// Opens the database in strict read-only query mode (for the query thread and
/// secondary instances). Prefers RW open + `PRAGMA query_only = ON` so SQLite
/// can safely attach/recover WAL `-shm` files even when no writer is active,
/// falling back to `SQLITE_OPEN_READ_ONLY` on read-only filesystems.
pub fn open_ro(db_path: &Path) -> rusqlite::Result<Connection> {
    let rw_flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let ro_flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = match Connection::open_with_flags(db_path, rw_flags) {
        Ok(c) => c,
        Err(_) => Connection::open_with_flags(db_path, ro_flags)?,
    };
    conn.busy_timeout(Duration::from_millis(1000))?;
    conn.execute_batch("PRAGMA query_only = ON;")?;
    let _: i64 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
    Ok(conn)
}

fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sessions (
            session_id TEXT PRIMARY KEY,
            started_at_ms INTEGER NOT NULL,
            pid INTEGER NOT NULL,
            schema_version INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS system_samples (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            segment_id INTEGER NOT NULL,
            granularity INTEGER NOT NULL,
            window_start_ms INTEGER NOT NULL,
            window_end_ms INTEGER NOT NULL,
            recorded_ms INTEGER NOT NULL,
            expected_ms INTEGER NOT NULL,
            partial INTEGER NOT NULL,
            dropped INTEGER NOT NULL,
            cpu_sum REAL, cpu_count INTEGER, cpu_max REAL, cpu_max_at_ms INTEGER,
            mem_sum REAL, mem_count INTEGER, mem_max REAL, mem_max_at_ms INTEGER,
            mem_total INTEGER NOT NULL,
            swap_sum REAL, swap_count INTEGER, swap_max REAL, swap_max_at_ms INTEGER,
            swap_total INTEGER NOT NULL,
            disk_r_sum REAL, disk_r_count INTEGER, disk_r_max REAL, disk_r_max_at_ms INTEGER,
            disk_w_sum REAL, disk_w_count INTEGER, disk_w_max REAL, disk_w_max_at_ms INTEGER,
            disk_t_sum REAL, disk_t_count INTEGER, disk_t_max REAL, disk_t_max_at_ms INTEGER,
            net_rx_sum REAL, net_rx_count INTEGER, net_rx_max REAL, net_rx_max_at_ms INTEGER,
            net_tx_sum REAL, net_tx_count INTEGER, net_tx_max REAL, net_tx_max_at_ms INTEGER,
            net_t_sum REAL, net_t_count INTEGER, net_t_max REAL, net_t_max_at_ms INTEGER,
            gpu_sum REAL, gpu_count INTEGER, gpu_max REAL, gpu_max_at_ms INTEGER,
            gpu_mem_sum REAL, gpu_mem_count INTEGER, gpu_mem_max REAL, gpu_mem_max_at_ms INTEGER,
            gpu_mem_total INTEGER NOT NULL,
            UNIQUE(session_id, segment_id, granularity, window_start_ms)
        );

        CREATE TABLE IF NOT EXISTS device_samples (
            frame_id INTEGER NOT NULL REFERENCES system_samples(id) ON DELETE CASCADE,
            kind INTEGER NOT NULL,
            device_id TEXT NOT NULL,
            name TEXT NOT NULL,
            p_sum REAL, p_count INTEGER, p_max REAL, p_max_at_ms INTEGER,
            s_sum REAL, s_count INTEGER, s_max REAL, s_max_at_ms INTEGER,
            t_sum REAL, t_count INTEGER, t_max REAL, t_max_at_ms INTEGER,
            PRIMARY KEY(frame_id, kind, device_id)
        );

        CREATE TABLE IF NOT EXISTS process_instances (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            instance_key TEXT NOT NULL,
            pid INTEGER NOT NULL,
            start_time INTEGER NOT NULL,
            name TEXT NOT NULL,
            identity_verified INTEGER NOT NULL,
            UNIQUE(session_id, instance_key)
        );

        CREATE TABLE IF NOT EXISTS process_samples (
            frame_id INTEGER NOT NULL REFERENCES system_samples(id) ON DELETE CASCADE,
            instance_id INTEGER NOT NULL REFERENCES process_instances(id) ON DELETE CASCADE,
            window_start_ms INTEGER NOT NULL,
            granularity INTEGER NOT NULL,
            cpu_sum REAL, cpu_count INTEGER, cpu_max REAL, cpu_max_at_ms INTEGER,
            mem_sum REAL, mem_count INTEGER, mem_max REAL, mem_max_at_ms INTEGER,
            disk_sum REAL, disk_count INTEGER, disk_max REAL, disk_max_at_ms INTEGER,
            disk_bytes_est INTEGER NOT NULL,
            net_sum REAL, net_count INTEGER, net_max REAL, net_max_at_ms INTEGER,
            net_bytes_est INTEGER NOT NULL,
            net_partial INTEGER NOT NULL,
            gpu_sum REAL, gpu_count INTEGER, gpu_max REAL, gpu_max_at_ms INTEGER,
            recorded_ms INTEGER NOT NULL,
            partial INTEGER NOT NULL,
            exited INTEGER NOT NULL,
            PRIMARY KEY(frame_id, instance_id)
        );

        CREATE TABLE IF NOT EXISTS gap_events (
            start_ms INTEGER NOT NULL,
            end_ms INTEGER NOT NULL,
            reason INTEGER NOT NULL,
            PRIMARY KEY(start_ms, end_ms)
        );

        CREATE INDEX IF NOT EXISTS idx_gap_time
            ON gap_events(start_ms, end_ms);
        CREATE INDEX IF NOT EXISTS idx_system_time
            ON system_samples(granularity, window_start_ms, window_end_ms);
        CREATE INDEX IF NOT EXISTS idx_system_session
            ON system_samples(session_id);
        CREATE INDEX IF NOT EXISTS idx_process_time
            ON process_samples(granularity, window_start_ms);
        CREATE INDEX IF NOT EXISTS idx_process_instance_time
            ON process_samples(instance_id, window_start_ms);

        PRAGMA user_version = 1;",
    )?;
    Ok(())
}

const SELECT_SYSTEM_COLS: &str =
    "id, session_id, segment_id, granularity, window_start_ms, window_end_ms,
    recorded_ms, expected_ms, partial, dropped,
    cpu_sum, cpu_count, cpu_max, cpu_max_at_ms,
    mem_sum, mem_count, mem_max, mem_max_at_ms, mem_total,
    swap_sum, swap_count, swap_max, swap_max_at_ms, swap_total,
    disk_r_sum, disk_r_count, disk_r_max, disk_r_max_at_ms,
    disk_w_sum, disk_w_count, disk_w_max, disk_w_max_at_ms,
    disk_t_sum, disk_t_count, disk_t_max, disk_t_max_at_ms,
    net_rx_sum, net_rx_count, net_rx_max, net_rx_max_at_ms,
    net_tx_sum, net_tx_count, net_tx_max, net_tx_max_at_ms,
    net_t_sum, net_t_count, net_t_max, net_t_max_at_ms,
    gpu_sum, gpu_count, gpu_max, gpu_max_at_ms,
    gpu_mem_sum, gpu_mem_count, gpu_mem_max, gpu_mem_max_at_ms, gpu_mem_total";

fn stat_cols(s: &Stat) -> (Option<f64>, Option<i64>, Option<f64>, Option<i64>) {
    if s.count == 0 {
        (None, None, None, None)
    } else {
        (
            Some(s.sum),
            Some(i64::from(s.count)),
            Some(s.max),
            Some(s.max_at_ms),
        )
    }
}

fn read_stat(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Stat> {
    let sum: Option<f64> = row.get(idx)?;
    let count: Option<i64> = row.get(idx + 1)?;
    let max: Option<f64> = row.get(idx + 2)?;
    let max_at_ms: Option<i64> = row.get(idx + 3)?;
    match (sum, count, max, max_at_ms) {
        (Some(sum), Some(c), Some(max), Some(max_at_ms)) if c > 0 => Ok(Stat {
            sum,
            count: u32::try_from(c).unwrap_or(u32::MAX),
            max,
            max_at_ms,
        }),
        _ => Ok(Stat::default()),
    }
}

/// Persists a single complete frame (system + devices + ranked processes) in
/// one atomic transaction.
pub fn write_frame(conn: &mut Connection, frame: &SystemFrame) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    write_frame_tx(&tx, frame)?;
    tx.commit()
}

pub fn write_frame_tx(
    tx: &rusqlite::Transaction<'_>,
    frame: &SystemFrame,
) -> rusqlite::Result<i64> {
    tx.execute(
        "INSERT OR IGNORE INTO sessions (session_id, started_at_ms, pid, schema_version)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            frame.session_id,
            frame.window_start_ms,
            i64::from(std::process::id()),
            SCHEMA_VERSION
        ],
    )?;

    let (cpu_s, cpu_c, cpu_m, cpu_t) = stat_cols(&frame.cpu);
    let (mem_s, mem_c, mem_m, mem_t) = stat_cols(&frame.memory_used);
    let (swp_s, swp_c, swp_m, swp_t) = stat_cols(&frame.swap_used);
    let (dr_s, dr_c, dr_m, dr_t) = stat_cols(&frame.disk_read);
    let (dw_s, dw_c, dw_m, dw_t) = stat_cols(&frame.disk_write);
    let (dt_s, dt_c, dt_m, dt_t) = stat_cols(&frame.disk_total);
    let (nr_s, nr_c, nr_m, nr_t) = stat_cols(&frame.network_rx);
    let (nt_s, nt_c, nt_m, nt_t) = stat_cols(&frame.network_tx);
    let (na_s, na_c, na_m, na_t) = stat_cols(&frame.network_total);
    let (gp_s, gp_c, gp_m, gp_t) = stat_cols(&frame.gpu);
    let (gm_s, gm_c, gm_m, gm_t) = stat_cols(&frame.gpu_mem_used);

    tx.execute(
        "INSERT OR REPLACE INTO system_samples (
            session_id, segment_id, granularity, window_start_ms, window_end_ms,
            recorded_ms, expected_ms, partial, dropped,
            cpu_sum, cpu_count, cpu_max, cpu_max_at_ms,
            mem_sum, mem_count, mem_max, mem_max_at_ms, mem_total,
            swap_sum, swap_count, swap_max, swap_max_at_ms, swap_total,
            disk_r_sum, disk_r_count, disk_r_max, disk_r_max_at_ms,
            disk_w_sum, disk_w_count, disk_w_max, disk_w_max_at_ms,
            disk_t_sum, disk_t_count, disk_t_max, disk_t_max_at_ms,
            net_rx_sum, net_rx_count, net_rx_max, net_rx_max_at_ms,
            net_tx_sum, net_tx_count, net_tx_max, net_tx_max_at_ms,
            net_t_sum, net_t_count, net_t_max, net_t_max_at_ms,
            gpu_sum, gpu_count, gpu_max, gpu_max_at_ms,
            gpu_mem_sum, gpu_mem_count, gpu_mem_max, gpu_mem_max_at_ms, gpu_mem_total
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5,
            ?6, ?7, ?8, ?9,
            ?10, ?11, ?12, ?13,
            ?14, ?15, ?16, ?17, ?18,
            ?19, ?20, ?21, ?22, ?23,
            ?24, ?25, ?26, ?27,
            ?28, ?29, ?30, ?31,
            ?32, ?33, ?34, ?35,
            ?36, ?37, ?38, ?39,
            ?40, ?41, ?42, ?43,
            ?44, ?45, ?46, ?47,
            ?48, ?49, ?50, ?51,
            ?52, ?53, ?54, ?55, ?56
        )",
        params![
            frame.session_id,
            frame.segment_id as i64,
            i64::from(frame.granularity as u8),
            frame.window_start_ms,
            frame.window_end_ms,
            frame.coverage.recorded_ms as i64,
            frame.coverage.expected_ms as i64,
            i64::from(frame.coverage.partial),
            frame.coverage.dropped as i64,
            cpu_s,
            cpu_c,
            cpu_m,
            cpu_t,
            mem_s,
            mem_c,
            mem_m,
            mem_t,
            frame.memory_total as i64,
            swp_s,
            swp_c,
            swp_m,
            swp_t,
            frame.swap_total as i64,
            dr_s,
            dr_c,
            dr_m,
            dr_t,
            dw_s,
            dw_c,
            dw_m,
            dw_t,
            dt_s,
            dt_c,
            dt_m,
            dt_t,
            nr_s,
            nr_c,
            nr_m,
            nr_t,
            nt_s,
            nt_c,
            nt_m,
            nt_t,
            na_s,
            na_c,
            na_m,
            na_t,
            gp_s,
            gp_c,
            gp_m,
            gp_t,
            gm_s,
            gm_c,
            gm_m,
            gm_t,
            frame.gpu_mem_total as i64,
        ],
    )?;
    let frame_id = tx.last_insert_rowid();

    if !frame.devices.is_empty() {
        let mut dev_stmt = tx.prepare_cached(
            "INSERT INTO device_samples (
                frame_id, kind, device_id, name,
                p_sum, p_count, p_max, p_max_at_ms,
                s_sum, s_count, s_max, s_max_at_ms,
                t_sum, t_count, t_max, t_max_at_ms
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        )?;
        for d in &frame.devices {
            let (ps, pc, pm, pt) = stat_cols(&d.primary);
            let (ss, sc, sm, st) = stat_cols(&d.secondary);
            let (ts, tc, tm, tt) = stat_cols(&d.tertiary);
            dev_stmt.execute(params![
                frame_id,
                i64::from(d.kind as u8),
                d.device_id,
                d.name,
                ps,
                pc,
                pm,
                pt,
                ss,
                sc,
                sm,
                st,
                ts,
                tc,
                tm,
                tt,
            ])?;
        }
    }

    if !frame.processes.is_empty() {
        let mut inst_upsert = tx.prepare_cached(
            "INSERT INTO process_instances (session_id, instance_key, pid, start_time, name, identity_verified)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(session_id, instance_key) DO UPDATE SET name = excluded.name",
        )?;
        let mut inst_id_q = tx.prepare_cached(
            "SELECT id FROM process_instances WHERE session_id = ?1 AND instance_key = ?2",
        )?;
        let mut proc_stmt = tx.prepare_cached(
            "INSERT INTO process_samples (
                frame_id, instance_id, window_start_ms, granularity,
                cpu_sum, cpu_count, cpu_max, cpu_max_at_ms,
                mem_sum, mem_count, mem_max, mem_max_at_ms,
                disk_sum, disk_count, disk_max, disk_max_at_ms, disk_bytes_est,
                net_sum, net_count, net_max, net_max_at_ms, net_bytes_est, net_partial,
                gpu_sum, gpu_count, gpu_max, gpu_max_at_ms,
                recorded_ms, partial, exited
            ) VALUES (
                ?1, ?2, ?3, ?4,
                ?5, ?6, ?7, ?8,
                ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16, ?17,
                ?18, ?19, ?20, ?21, ?22, ?23,
                ?24, ?25, ?26, ?27,
                ?28, ?29, ?30
            )",
        )?;
        for p in &frame.processes {
            inst_upsert.execute(params![
                frame.session_id,
                p.instance_key,
                i64::from(p.pid),
                p.start_time as i64,
                p.name,
                i64::from(p.identity_verified),
            ])?;
            let instance_id: i64 =
                inst_id_q.query_row(params![frame.session_id, p.instance_key], |r| r.get(0))?;
            let (cs, cc, cm, ct) = stat_cols(&p.cpu);
            let (ms, mc, mm, mt) = stat_cols(&p.memory);
            let (ds, dc, dm, dt) = stat_cols(&p.disk_bps);
            let (ns, nc, nm, nt) = stat_cols(&p.network_bps);
            let (gs, gc, gm, gt) = stat_cols(&p.gpu);
            proc_stmt.execute(params![
                frame_id,
                instance_id,
                frame.window_start_ms,
                i64::from(frame.granularity as u8),
                cs,
                cc,
                cm,
                ct,
                ms,
                mc,
                mm,
                mt,
                ds,
                dc,
                dm,
                dt,
                p.disk_bytes_est as i64,
                ns,
                nc,
                nm,
                nt,
                p.network_bytes_est as i64,
                i64::from(p.network_partial),
                gs,
                gc,
                gm,
                gt,
                p.recorded_ms as i64,
                i64::from(p.partial),
                i64::from(p.exited),
            ])?;
        }
    }

    Ok(frame_id)
}

fn row_to_system_frame(row: &rusqlite::Row<'_>) -> rusqlite::Result<SystemFrame> {
    let gran: i64 = row.get(3)?;
    Ok(SystemFrame {
        session_id: row.get(1)?,
        segment_id: row.get::<_, i64>(2)?.max(0) as u64,
        granularity: Granularity::from_db(gran).unwrap_or(Granularity::Short),
        window_start_ms: row.get(4)?,
        window_end_ms: row.get(5)?,
        coverage: Coverage {
            recorded_ms: row.get::<_, i64>(6)?.max(0) as u64,
            expected_ms: row.get::<_, i64>(7)?.max(0) as u64,
            partial: row.get::<_, i64>(8)? != 0,
            dropped: row.get::<_, i64>(9)?.max(0) as u64,
        },
        cpu: read_stat(row, 10)?,
        memory_used: read_stat(row, 14)?,
        memory_total: row.get::<_, i64>(18)?.max(0) as u64,
        swap_used: read_stat(row, 19)?,
        swap_total: row.get::<_, i64>(23)?.max(0) as u64,
        disk_read: read_stat(row, 24)?,
        disk_write: read_stat(row, 28)?,
        disk_total: read_stat(row, 32)?,
        network_rx: read_stat(row, 36)?,
        network_tx: read_stat(row, 40)?,
        network_total: read_stat(row, 44)?,
        gpu: read_stat(row, 48)?,
        gpu_mem_used: read_stat(row, 52)?,
        gpu_mem_total: row.get::<_, i64>(56)?.max(0) as u64,
        devices: Vec::new(),
        processes: Vec::new(),
    })
}

fn row_to_process_frame(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<ProcessFrame> {
    Ok(ProcessFrame {
        instance_key: row.get(offset)?,
        pid: row.get::<_, i64>(offset + 1)?.max(0) as u32,
        start_time: row.get::<_, i64>(offset + 2)?.max(0) as u64,
        name: row.get(offset + 3)?,
        identity_verified: row.get::<_, i64>(offset + 4)? != 0,
        cpu: read_stat(row, offset + 5)?,
        memory: read_stat(row, offset + 9)?,
        disk_bps: read_stat(row, offset + 13)?,
        disk_bytes_est: row.get::<_, i64>(offset + 17)?.max(0) as u64,
        network_bps: read_stat(row, offset + 18)?,
        network_bytes_est: row.get::<_, i64>(offset + 22)?.max(0) as u64,
        network_partial: row.get::<_, i64>(offset + 23)? != 0,
        gpu: read_stat(row, offset + 24)?,
        recorded_ms: row.get::<_, i64>(offset + 28)?.max(0) as u64,
        partial: row.get::<_, i64>(offset + 29)? != 0,
        exited: row.get::<_, i64>(offset + 30)? != 0,
    })
}

pub fn load_frame_by_id(conn: &Connection, id: i64) -> rusqlite::Result<Option<SystemFrame>> {
    let sql = format!("SELECT {SELECT_SYSTEM_COLS} FROM system_samples WHERE id = ?1");
    let mut stmt = conn.prepare_cached(&sql)?;
    let frame = stmt
        .query_row(params![id], row_to_system_frame)
        .optional()?;
    let Some(mut frame) = frame else {
        return Ok(None);
    };
    frame.devices = load_devices(conn, id)?;
    frame.processes = load_frame_processes(conn, id)?;
    Ok(Some(frame))
}

fn load_devices(conn: &Connection, frame_id: i64) -> rusqlite::Result<Vec<DeviceFrame>> {
    let mut stmt = conn.prepare_cached(
        "SELECT kind, device_id, name,
                p_sum, p_count, p_max, p_max_at_ms,
                s_sum, s_count, s_max, s_max_at_ms,
                t_sum, t_count, t_max, t_max_at_ms
         FROM device_samples WHERE frame_id = ?1",
    )?;
    let rows = stmt.query_map(params![frame_id], |r| {
        let kind: i64 = r.get(0)?;
        Ok(DeviceFrame {
            kind: DeviceKind::from_db(kind).unwrap_or(DeviceKind::Disk),
            device_id: r.get(1)?,
            name: r.get(2)?,
            primary: read_stat(r, 3)?,
            secondary: read_stat(r, 7)?,
            tertiary: read_stat(r, 11)?,
        })
    })?;
    rows.collect()
}

pub fn load_frame_processes(
    conn: &Connection,
    frame_id: i64,
) -> rusqlite::Result<Vec<ProcessFrame>> {
    let mut stmt = conn.prepare_cached(
        "SELECT pi.instance_key, pi.pid, pi.start_time, pi.name, pi.identity_verified,
                ps.cpu_sum, ps.cpu_count, ps.cpu_max, ps.cpu_max_at_ms,
                ps.mem_sum, ps.mem_count, ps.mem_max, ps.mem_max_at_ms,
                ps.disk_sum, ps.disk_count, ps.disk_max, ps.disk_max_at_ms, ps.disk_bytes_est,
                ps.net_sum, ps.net_count, ps.net_max, ps.net_max_at_ms, ps.net_bytes_est, ps.net_partial,
                ps.gpu_sum, ps.gpu_count, ps.gpu_max, ps.gpu_max_at_ms,
                ps.recorded_ms, ps.partial, ps.exited
         FROM process_samples ps
         JOIN process_instances pi ON pi.id = ps.instance_id
         WHERE ps.frame_id = ?1",
    )?;
    let rows = stmt.query_map(params![frame_id], |r| row_to_process_frame(r, 0))?;
    rows.collect()
}

/// Loads all system frames (without child tables) overlapping `[start_ms, end_ms)`
/// in a single query, returning `(frame_id, SystemFrame)`.
pub fn load_frames_only(
    conn: &Connection,
    granularity: Granularity,
    start_ms: i64,
    end_ms: i64,
) -> rusqlite::Result<Vec<(i64, SystemFrame)>> {
    let sql = format!(
        "SELECT {SELECT_SYSTEM_COLS}
         FROM system_samples
         WHERE granularity = ?1 AND window_end_ms > ?2 AND window_start_ms < ?3
         ORDER BY window_start_ms ASC, id ASC"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(
        params![i64::from(granularity as u8), start_ms, end_ms],
        |r| Ok((r.get::<_, i64>(0)?, row_to_system_frame(r)?)),
    )?;
    rows.collect()
}

/// Loads all process rows across frames overlapping `[start_ms, end_ms)` in a
/// single batched JOIN query (zero N+1 queries), returning `(frame_id, session_id, ProcessFrame)`.
pub fn load_processes_for_range(
    conn: &Connection,
    granularity: Granularity,
    start_ms: i64,
    end_ms: i64,
) -> rusqlite::Result<Vec<(i64, String, ProcessFrame)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT ps.frame_id, pi.session_id,
                pi.instance_key, pi.pid, pi.start_time, pi.name, pi.identity_verified,
                ps.cpu_sum, ps.cpu_count, ps.cpu_max, ps.cpu_max_at_ms,
                ps.mem_sum, ps.mem_count, ps.mem_max, ps.mem_max_at_ms,
                ps.disk_sum, ps.disk_count, ps.disk_max, ps.disk_max_at_ms, ps.disk_bytes_est,
                ps.net_sum, ps.net_count, ps.net_max, ps.net_max_at_ms, ps.net_bytes_est, ps.net_partial,
                ps.gpu_sum, ps.gpu_count, ps.gpu_max, ps.gpu_max_at_ms,
                ps.recorded_ms, ps.partial, ps.exited
         FROM system_samples s
         JOIN process_samples ps ON ps.frame_id = s.id
         JOIN process_instances pi ON pi.id = ps.instance_id
         WHERE s.granularity = ?1 AND s.window_end_ms > ?2 AND s.window_start_ms < ?3
         ORDER BY s.window_start_ms ASC, ps.frame_id ASC",
    )?;
    let rows = stmt.query_map(
        params![i64::from(granularity as u8), start_ms, end_ms],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                row_to_process_frame(r, 2)?,
            ))
        },
    )?;
    rows.collect()
}

/// Aggregates process rows directly in SQL (`GROUP BY pi.id`) across frames
/// overlapping `[start_ms, end_ms)` for a single granularity, avoiding loading
/// millions of individual rows into Rust on multi-day zoom windows.
pub fn aggregate_processes_for_range(
    conn: &Connection,
    granularity: Granularity,
    start_ms: i64,
    end_ms: i64,
    req_start_ms: i64,
    req_end_ms: i64,
) -> rusqlite::Result<Vec<(String, ProcessFrame)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT pi.session_id,
                pi.instance_key, pi.pid, pi.start_time, pi.name, pi.identity_verified,
                SUM(ps.cpu_sum), SUM(ps.cpu_count), MAX(ps.cpu_max), 0,
                SUM(ps.mem_sum), SUM(ps.mem_count), MAX(ps.mem_max), 0,
                SUM(ps.disk_sum), SUM(ps.disk_count), MAX(ps.disk_max), 0, SUM(ps.disk_bytes_est),
                SUM(ps.net_sum), SUM(ps.net_count), MAX(ps.net_max), 0, SUM(ps.net_bytes_est), MAX(ps.net_partial),
                SUM(ps.gpu_sum), SUM(ps.gpu_count), MAX(ps.gpu_max), 0,
                SUM(ps.recorded_ms),
                MAX(CASE WHEN ps.partial != 0 OR s.window_start_ms < ?4 OR s.window_end_ms > ?5 THEN 1 ELSE 0 END),
                MAX(ps.exited)
         FROM system_samples s
         JOIN process_samples ps ON ps.frame_id = s.id
         JOIN process_instances pi ON pi.id = ps.instance_id
         WHERE s.granularity = ?1 AND s.window_end_ms > ?2 AND s.window_start_ms < ?3
         GROUP BY pi.id",
    )?;
    let rows = stmt.query_map(
        params![
            i64::from(granularity as u8),
            start_ms,
            end_ms,
            req_start_ms,
            req_end_ms
        ],
        |r| Ok((r.get::<_, String>(0)?, row_to_process_frame(r, 1)?)),
    )?;
    rows.collect()
}

/// Per-program concurrent aggregate returned by SQL `GROUP BY s.id, pi.name`
/// folded across frames, avoiding summing non-concurrent sequential instances.
#[derive(Clone, Debug)]
pub struct StoredProcessGroupAgg {
    pub name: String,
    pub max_concurrent: usize,
    pub cpu_w_sum: f64,
    pub cpu_w_ms: u64,
    pub cpu_peak: Option<f64>,
    pub memory_peak: Option<f64>,
    pub disk_w_sum: f64,
    pub disk_w_ms: u64,
    pub disk_bytes_est: u64,
    pub net_w_sum: f64,
    pub net_w_ms: u64,
    pub net_bytes_est: u64,
    pub net_partial: bool,
    pub gpu_w_sum: f64,
    pub gpu_w_ms: u64,
    pub recorded_ms: u64,
    pub partial: bool,
}

/// Aggregates program-name groups per frame first (`GROUP BY s.id, pi.name`)
/// and then folds across frames in `[start_ms, end_ms)` so sequential
/// short-lived instances are never added together as if they ran concurrently.
pub fn aggregate_process_groups_for_range(
    conn: &Connection,
    granularity: Granularity,
    start_ms: i64,
    end_ms: i64,
    req_start_ms: i64,
    req_end_ms: i64,
) -> rusqlite::Result<Vec<StoredProcessGroupAgg>> {
    let mut stmt = conn.prepare_cached(
        "WITH per_frame AS (
            SELECT
                pi.name AS name,
                COUNT(*) AS inst_count,
                SUM(CASE WHEN ps.exited = 0 THEN 1 ELSE 0 END) AS live_count,
                SUM(CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END) AS sum_rec,
                MIN(
                    MAX(s.recorded_ms, 1),
                    SUM(CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END)
                ) AS group_dur,
                SUM(CASE WHEN ps.cpu_count > 0
                         THEN (ps.cpu_sum / ps.cpu_count) * (CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END)
                         ELSE 0.0 END) AS cpu_w_sum,
                MAX(CASE WHEN ps.cpu_count > 0 THEN 1 ELSE 0 END) AS has_cpu,
                SUM(ps.cpu_max) AS cpu_max_sum,
                MAX(ps.cpu_max) AS cpu_max_one,
                SUM(CASE WHEN ps.exited = 0 THEN ps.cpu_max ELSE NULL END) AS cpu_max_live,
                SUM(CASE WHEN ps.cpu_max IS NOT NULL
                         THEN ps.cpu_max * (CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END)
                         ELSE 0.0 END) AS cpu_max_w,
                SUM(ps.mem_max) AS mem_max_sum,
                MAX(ps.mem_max) AS mem_max_one,
                SUM(CASE WHEN ps.exited = 0 THEN ps.mem_max ELSE NULL END) AS mem_max_live,
                SUM(CASE WHEN ps.mem_max IS NOT NULL
                         THEN ps.mem_max * (CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END)
                         ELSE 0.0 END) AS mem_max_w,
                SUM(CASE WHEN ps.disk_count > 0
                         THEN (ps.disk_sum / ps.disk_count) * (CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END)
                         ELSE 0.0 END) AS disk_w_sum,
                MAX(CASE WHEN ps.disk_count > 0 THEN 1 ELSE 0 END) AS has_disk,
                SUM(ps.disk_bytes_est) AS disk_bytes,
                SUM(CASE WHEN ps.net_count > 0
                         THEN (ps.net_sum / ps.net_count) * (CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END)
                         ELSE 0.0 END) AS net_w_sum,
                MAX(CASE WHEN ps.net_count > 0 THEN 1 ELSE 0 END) AS has_net,
                SUM(ps.net_bytes_est) AS net_bytes,
                MAX(ps.net_partial) AS net_partial,
                SUM(CASE WHEN ps.gpu_count > 0
                         THEN (ps.gpu_sum / ps.gpu_count) * (CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END)
                         ELSE 0.0 END) AS gpu_w_sum,
                MAX(CASE WHEN ps.gpu_count > 0 THEN 1 ELSE 0 END) AS has_gpu,
                MAX(CASE WHEN ps.partial != 0 OR s.window_start_ms < ?4 OR s.window_end_ms > ?5 THEN 1 ELSE 0 END) AS frame_partial
            FROM system_samples s
            JOIN process_samples ps ON ps.frame_id = s.id
            JOIN process_instances pi ON pi.id = ps.instance_id
            WHERE s.granularity = ?1 AND s.window_end_ms > ?2 AND s.window_start_ms < ?3
            GROUP BY s.id, pi.name
        ),
        scored AS (
            SELECT
                name,
                MAX(1, live_count, (sum_rec + group_dur - 1) / group_dur) AS conc,
                inst_count,
                group_dur,
                cpu_w_sum,
                CASE WHEN has_cpu != 0 THEN group_dur ELSE 0 END AS cpu_w_ms,
                cpu_max_sum, cpu_max_one, cpu_max_live, cpu_max_w,
                mem_max_sum, mem_max_one, mem_max_live, mem_max_w,
                disk_w_sum,
                CASE WHEN has_disk != 0 THEN group_dur ELSE 0 END AS disk_w_ms,
                disk_bytes,
                net_w_sum,
                CASE WHEN has_net != 0 THEN group_dur ELSE 0 END AS net_w_ms,
                net_bytes,
                net_partial,
                gpu_w_sum,
                CASE WHEN has_gpu != 0 THEN group_dur ELSE 0 END AS gpu_w_ms,
                frame_partial
            FROM per_frame
        )
        SELECT
            name,
            MAX(conc),
            SUM(cpu_w_sum),
            SUM(cpu_w_ms),
            MAX(CASE
                WHEN cpu_max_one IS NULL THEN NULL
                WHEN conc >= inst_count THEN cpu_max_sum
                ELSE MAX(cpu_max_one, COALESCE(cpu_max_live, 0.0), cpu_max_w / group_dur)
            END),
            MAX(CASE
                WHEN mem_max_one IS NULL THEN NULL
                WHEN conc >= inst_count THEN mem_max_sum
                ELSE MAX(mem_max_one, COALESCE(mem_max_live, 0.0), mem_max_w / group_dur)
            END),
            SUM(disk_w_sum),
            SUM(disk_w_ms),
            SUM(disk_bytes),
            SUM(net_w_sum),
            SUM(net_w_ms),
            SUM(net_bytes),
            MAX(net_partial),
            SUM(gpu_w_sum),
            SUM(gpu_w_ms),
            SUM(group_dur),
            MAX(frame_partial)
        FROM scored
        GROUP BY name",
    )?;
    let rows = stmt.query_map(
        params![
            i64::from(granularity as u8),
            start_ms,
            end_ms,
            req_start_ms,
            req_end_ms
        ],
        |r| {
            Ok(StoredProcessGroupAgg {
                name: r.get(0)?,
                max_concurrent: r.get::<_, i64>(1)?.max(1) as usize,
                cpu_w_sum: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
                cpu_w_ms: r.get::<_, Option<i64>>(3)?.unwrap_or(0).max(0) as u64,
                cpu_peak: r.get(4)?,
                memory_peak: r.get(5)?,
                disk_w_sum: r.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
                disk_w_ms: r.get::<_, Option<i64>>(7)?.unwrap_or(0).max(0) as u64,
                disk_bytes_est: r.get::<_, Option<i64>>(8)?.unwrap_or(0).max(0) as u64,
                net_w_sum: r.get::<_, Option<f64>>(9)?.unwrap_or(0.0),
                net_w_ms: r.get::<_, Option<i64>>(10)?.unwrap_or(0).max(0) as u64,
                net_bytes_est: r.get::<_, Option<i64>>(11)?.unwrap_or(0).max(0) as u64,
                net_partial: r.get::<_, Option<i64>>(12)?.unwrap_or(0) != 0,
                gpu_w_sum: r.get::<_, Option<f64>>(13)?.unwrap_or(0.0),
                gpu_w_ms: r.get::<_, Option<i64>>(14)?.unwrap_or(0).max(0) as u64,
                recorded_ms: r.get::<_, Option<i64>>(15)?.unwrap_or(0).max(0) as u64,
                partial: r.get::<_, Option<i64>>(16)?.unwrap_or(0) != 0,
            })
        },
    )?;
    rows.collect()
}

/// Loads all frames for a granularity overlapping `[start_ms, end_ms)`.
#[cfg(test)]
pub fn load_frames(
    conn: &Connection,
    granularity: Granularity,
    start_ms: i64,
    end_ms: i64,
    include_children: bool,
) -> rusqlite::Result<Vec<SystemFrame>> {
    let pairs = load_frames_only(conn, granularity, start_ms, end_ms)?;
    let mut frames = Vec::with_capacity(pairs.len());
    for (id, mut frame) in pairs {
        if include_children {
            frame.devices = load_devices(conn, id)?;
            frame.processes = load_frame_processes(conn, id)?;
        }
        frames.push(frame);
    }
    Ok(frames)
}

/// Returns the overall `[min_start_ms, max_end_ms)` stored in SQLite.
pub fn db_range(conn: &Connection) -> rusqlite::Result<Option<(i64, i64)>> {
    let row: (Option<i64>, Option<i64>) = conn.query_row(
        "SELECT MIN(window_start_ms), MAX(window_end_ms) FROM system_samples",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(match row {
        (Some(start), Some(end)) => Some((start, end)),
        _ => None,
    })
}

/// Records an explicit interruption span (sleep, disabled, or clock jump).
pub fn write_gap(conn: &Connection, gap: GapMarker) -> rusqlite::Result<()> {
    if gap.end_ms <= gap.start_ms {
        return Ok(());
    }
    conn.execute(
        "INSERT OR REPLACE INTO gap_events(start_ms, end_ms, reason) VALUES (?1, ?2, ?3)",
        params![gap.start_ms, gap.end_ms, i64::from(gap.reason as u8)],
    )?;
    Ok(())
}

/// Finds an explicit recorded gap reason overlapping `[start_ms, end_ms)`.
/// Gracefully returns `Ok(None)` when reading an older DB lacking `gap_events`.
pub fn load_gap_reason(
    conn: &Connection,
    start_ms: i64,
    end_ms: i64,
) -> rusqlite::Result<Option<GapReason>> {
    let mut stmt = match conn.prepare_cached(
        "SELECT reason FROM gap_events
         WHERE start_ms < ?2 AND end_ms > ?1
         ORDER BY end_ms DESC LIMIT 1",
    ) {
        Ok(s) => s,
        Err(_) => return Ok(None),
    };
    let raw: Option<i64> = stmt
        .query_row(params![start_ms, end_ms], |r| r.get(0))
        .optional()?;
    Ok(raw.and_then(GapReason::from_db))
}

/// Returns the `(prev_session_id, next_session_id)` of the nearest frames
/// strictly before and after `at_ms`, allowing read-only gap classification.
pub fn adjacent_frame_sessions(
    conn: &Connection,
    at_ms: i64,
) -> rusqlite::Result<(Option<String>, Option<String>)> {
    let prev: Option<String> = conn
        .prepare_cached(
            "SELECT session_id FROM system_samples
             WHERE window_end_ms <= ?1
             ORDER BY window_end_ms DESC LIMIT 1",
        )?
        .query_row(params![at_ms], |r| r.get(0))
        .optional()?;
    let next: Option<String> = conn
        .prepare_cached(
            "SELECT session_id FROM system_samples
             WHERE window_start_ms >= ?1
             ORDER BY window_start_ms ASC LIMIT 1",
        )?
        .query_row(params![at_ms], |r| r.get(0))
        .optional()?;
    Ok((prev, next))
}

/// Loads per-frame summed peak values for a single process instance or program
/// name overlapping `[start_ms, end_ms)` for chart overlay rendering.
pub fn load_overlay_frames(
    conn: &Connection,
    granularity: Granularity,
    start_ms: i64,
    end_ms: i64,
    metric: MetricKind,
    instance_key: Option<&str>,
    program_name: Option<&str>,
) -> rusqlite::Result<Vec<(i64, i64, f64)>> {
    let col = match metric {
        MetricKind::Cpu => "ps.cpu_max",
        MetricKind::Memory => "ps.mem_max",
        MetricKind::Disk => "ps.disk_max",
        MetricKind::Network => "ps.net_max",
        MetricKind::Gpu => "ps.gpu_max",
    };
    let (filter_col, filter_val, is_program) = match (instance_key, program_name) {
        (Some(key), _) => ("pi.instance_key", key, false),
        (None, Some(name)) => ("pi.name", name, true),
        _ => return Ok(Vec::new()),
    };
    let sql = if is_program {
        format!(
            "WITH per_frame AS (
                SELECT s.window_start_ms AS ws, s.window_end_ms AS we,
                       COUNT(*) AS inst_count,
                       SUM(CASE WHEN ps.exited = 0 THEN 1 ELSE 0 END) AS live_count,
                       SUM(CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END) AS sum_rec,
                       MIN(
                           MAX(s.recorded_ms, 1),
                           SUM(CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END)
                       ) AS group_dur,
                       SUM({col}) AS val_sum,
                       MAX({col}) AS val_one,
                       SUM(CASE WHEN ps.exited = 0 THEN {col} ELSE NULL END) AS val_live,
                       SUM({col} * (CASE WHEN ps.recorded_ms > 0 THEN ps.recorded_ms ELSE 1 END)) AS val_w
                FROM system_samples s
                JOIN process_samples ps ON ps.frame_id = s.id
                JOIN process_instances pi ON pi.id = ps.instance_id
                WHERE s.granularity = ?1
                  AND s.window_end_ms > ?2 AND s.window_start_ms < ?3
                  AND {filter_col} = ?4
                  AND {col} IS NOT NULL
                GROUP BY s.id
            )
            SELECT ws, we,
                   CASE
                       WHEN MAX(1, live_count, (sum_rec + group_dur - 1) / group_dur) >= inst_count
                       THEN val_sum
                       ELSE MAX(val_one, COALESCE(val_live, 0.0), val_w / group_dur)
                   END
            FROM per_frame
            ORDER BY ws ASC"
        )
    } else {
        format!(
            "SELECT s.window_start_ms, s.window_end_ms, SUM({col})
             FROM system_samples s
             JOIN process_samples ps ON ps.frame_id = s.id
             JOIN process_instances pi ON pi.id = ps.instance_id
             WHERE s.granularity = ?1
               AND s.window_end_ms > ?2 AND s.window_start_ms < ?3
               AND {filter_col} = ?4
               AND {col} IS NOT NULL
             GROUP BY s.id
             ORDER BY s.window_start_ms ASC"
        )
    };
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![i64::from(granularity as u8), start_ms, end_ms, filter_val],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, f64>(2)?,
            ))
        },
    )?;
    rows.collect()
}

/// Clears all persisted history data and reclaims disk space.
pub fn clear_all(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "BEGIN IMMEDIATE;
         DELETE FROM process_samples;
         DELETE FROM device_samples;
         DELETE FROM system_samples;
         DELETE FROM process_instances;
         DELETE FROM sessions;
         DELETE FROM gap_events;
         COMMIT;
         PRAGMA wal_checkpoint(TRUNCATE);
         VACUUM;",
    )?;
    Ok(())
}

/// Deletes orphaned metadata rows using indexed `NOT EXISTS` checks.
pub fn delete_orphans(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "DELETE FROM process_instances
         WHERE NOT EXISTS (
             SELECT 1 FROM process_samples ps WHERE ps.instance_id = process_instances.id
         );
         DELETE FROM sessions
         WHERE NOT EXISTS (
             SELECT 1 FROM system_samples ss WHERE ss.session_id = sessions.session_id
         );",
    )?;
    Ok(())
}

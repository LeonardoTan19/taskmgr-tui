//! Batched transactional downsampling (5s -> 1m) and retention cleanup
//! (days and disk-size cap including WAL/SHM/journal sidecar files).
use std::{collections::BTreeSet, path::Path};

use rusqlite::{Connection, params};

use super::{
    aggregate::{floor_window, merge_frames},
    model::{Granularity, HistoryConfig, SystemFrame},
    storage,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DownsampleStats {
    pub consumed_short: usize,
    pub written_long: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RetentionStats {
    pub deleted_frames: usize,
    pub storage_bytes: u64,
    pub over_limit: bool,
}

/// Merges **complete** finished minutes of `Short` frames older than
/// `now_ms - downsample_after_ms` into `Long` (1m) frames.
///
/// Unlike naive row-limited batching, this selects up to `max_minutes` distinct
/// minute buckets whose entire `[bucket, bucket + 60_000)` has expired and
/// loads ALL `Short` frames in each bucket before writing `Long` and deleting
/// the `Short` rows inside the **same transaction**. Minutes are never sliced
/// in half, so `partial` flags, process rankings, and statistics are preserved
/// cleanly and repeated invocations are idempotent.
pub fn downsample_expired(
    conn: &mut Connection,
    now_ms: i64,
    config: HistoryConfig,
    max_minutes: usize,
) -> rusqlite::Result<DownsampleStats> {
    let cutoff = now_ms.saturating_sub(config.downsample_after_ms());
    let limit = max_minutes.max(1);
    let mut stats = DownsampleStats::default();

    // Find up to `limit` distinct `(session_id, segment_id, minute_bucket)` tuples
    // whose entire minute has passed `cutoff`.
    let buckets: Vec<(String, u64, i64)> = {
        let mut stmt = conn.prepare_cached(
            "SELECT session_id, segment_id, window_start_ms
             FROM system_samples
             WHERE granularity = ?1 AND window_end_ms <= ?2
             ORDER BY window_start_ms ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![i64::from(Granularity::Short as u8), cutoff], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?.max(0) as u64,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::with_capacity(limit.min(64));
        for row in rows {
            let (session_id, segment_id, start_ms) = row?;
            let bucket = floor_window(start_ms, 60_000);
            if bucket.saturating_add(60_000) > cutoff {
                // Keep incomplete boundary minute untouched until it fully expires.
                continue;
            }
            let key = (session_id, segment_id, bucket);
            if seen.insert(key.clone()) {
                out.push(key);
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    };

    if buckets.is_empty() {
        return Ok(stats);
    }

    let tx = conn.transaction()?;
    for (session_id, segment_id, bucket_start) in buckets {
        let bucket_end = bucket_start.saturating_add(60_000);
        let short_ids: Vec<i64> = {
            let mut stmt = tx.prepare_cached(
                "SELECT id FROM system_samples
                 WHERE session_id = ?1 AND segment_id = ?2 AND granularity = ?3
                   AND window_start_ms >= ?4 AND window_start_ms < ?5
                 ORDER BY window_start_ms ASC, id ASC",
            )?;
            let rows = stmt.query_map(
                params![
                    session_id,
                    segment_id as i64,
                    i64::from(Granularity::Short as u8),
                    bucket_start,
                    bucket_end
                ],
                |r| r.get(0),
            )?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if short_ids.is_empty() {
            continue;
        }

        let mut to_merge: Vec<SystemFrame> = Vec::with_capacity(short_ids.len() + 1);
        let existing_long_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM system_samples
                 WHERE session_id = ?1 AND segment_id = ?2 AND granularity = ?3 AND window_start_ms = ?4",
                params![
                    session_id,
                    segment_id as i64,
                    i64::from(Granularity::Long as u8),
                    bucket_start
                ],
                |r| r.get(0),
            )
            .ok();
        if let Some(long_id) = existing_long_id
            && let Some(frame) = storage::load_frame_by_id(&tx, long_id)?
        {
            to_merge.push(frame);
        }
        for &id in &short_ids {
            if let Some(frame) = storage::load_frame_by_id(&tx, id)? {
                to_merge.push(frame);
            }
        }
        if let Some(merged) = merge_frames(
            session_id,
            segment_id,
            bucket_start,
            60_000,
            Granularity::Long,
            &to_merge,
            config.process_limit,
        ) {
            storage::write_frame_tx(&tx, &merged)?;
            stats.written_long += 1;
        }
        for id in short_ids {
            stats.consumed_short +=
                tx.execute("DELETE FROM system_samples WHERE id = ?1", params![id])?;
        }
    }
    tx.commit()?;
    Ok(stats)
}

/// Applies day-based retention and total disk-size cap (including WAL/SHM/journal).
/// Reclaims space via checkpoint + incremental vacuum (and full VACUUM when
/// needed). Caps deletion batches per pass so background maintenance never
/// stalls frame ingestion for long periods.
pub fn enforce_retention(
    conn: &Connection,
    db_path: &Path,
    now_ms: i64,
    config: HistoryConfig,
) -> rusqlite::Result<RetentionStats> {
    const MAX_SIZE_BATCHES: usize = 16;
    const DELETE_CHUNK: i64 = 1000;

    let mut stats = RetentionStats::default();
    let cutoff = now_ms.saturating_sub(config.retention_ms());
    stats.deleted_frames += conn.execute(
        "DELETE FROM system_samples WHERE window_end_ms <= ?1",
        params![cutoff],
    )?;
    let _ = conn.execute("DELETE FROM gap_events WHERE end_ms <= ?1", params![cutoff]);
    if stats.deleted_frames > 0 {
        storage::delete_orphans(conn)?;
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA incremental_vacuum;");
    }

    let limit = config.max_size_bytes();
    let mut size = storage::measure_storage_bytes(db_path);
    let mut deleted_for_size = false;
    for _ in 0..MAX_SIZE_BATCHES {
        if size <= limit {
            break;
        }
        let removed = conn.execute(
            "DELETE FROM system_samples WHERE id IN (
                SELECT id FROM system_samples
                ORDER BY window_start_ms ASC, id ASC
                LIMIT ?1
            )",
            params![DELETE_CHUNK],
        )?;
        if removed == 0 {
            break;
        }
        stats.deleted_frames += removed;
        deleted_for_size = true;
        storage::delete_orphans(conn)?;
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA incremental_vacuum;");
        size = storage::measure_storage_bytes(db_path);
    }

    if size > limit && (deleted_for_size || stats.deleted_frames > 0) {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;");
        size = storage::measure_storage_bytes(db_path);
    }

    stats.storage_bytes = size;
    stats.over_limit = size > limit;
    Ok(stats)
}

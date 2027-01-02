//! Read-only history query engine merging in-memory recent raw samples with
//! persisted 5s (`Short`) and 1m (`Long`) SQLite frames.
//!
//! Guarantees:
//! - Single-tier selection per covered time span (higher precision wins)
//! - Seamless boundary handoff between `Raw` and `Short` (no artificial gaps)
//! - Batched SQL queries (zero N+1 queries) and persistent RO connection reuse
//! - Session-qualified process aggregation so cross-restart unverified PIDs
//!   never collide
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{Arc, RwLock},
};

use rusqlite::Connection;

use crate::common::clean_name;

use super::{
    aggregate::floor_window,
    model::{GapReason, Granularity, MetricKind, SpanSet, Stat, SystemFrame},
    recent::RecentBuffer,
    storage,
};

/// Human-friendly aligned bucket steps. Every step >= 5s divides cleanly into
/// 5s Short frames, and every step >= 1m divides cleanly into 1m Long frames,
/// eliminating live-refresh bucket jitter and spurious boundary-split partials.
const ALIGNED_BUCKET_STEPS_MS: &[i64] = &[
    1_000,      // 1s
    5_000,      // 5s
    10_000,     // 10s
    15_000,     // 15s
    30_000,     // 30s
    60_000,     // 1m
    120_000,    // 2m
    300_000,    // 5m
    600_000,    // 10m
    900_000,    // 15m
    1_800_000,  // 30m
    3_600_000,  // 1h
    7_200_000,  // 2h
    10_800_000, // 3h
    21_600_000, // 6h
    43_200_000, // 12h
    86_400_000, // 24h
];

/// Chooses the smallest aligned bucket step that fits within `max_buckets`.
pub fn aligned_bucket_step(span_ms: i64, max_buckets: usize) -> i64 {
    let cols = max_buckets.max(1) as f64;
    let raw = (span_ms.max(1) as f64 / cols).ceil() as i64;
    for &step in ALIGNED_BUCKET_STEPS_MS {
        if step >= raw {
            return step;
        }
    }
    let day = 86_400_000i64;
    ((raw + day - 1) / day).max(1) * day
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayTarget {
    Instance { key: String, name: String },
    Program { name: String },
}

impl OverlayTarget {
    pub fn label(&self) -> &str {
        match self {
            Self::Instance { name, .. } | Self::Program { name } => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryRequest {
    pub seq: u64,
    pub metric: MetricKind,
    pub start_ms: i64,
    pub end_ms: i64,
    pub buckets: usize,
    pub cursor_ms: Option<i64>,
    pub range: Option<(i64, i64)>,
    pub overlay: Option<OverlayTarget>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartBucket {
    pub start_ms: i64,
    pub end_ms: i64,
    pub avg: Option<f64>,
    pub max: Option<f64>,
    pub max_at_ms: Option<i64>,
    pub count: u32,
    pub partial: bool,
    pub granularity: Option<Granularity>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessSnapshotRow {
    pub instance_key: String,
    pub pid: u32,
    pub start_time: u64,
    pub name: String,
    pub identity_verified: bool,
    pub cpu_avg: Option<f64>,
    pub cpu_peak: Option<f64>,
    pub memory_peak: Option<f64>,
    pub disk_bps: Option<f64>,
    pub disk_bytes_est: u64,
    pub network_bps: Option<f64>,
    pub network_bytes_est: u64,
    pub network_partial: bool,
    pub gpu_avg: Option<f64>,
    pub recorded_ms: u64,
    pub partial: bool,
    pub exited: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessGroupStats {
    pub name: String,
    /// Peak concurrent instances observed simultaneously in a sample or frame.
    pub max_concurrent: usize,
    /// Total distinct process instances belonging to this group in the interval.
    pub total_instances: usize,
    pub cpu_avg: Option<f64>,
    pub cpu_peak: Option<f64>,
    pub memory_peak: Option<f64>,
    pub disk_bps: Option<f64>,
    pub disk_bytes_est: u64,
    pub network_bps: Option<f64>,
    pub network_bytes_est: u64,
    pub network_partial: bool,
    pub gpu_avg: Option<f64>,
    pub recorded_ms: u64,
    pub partial: bool,
    pub all_exited: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstantSnapshot {
    pub time_ms: i64,
    pub end_ms: i64,
    pub granularity: Granularity,
    pub partial: bool,
    pub dropped: u64,
    pub cpu_avg: Option<f64>,
    pub memory_used: Option<f64>,
    pub memory_total: u64,
    pub disk_read_bps: Option<f64>,
    pub disk_write_bps: Option<f64>,
    pub network_rx_bps: Option<f64>,
    pub network_tx_bps: Option<f64>,
    pub gpu_avg: Option<f64>,
    pub processes: Vec<ProcessSnapshotRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IntervalStats {
    pub start_ms: i64,
    pub end_ms: i64,
    pub actual_start_ms: Option<i64>,
    pub actual_end_ms: Option<i64>,
    pub covered_ms: u64,
    pub partial: bool,
    pub dropped: u64,
    pub cpu_avg: Option<f64>,
    pub cpu_peak: Option<f64>,
    pub cpu_peak_at_ms: Option<i64>,
    pub memory_peak: Option<f64>,
    pub memory_total: u64,
    pub disk_read_avg: Option<f64>,
    pub disk_write_avg: Option<f64>,
    pub disk_peak: Option<f64>,
    pub network_rx_avg: Option<f64>,
    pub network_tx_avg: Option<f64>,
    pub network_peak: Option<f64>,
    pub gpu_avg: Option<f64>,
    pub gpu_peak: Option<f64>,
    pub processes: Vec<ProcessSnapshotRow>,
    pub process_groups: Vec<ProcessGroupStats>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DetailScope {
    /// Aggregated over the entire visible zoom window `[start_ms, end_ms)`.
    #[default]
    Window,
    /// Aggregated over the chart column bucket containing `cursor_ms`.
    Bucket { start_ms: i64, end_ms: i64 },
    /// Aggregated over the user's explicit `[` / `]` range selection.
    Range,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueryResponse {
    pub seq: u64,
    pub metric: MetricKind,
    pub start_ms: i64,
    pub end_ms: i64,
    pub max_scale: Option<f64>,
    pub chart: Vec<ChartBucket>,
    pub overlay_chart: Option<Vec<Option<f64>>>,
    pub overlay_label: Option<String>,
    pub detail_scope: DetailScope,
    pub gap_reason: Option<GapReason>,
    pub snapshot: Option<InstantSnapshot>,
    pub interval: Option<IntervalStats>,
    pub db_range: Option<(i64, i64)>,
    pub latest_ms: Option<i64>,
    pub tier_label: Option<Granularity>,
}

/// Persistent read-only query runner owned by the `history-query` thread.
pub struct QueryRunner {
    db_path: Option<std::path::PathBuf>,
    conn: Option<Connection>,
}

impl QueryRunner {
    pub fn new(db_path: Option<std::path::PathBuf>) -> Self {
        Self {
            db_path,
            conn: None,
        }
    }

    pub fn invalidate(&mut self) {
        self.conn = None;
    }

    fn ensure_conn(&mut self) -> Option<&Connection> {
        if self.conn.is_none()
            && let Some(path) = self.db_path.as_deref()
            && path.exists()
        {
            match storage::open_ro(path) {
                Ok(conn) => self.conn = Some(conn),
                Err(err) => {
                    tracing::warn!(%err, path = %path.display(), "history RO open failed");
                }
            }
        }
        self.conn.as_ref()
    }

    pub fn execute(
        &mut self,
        recent: &Arc<RwLock<RecentBuffer>>,
        req: &QueryRequest,
    ) -> QueryResponse {
        let conn = self.ensure_conn();
        let had_conn = conn.is_some();
        let resp = execute_with_conn(conn, recent, req);
        // If DB file was replaced, removed, or an existing handle returned a
        // SQL error while the file exists, close so the next query reopens cleanly.
        if had_conn && resp.db_range.is_none() {
            let needs_reopen = match self.db_path.as_deref() {
                Some(p) if !p.exists() => true,
                Some(_) => self
                    .conn
                    .as_ref()
                    .is_some_and(|c| storage::db_range(c).is_err()),
                None => false,
            };
            if needs_reopen {
                self.conn = None;
            }
        }
        resp
    }
}

/// Convenience one-shot query entry point (useful in tests).
#[allow(dead_code)]
pub fn execute_query(
    db_path: Option<&Path>,
    recent: &Arc<RwLock<RecentBuffer>>,
    req: &QueryRequest,
) -> QueryResponse {
    let conn = db_path
        .filter(|p| p.exists())
        .and_then(|p| storage::open_ro(p).ok());
    execute_with_conn(conn.as_ref(), recent, req)
}

/// Computes the handoff start timestamp for `Raw` samples so a boundary `Short`
/// frame overlapping `raw_start` is used cleanly in full instead of being
/// discarded and leaving a gap.
fn align_raw_start(raw_start: i64, short_frames: &[(i64, SystemFrame)]) -> i64 {
    for (_, f) in short_frames {
        if f.window_start_ms < raw_start && f.window_end_ms > raw_start {
            return f.window_end_ms;
        }
    }
    raw_start
}

pub fn execute_with_conn(
    conn: Option<&Connection>,
    recent: &Arc<RwLock<RecentBuffer>>,
    req: &QueryRequest,
) -> QueryResponse {
    let start_ms = req.start_ms;
    let end_ms = req.end_ms.max(start_ms + 1);
    let span_ms = end_ms - start_ms;
    let step_ms = aligned_bucket_step(span_ms, req.buckets.max(1));
    let grid_start = floor_window(start_ms, step_ms);
    let grid_end = floor_window(end_ms.saturating_sub(1), step_ms).saturating_add(step_ms);
    let bucket_count = (((grid_end - grid_start) / step_ms) as usize).max(1);
    let load_start = grid_start.min(start_ms);
    let load_end = grid_end.max(end_ms);

    let short_frames = conn
        .and_then(|c| {
            storage::load_frames_only(c, Granularity::Short, load_start, load_end)
                .map_err(|err| tracing::warn!(%err, "history short frame query failed"))
                .ok()
        })
        .unwrap_or_default();
    let long_frames = conn
        .and_then(|c| {
            storage::load_frames_only(c, Granularity::Long, load_start, load_end)
                .map_err(|err| tracing::warn!(%err, "history long frame query failed"))
                .ok()
        })
        .unwrap_or_default();

    let (recent_range, raw_points, raw_mem_total) = {
        let buf = recent.read().unwrap_or_else(|e| e.into_inner());
        let range = buf.range();
        let raw_start = range
            .map(|(rs, _)| align_raw_start(rs, &short_frames).max(load_start))
            .unwrap_or(load_end);
        let pts = if raw_start < load_end {
            buf.metric_points(req.metric, raw_start, load_end)
        } else {
            Vec::new()
        };
        (range, pts, buf.max_memory_total())
    };

    let db_range = conn.and_then(|c| storage::db_range(c).ok().flatten());
    let latest_ms = match (recent_range, db_range) {
        (Some((_, r)), Some((_, d))) => Some(r.max(d)),
        (Some((_, r)), None) => Some(r),
        (None, Some((_, d))) => Some(d),
        (None, None) => None,
    };

    let mut chart: Vec<ChartBucket> = (0..bucket_count)
        .map(|i| {
            let bs = grid_start.saturating_add(i as i64 * step_ms);
            let be = bs.saturating_add(step_ms);
            ChartBucket {
                start_ms: bs,
                end_ms: be.max(bs + 1),
                avg: None,
                max: None,
                max_at_ms: None,
                count: 0,
                partial: false,
                granularity: None,
            }
        })
        .collect();

    let mut stats_acc = vec![Stat::default(); bucket_count];
    let mut covered = SpanSet::default();
    let mut max_scale: Option<f64> = match req.metric {
        MetricKind::Cpu | MetricKind::Gpu => Some(100.0),
        MetricKind::Memory if raw_mem_total > 0 => Some(raw_mem_total as f64),
        _ => None,
    };

    let bucket_range = |s: i64, e: i64| -> Option<(usize, usize)> {
        let cs = s.max(grid_start);
        let ce = e.min(grid_end);
        if cs >= ce {
            return None;
        }
        let i0 = ((cs - grid_start) / step_ms).clamp(0, bucket_count as i64 - 1) as usize;
        let i1 = (((ce - 1) - grid_start) / step_ms).clamp(0, bucket_count as i64 - 1) as usize;
        Some((i0, i1))
    };

    // Tier 1: In-memory Raw samples (aligned cleanly after any overlapping boundary Short frame).
    if let Some((rs, re)) = recent_range
        && !raw_points.is_empty()
    {
        let raw_start = align_raw_start(rs, &short_frames).max(load_start);
        let raw_end = re.min(load_end);
        if raw_start < raw_end {
            for p in &raw_points {
                let ps = p.wall_ms.saturating_sub(p.covered_ms as i64).max(raw_start);
                let pe = p.wall_ms.min(raw_end);
                if let Some((i0, i1)) = bucket_range(ps, pe) {
                    for idx in i0..=i1 {
                        stats_acc[idx].push(p.value, p.wall_ms);
                        chart[idx].granularity = Some(Granularity::Raw);
                    }
                }
            }
            covered.add(raw_start, raw_end);
        }
    }

    // Tier 2: Short (5s) frames for spans not covered by Raw.
    for (_, f) in &short_frames {
        if covered.overlaps(f.window_start_ms, f.window_end_ms) {
            continue;
        }
        if req.metric == MetricKind::Memory && f.memory_total > 0 {
            max_scale =
                Some(max_scale.map_or(f.memory_total as f64, |m| m.max(f.memory_total as f64)));
        }
        let st = f.metric_stat(req.metric);
        if !st.is_empty()
            && let Some((i0, i1)) = bucket_range(f.window_start_ms, f.window_end_ms)
        {
            for idx in i0..=i1 {
                stats_acc[idx].merge(&st);
                chart[idx].partial |= f.coverage.partial;
                chart[idx].granularity = Some(match chart[idx].granularity {
                    Some(prev) if prev < Granularity::Short => prev,
                    _ => Granularity::Short,
                });
            }
        }
        covered.add(f.window_start_ms, f.window_end_ms);
    }

    // Tier 3: Long (1m) frames for spans not covered by Raw or Short.
    for (_, f) in &long_frames {
        if covered.overlaps(f.window_start_ms, f.window_end_ms) {
            continue;
        }
        if req.metric == MetricKind::Memory && f.memory_total > 0 {
            max_scale =
                Some(max_scale.map_or(f.memory_total as f64, |m| m.max(f.memory_total as f64)));
        }
        let st = f.metric_stat(req.metric);
        if !st.is_empty()
            && let Some((i0, i1)) = bucket_range(f.window_start_ms, f.window_end_ms)
        {
            for idx in i0..=i1 {
                stats_acc[idx].merge(&st);
                chart[idx].partial |= f.coverage.partial;
                chart[idx].granularity = Some(match chart[idx].granularity {
                    Some(prev) if prev < Granularity::Long => prev,
                    _ => Granularity::Long,
                });
            }
        }
        covered.add(f.window_start_ms, f.window_end_ms);
    }

    // For long-range live follow (>= 1m buckets), suppress an incomplete trailing
    // bucket if earlier completed buckets exist, so the rightmost bar does not
    // jitter on every incoming sample (matching Argus's completed-bucket rule).
    let suppress_live_tail = req.cursor_ms.is_none()
        && req.range.is_none()
        && step_ms >= 60_000
        && end_ms < grid_end
        && chart.len() > 1
        && stats_acc[..stats_acc.len() - 1]
            .iter()
            .any(|st| !st.is_empty());

    let mut tier_counts = [0usize; 3];
    for (idx, (bucket, st)) in chart.iter_mut().zip(stats_acc.iter()).enumerate() {
        if suppress_live_tail && idx + 1 == bucket_count {
            bucket.granularity = None;
            continue;
        }
        if !st.is_empty() {
            bucket.avg = st.avg();
            bucket.max = Some(st.max);
            bucket.max_at_ms = Some(st.max_at_ms);
            bucket.count = st.count;
            match bucket.granularity {
                Some(Granularity::Raw) => tier_counts[0] += 1,
                Some(Granularity::Short) => tier_counts[1] += 1,
                Some(Granularity::Long) => tier_counts[2] += 1,
                None => {}
            }
        }
    }
    let used_tier = if tier_counts == [0, 0, 0] {
        None
    } else if tier_counts[2] >= tier_counts[1] && tier_counts[2] >= tier_counts[0] {
        Some(Granularity::Long)
    } else if tier_counts[1] >= tier_counts[0] {
        Some(Granularity::Short)
    } else {
        Some(Granularity::Raw)
    };

    let (detail_scope, snapshot, interval) = if let Some((rs, re)) = req.range {
        let lo = rs.min(re);
        let hi = rs.max(re);
        let snap = req.cursor_ms.and_then(|c| query_snapshot(conn, recent, c));
        let iv = query_interval(conn, recent, lo, hi, None, None);
        (DetailScope::Range, snap, Some(iv))
    } else if let Some(cursor) = req.cursor_ms {
        if cursor >= start_ms && cursor <= end_ms {
            let idx = ((cursor - grid_start).div_euclid(step_ms) as isize)
                .clamp(0, bucket_count as isize - 1) as usize;
            let b = &chart[idx];
            let scope = DetailScope::Bucket {
                start_ms: b.start_ms,
                end_ms: b.end_ms,
            };
            let has_any = covered.overlaps(b.start_ms, b.end_ms)
                || recent_range.is_some_and(|(rs, re)| rs < b.end_ms && re > b.start_ms);
            if has_any {
                let iv = query_interval(
                    conn,
                    recent,
                    b.start_ms,
                    b.end_ms,
                    Some(&short_frames),
                    Some(&long_frames),
                );
                if iv.covered_ms > 0 {
                    let snap = query_snapshot(conn, recent, cursor);
                    (scope, snap, Some(iv))
                } else {
                    (scope, None, None)
                }
            } else {
                // Cursor sits inside a genuine collection gap.
                (scope, None, None)
            }
        } else {
            let snap = query_snapshot(conn, recent, cursor);
            (
                DetailScope::Bucket {
                    start_ms: cursor,
                    end_ms: cursor.saturating_add(1),
                },
                snap,
                None,
            )
        }
    } else {
        // Window overview / Follow mode: aggregate the entire visible zoom window.
        let iv = query_interval(
            conn,
            recent,
            start_ms,
            end_ms,
            Some(&short_frames),
            Some(&long_frames),
        );
        let iv = (iv.covered_ms > 0).then_some(iv);
        (DetailScope::Window, None, iv)
    };

    if req.metric == MetricKind::Memory {
        if let Some(snap) = &snapshot
            && snap.memory_total > 0
        {
            max_scale = Some(max_scale.map_or(snap.memory_total as f64, |m| {
                m.max(snap.memory_total as f64)
            }));
        }
        if let Some(iv) = &interval
            && iv.memory_total > 0
        {
            max_scale =
                Some(max_scale.map_or(iv.memory_total as f64, |m| m.max(iv.memory_total as f64)));
        }
    }

    let gap_reason = if snapshot.is_none() && interval.is_none() {
        match detail_scope {
            DetailScope::Bucket {
                start_ms: bs,
                end_ms: be,
            } => Some(detect_gap_reason(conn, recent, bs, be)),
            _ => None,
        }
    } else {
        None
    };

    let (overlay_chart, overlay_label) = if let Some(target) = req.overlay.as_ref() {
        let mut ov_max: Vec<Option<f64>> = vec![None; bucket_count];
        let mut ov_covered = SpanSet::default();
        let (inst_key, prog_name) = match target {
            OverlayTarget::Instance { key, .. } => (Some(key.as_str()), None),
            OverlayTarget::Program { name } => (None, Some(name.as_str())),
        };
        if let Some((rs, re)) = recent_range {
            let raw_start = align_raw_start(rs, &short_frames).max(load_start);
            let raw_end = re.min(load_end);
            if raw_start < raw_end {
                let pts = {
                    let buf = recent.read().unwrap_or_else(|e| e.into_inner());
                    buf.overlay_points(req.metric, raw_start, raw_end, inst_key, prog_name)
                };
                for p in &pts {
                    let ps = p.wall_ms.saturating_sub(p.covered_ms as i64).max(raw_start);
                    let pe = p.wall_ms.min(raw_end);
                    if let Some((i0, i1)) = bucket_range(ps, pe) {
                        for slot in &mut ov_max[i0..=i1] {
                            *slot = Some(slot.map_or(p.value, |cur| cur.max(p.value)));
                        }
                    }
                }
                ov_covered.add(raw_start, raw_end);
            }
        }
        if let Some(conn) = conn {
            for gran in [Granularity::Short, Granularity::Long] {
                if let Ok(frames) = storage::load_overlay_frames(
                    conn, gran, load_start, load_end, req.metric, inst_key, prog_name,
                ) {
                    for (fs, fe, val) in frames {
                        if ov_covered.overlaps(fs, fe) {
                            continue;
                        }
                        if let Some((i0, i1)) = bucket_range(fs, fe) {
                            for slot in &mut ov_max[i0..=i1] {
                                *slot = Some(slot.map_or(val, |cur| cur.max(val)));
                            }
                        }
                        ov_covered.add(fs, fe);
                    }
                }
            }
        }
        if suppress_live_tail && let Some(last) = ov_max.last_mut() {
            *last = None;
        }
        (Some(ov_max), Some(target.label().to_owned()))
    } else {
        (None, None)
    };

    QueryResponse {
        seq: req.seq,
        metric: req.metric,
        start_ms,
        end_ms,
        max_scale,
        chart,
        overlay_chart,
        overlay_label,
        detail_scope,
        gap_reason,
        snapshot,
        interval,
        db_range,
        latest_ms,
        tier_label: used_tier,
    }
}

fn detect_gap_reason(
    conn: Option<&Connection>,
    recent: &Arc<RwLock<RecentBuffer>>,
    start_ms: i64,
    end_ms: i64,
) -> GapReason {
    {
        let buf = recent.read().unwrap_or_else(|e| e.into_inner());
        if let Some(reason) = buf.gap_reason_for(start_ms, end_ms) {
            return reason;
        }
    }
    if let Some(conn) = conn {
        if let Ok(Some(reason)) = storage::load_gap_reason(conn, start_ms, end_ms) {
            return reason;
        }
        let mid = start_ms + (end_ms - start_ms) / 2;
        if let Ok((prev, next)) = storage::adjacent_frame_sessions(conn, mid) {
            return match (prev, next) {
                (Some(p), Some(n)) if p != n => GapReason::NotRunning,
                (None, Some(_)) => GapReason::NotRunning,
                _ => GapReason::Unknown,
            };
        }
    }
    GapReason::Unknown
}

fn query_snapshot(
    conn: Option<&Connection>,
    recent: &Arc<RwLock<RecentBuffer>>,
    cursor_ms: i64,
) -> Option<InstantSnapshot> {
    // Prefer Raw in-memory snapshot whose true covered span includes `cursor_ms`.
    {
        let buf = recent.read().unwrap_or_else(|e| e.into_inner());
        if let Some(snap) = buf.snapshot_at(cursor_ms) {
            let dur = snap.covered_ms.max(1);
            let secs = dur as f64 / 1000.0;
            let processes = snap
                .processes
                .into_iter()
                .map(|r| ProcessSnapshotRow {
                    instance_key: r.instance_key,
                    pid: r.pid,
                    start_time: r.start_time,
                    name: r.name,
                    identity_verified: r.identity_verified,
                    cpu_avg: r.cpu_percent,
                    cpu_peak: r.cpu_percent,
                    memory_peak: Some(r.memory_bytes as f64),
                    disk_bps: r.disk_bps.map(|v| v as f64),
                    disk_bytes_est: r.disk_bps.map_or(0, |b| (b as f64 * secs).round() as u64),
                    network_bps: r.network_bps.map(|v| v as f64),
                    network_bytes_est: r
                        .network_bps
                        .map_or(0, |b| (b as f64 * secs).round() as u64),
                    network_partial: r.network_partial,
                    gpu_avg: r.gpu_percent,
                    recorded_ms: dur,
                    partial: false,
                    exited: r.exited,
                })
                .collect();
            return Some(InstantSnapshot {
                time_ms: snap.start_ms,
                end_ms: snap.end_ms,
                granularity: Granularity::Raw,
                partial: false,
                dropped: 0,
                cpu_avg: snap.cpu,
                memory_used: snap.memory_used.map(|v| v as f64),
                memory_total: snap.memory_total,
                disk_read_bps: snap.disk_read.map(|v| v as f64),
                disk_write_bps: snap.disk_write.map(|v| v as f64),
                network_rx_bps: snap.network_rx.map(|v| v as f64),
                network_tx_bps: snap.network_tx.map(|v| v as f64),
                gpu_avg: snap.gpu,
                processes,
            });
        }
    }

    // Fall back to Short (5s) then Long (1m) frame strictly containing `cursor_ms`.
    // Never snap into a different period when the cursor sits in a gap.
    let conn = conn?;
    for gran in [Granularity::Short, Granularity::Long] {
        let frames = storage::load_frames_only(conn, gran, cursor_ms, cursor_ms + 1).ok()?;
        if let Some((id, mut f)) = frames
            .into_iter()
            .find(|(_, f)| f.window_start_ms <= cursor_ms && cursor_ms < f.window_end_ms)
        {
            f.processes = storage::load_frame_processes(conn, id).unwrap_or_default();
            return Some(frame_to_snapshot(f));
        }
    }
    None
}

fn frame_to_snapshot(f: SystemFrame) -> InstantSnapshot {
    let processes = f
        .processes
        .into_iter()
        .map(|p| ProcessSnapshotRow {
            instance_key: p.instance_key,
            pid: p.pid,
            start_time: p.start_time,
            name: p.name,
            identity_verified: p.identity_verified,
            cpu_avg: p.cpu.avg(),
            cpu_peak: p.cpu.peak().map(|(v, _)| v),
            memory_peak: p.memory.peak().map(|(v, _)| v),
            disk_bps: p.disk_bps.avg(),
            disk_bytes_est: p.disk_bytes_est,
            network_bps: p.network_bps.avg(),
            network_bytes_est: p.network_bytes_est,
            network_partial: p.network_partial,
            gpu_avg: p.gpu.avg(),
            recorded_ms: p.recorded_ms,
            partial: p.partial,
            exited: p.exited,
        })
        .collect();
    InstantSnapshot {
        time_ms: f.window_start_ms,
        end_ms: f.window_end_ms,
        granularity: f.granularity,
        partial: f.coverage.partial,
        dropped: f.coverage.dropped,
        cpu_avg: f.cpu.avg(),
        memory_used: f.memory_used.avg(),
        memory_total: f.memory_total,
        disk_read_bps: f.disk_read.avg(),
        disk_write_bps: f.disk_write.avg(),
        network_rx_bps: f.network_rx.avg(),
        network_tx_bps: f.network_tx.avg(),
        gpu_avg: f.gpu.avg(),
        processes,
    }
}

fn query_interval(
    conn: Option<&Connection>,
    recent: &Arc<RwLock<RecentBuffer>>,
    start_ms: i64,
    end_ms: i64,
    preloaded_short: Option<&[(i64, SystemFrame)]>,
    preloaded_long: Option<&[(i64, SystemFrame)]>,
) -> IntervalStats {
    let end_ms = end_ms.max(start_ms + 1);
    let mut covered = SpanSet::default();
    let mut cpu = Stat::default();
    let mut mem = Stat::default();
    let mut mem_total = 0u64;
    let mut disk_r = Stat::default();
    let mut disk_w = Stat::default();
    let mut disk_tot = Stat::default();
    let mut net_rx = Stat::default();
    let mut net_tx = Stat::default();
    let mut net_tot = Stat::default();
    let mut gpu = Stat::default();
    let mut actual_start: Option<i64> = None;
    let mut actual_end: Option<i64> = None;
    let mut covered_ms = 0u64;
    let mut partial = false;
    let mut dropped = 0u64;
    // Keyed by `(session_id, instance_key)` so cross-restart unverified PIDs never merge.
    let mut procs: BTreeMap<(String, String), ProcAccum> = BTreeMap::new();
    // Keyed by normalized program name for true concurrent per-tick/per-frame aggregation.
    let mut groups: BTreeMap<String, ProcessGroupAccum> = BTreeMap::new();

    let mut touch_bounds = |s: i64, e: i64| {
        actual_start = Some(actual_start.map_or(s, |a| a.min(s)));
        actual_end = Some(actual_end.map_or(e, |a| a.max(e)));
    };

    let owned_short: Vec<(i64, SystemFrame)>;
    let short_slice: &[(i64, SystemFrame)] = match preloaded_short {
        Some(slice) => slice,
        None => {
            owned_short = conn
                .and_then(|c| {
                    storage::load_frames_only(c, Granularity::Short, start_ms, end_ms).ok()
                })
                .unwrap_or_default();
            &owned_short
        }
    };

    // Tier 1: In-memory Raw samples inside `[start_ms, end_ms)`.
    {
        let buf = recent.read().unwrap_or_else(|e| e.into_inner());
        if let Some((rs, re)) = buf.range() {
            let clip_s = align_raw_start(rs, short_slice).max(start_ms);
            let clip_e = re.min(end_ms);
            if clip_s < clip_e {
                let raw = buf.interval_summary(clip_s, clip_e);
                if !raw.spans.is_empty() {
                    cpu.merge(&raw.cpu);
                    mem.merge(&raw.memory_used);
                    mem_total = mem_total.max(raw.memory_total);
                    disk_r.merge(&raw.disk_read);
                    disk_w.merge(&raw.disk_write);
                    disk_tot.merge(&raw.disk_total);
                    net_rx.merge(&raw.network_rx);
                    net_tx.merge(&raw.network_tx);
                    net_tot.merge(&raw.network_total);
                    gpu.merge(&raw.gpu);
                    for p in raw.processes {
                        let key = (p.session_id, p.instance_key.clone());
                        let acc = procs.entry(key).or_insert_with(|| {
                            ProcAccum::new(
                                p.instance_key,
                                p.pid,
                                p.start_time,
                                p.name.clone(),
                                p.identity_verified,
                            )
                        });
                        acc.name = p.name;
                        acc.cpu.merge(&p.cpu);
                        acc.memory.merge(&p.memory);
                        acc.disk_bps.merge(&p.disk_bps);
                        acc.disk_bytes_est = acc.disk_bytes_est.saturating_add(p.disk_bytes_est);
                        acc.network_bps.merge(&p.network_bps);
                        acc.network_bytes_est =
                            acc.network_bytes_est.saturating_add(p.network_bytes_est);
                        acc.network_partial |= p.network_partial;
                        acc.gpu.merge(&p.gpu);
                        acc.recorded_ms = acc.recorded_ms.saturating_add(p.recorded_ms);
                        acc.partial |= p.partial;
                        acc.exited |= p.exited;
                    }
                    for g in raw.groups {
                        let key = clean_name(&g.name).into_owned();
                        let acc = groups
                            .entry(key.clone())
                            .or_insert_with(|| ProcessGroupAccum::new(key));
                        acc.merge_raw(&g);
                    }
                    if let Some((bs, be)) = raw.spans.bounds() {
                        touch_bounds(bs, be);
                    }
                    covered_ms = covered_ms.saturating_add(raw.spans.total_ms());
                    covered.add(clip_s, clip_e);
                }
            }
        }
    }

    // Tier 2 & 3: Persisted Short then Long frames using SQL GROUP BY fast-path
    // when accepted frames form a clean contiguous sub-range, falling back to
    // per-frame batched JOINs if intra-tier overlapping frames were skipped.
    if let Some(conn) = conn {
        let owned_long: Vec<(i64, SystemFrame)>;
        let long_slice: &[(i64, SystemFrame)] = match preloaded_long {
            Some(slice) => slice,
            None => {
                owned_long = storage::load_frames_only(conn, Granularity::Long, start_ms, end_ms)
                    .unwrap_or_default();
                &owned_long
            }
        };

        let merge_proc = |procs: &mut BTreeMap<(String, String), ProcAccum>,
                          session_id: String,
                          p: super::model::ProcessFrame,
                          extra_partial: bool| {
            let key = (session_id, p.instance_key.clone());
            let acc = procs.entry(key).or_insert_with(|| {
                ProcAccum::new(
                    p.instance_key,
                    p.pid,
                    p.start_time,
                    p.name.clone(),
                    p.identity_verified,
                )
            });
            acc.name = p.name;
            acc.cpu.merge(&p.cpu);
            acc.memory.merge(&p.memory);
            acc.disk_bps.merge(&p.disk_bps);
            acc.disk_bytes_est = acc.disk_bytes_est.saturating_add(p.disk_bytes_est);
            acc.network_bps.merge(&p.network_bps);
            acc.network_bytes_est = acc.network_bytes_est.saturating_add(p.network_bytes_est);
            acc.network_partial |= p.network_partial;
            acc.gpu.merge(&p.gpu);
            acc.recorded_ms = acc.recorded_ms.saturating_add(p.recorded_ms);
            acc.partial |= p.partial || extra_partial;
            acc.exited |= p.exited;
        };

        for (gran, frames) in [
            (Granularity::Short, short_slice),
            (Granularity::Long, long_slice),
        ] {
            let mut accepted_ids: HashMap<i64, (u64, bool)> = HashMap::new();
            let mut rejected_spans: Vec<(i64, i64)> = Vec::new();
            let mut acc_bounds: Option<(i64, i64)> = None;

            for &(id, ref f) in frames {
                if f.window_end_ms <= start_ms || f.window_start_ms >= end_ms {
                    continue;
                }
                if covered.overlaps(f.window_start_ms, f.window_end_ms) {
                    rejected_spans.push((f.window_start_ms, f.window_end_ms));
                    continue;
                }
                let boundary_overflow = f.window_start_ms < start_ms || f.window_end_ms > end_ms;
                accepted_ids.insert(id, (f.coverage.recorded_ms.max(1), boundary_overflow));
                acc_bounds = Some(match acc_bounds {
                    Some((lo, hi)) => (lo.min(f.window_start_ms), hi.max(f.window_end_ms)),
                    None => (f.window_start_ms, f.window_end_ms),
                });
                touch_bounds(f.window_start_ms, f.window_end_ms);
                cpu.merge(&f.cpu);
                mem.merge(&f.memory_used);
                mem_total = mem_total.max(f.memory_total);
                disk_r.merge(&f.disk_read);
                disk_w.merge(&f.disk_write);
                disk_tot.merge(&f.disk_total);
                net_rx.merge(&f.network_rx);
                net_tx.merge(&f.network_tx);
                net_tot.merge(&f.network_total);
                gpu.merge(&f.gpu);
                covered_ms = covered_ms.saturating_add(f.coverage.recorded_ms);
                dropped = dropped.saturating_add(f.coverage.dropped);
                partial |= f.coverage.partial || boundary_overflow;
                covered.add(f.window_start_ms, f.window_end_ms);
            }

            let Some((acc_lo, acc_hi)) = acc_bounds else {
                continue;
            };
            let clean_subrange = rejected_spans
                .iter()
                .all(|&(rs, re)| re <= acc_lo || rs >= acc_hi);
            if clean_subrange {
                if let Ok(rows) = storage::aggregate_processes_for_range(
                    conn, gran, acc_lo, acc_hi, start_ms, end_ms,
                ) {
                    for (session_id, p) in rows {
                        merge_proc(&mut procs, session_id, p, false);
                    }
                }
                if let Ok(grows) = storage::aggregate_process_groups_for_range(
                    conn, gran, acc_lo, acc_hi, start_ms, end_ms,
                ) {
                    for g in grows {
                        let key = clean_name(&g.name).into_owned();
                        let acc = groups
                            .entry(key.clone())
                            .or_insert_with(|| ProcessGroupAccum::new(key));
                        acc.merge_stored(&g);
                    }
                }
            } else if let Ok(rows) = storage::load_processes_for_range(conn, gran, start_ms, end_ms)
            {
                let mut per_frame: HashMap<(i64, String), FrameGroupScratch> = HashMap::new();
                for (frame_id, session_id, p) in rows {
                    let Some(&(frame_rec_ms, boundary_overflow)) = accepted_ids.get(&frame_id)
                    else {
                        continue;
                    };
                    let gname = clean_name(&p.name).into_owned();
                    per_frame
                        .entry((frame_id, gname))
                        .or_insert_with(|| FrameGroupScratch::new(frame_rec_ms))
                        .push(&p, boundary_overflow);
                    merge_proc(&mut procs, session_id, p, boundary_overflow);
                }
                for ((_, name), scratch) in per_frame {
                    let acc = groups
                        .entry(name.clone())
                        .or_insert_with(|| ProcessGroupAccum::new(name));
                    scratch.fold_into(acc);
                }
            }
        }
    }

    let expected_ms = (end_ms - start_ms).max(0) as u64;
    if dropped > 0 {
        partial = true;
    }

    let processes: Vec<ProcessSnapshotRow> = procs
        .into_values()
        .map(|a| ProcessSnapshotRow {
            instance_key: a.instance_key,
            pid: a.pid,
            start_time: a.start_time,
            name: a.name,
            identity_verified: a.identity_verified,
            cpu_avg: a.cpu.avg(),
            cpu_peak: a.cpu.peak().map(|(v, _)| v),
            memory_peak: a.memory.peak().map(|(v, _)| v),
            disk_bps: a.disk_bps.avg(),
            disk_bytes_est: a.disk_bytes_est,
            network_bps: a.network_bps.avg(),
            network_bytes_est: a.network_bytes_est,
            network_partial: a.network_partial,
            gpu_avg: a.gpu.avg(),
            recorded_ms: a.recorded_ms,
            partial: a.partial || a.recorded_ms < expected_ms,
            exited: a.exited,
        })
        .collect();

    let mut group_meta: HashMap<String, (usize, bool)> = HashMap::new();
    for p in &processes {
        let key = clean_name(&p.name).into_owned();
        let entry = group_meta.entry(key).or_insert((0, true));
        entry.0 += 1;
        entry.1 &= p.exited;
    }
    let process_groups = groups
        .into_values()
        .map(|a| {
            let (total_instances, all_exited) = group_meta
                .get(&a.name)
                .copied()
                .unwrap_or((a.max_concurrent.max(1), false));
            let recorded_ms = a.recorded_ms.min(expected_ms);
            let avg_or_none = |sum: f64, w_ms: u64| {
                if w_ms > 0 {
                    Some(sum / w_ms as f64)
                } else {
                    None
                }
            };
            ProcessGroupStats {
                name: a.name,
                max_concurrent: a.max_concurrent.clamp(1, total_instances.max(1)),
                total_instances,
                cpu_avg: avg_or_none(a.cpu_w_sum, a.cpu_w_ms),
                cpu_peak: a.cpu_peak,
                memory_peak: a.memory_peak,
                disk_bps: avg_or_none(a.disk_w_sum, a.disk_w_ms),
                disk_bytes_est: a.disk_bytes_est,
                network_bps: avg_or_none(a.net_w_sum, a.net_w_ms),
                network_bytes_est: a.net_bytes_est,
                network_partial: a.net_partial,
                gpu_avg: avg_or_none(a.gpu_w_sum, a.gpu_w_ms),
                recorded_ms,
                partial: a.partial || recorded_ms < expected_ms,
                all_exited,
            }
        })
        .collect();

    IntervalStats {
        start_ms,
        end_ms,
        actual_start_ms: actual_start,
        actual_end_ms: actual_end,
        covered_ms,
        partial,
        dropped,
        cpu_avg: cpu.avg(),
        cpu_peak: cpu.peak().map(|(v, _)| v),
        cpu_peak_at_ms: cpu.peak().map(|(_, t)| t),
        memory_peak: mem.peak().map(|(v, _)| v),
        memory_total: mem_total,
        disk_read_avg: disk_r.avg(),
        disk_write_avg: disk_w.avg(),
        disk_peak: disk_tot.peak().map(|(v, _)| v),
        network_rx_avg: net_rx.avg(),
        network_tx_avg: net_tx.avg(),
        network_peak: net_tot.peak().map(|(v, _)| v),
        gpu_avg: gpu.avg(),
        gpu_peak: gpu.peak().map(|(v, _)| v),
        processes,
        process_groups,
    }
}

struct ProcessGroupAccum {
    name: String,
    max_concurrent: usize,
    cpu_w_sum: f64,
    cpu_w_ms: u64,
    cpu_peak: Option<f64>,
    memory_peak: Option<f64>,
    disk_w_sum: f64,
    disk_w_ms: u64,
    disk_bytes_est: u64,
    net_w_sum: f64,
    net_w_ms: u64,
    net_bytes_est: u64,
    net_partial: bool,
    gpu_w_sum: f64,
    gpu_w_ms: u64,
    recorded_ms: u64,
    partial: bool,
}

impl ProcessGroupAccum {
    fn new(name: String) -> Self {
        Self {
            name,
            max_concurrent: 0,
            cpu_w_sum: 0.0,
            cpu_w_ms: 0,
            cpu_peak: None,
            memory_peak: None,
            disk_w_sum: 0.0,
            disk_w_ms: 0,
            disk_bytes_est: 0,
            net_w_sum: 0.0,
            net_w_ms: 0,
            net_bytes_est: 0,
            net_partial: false,
            gpu_w_sum: 0.0,
            gpu_w_ms: 0,
            recorded_ms: 0,
            partial: false,
        }
    }

    fn merge_raw(&mut self, g: &super::recent::ProcessGroupRecentAgg) {
        self.max_concurrent = self.max_concurrent.max(g.max_concurrent);
        self.cpu_w_sum += g.cpu_w_sum;
        self.cpu_w_ms = self.cpu_w_ms.saturating_add(g.cpu_w_ms);
        if let Some(pk) = g.cpu_peak {
            self.cpu_peak = Some(self.cpu_peak.map_or(pk, |cur| cur.max(pk)));
        }
        if let Some(pk) = g.memory_peak {
            self.memory_peak = Some(self.memory_peak.map_or(pk, |cur| cur.max(pk)));
        }
        self.disk_w_sum += g.disk_w_sum;
        self.disk_w_ms = self.disk_w_ms.saturating_add(g.disk_w_ms);
        self.disk_bytes_est = self.disk_bytes_est.saturating_add(g.disk_bytes_est);
        self.net_w_sum += g.net_w_sum;
        self.net_w_ms = self.net_w_ms.saturating_add(g.net_w_ms);
        self.net_bytes_est = self.net_bytes_est.saturating_add(g.net_bytes_est);
        self.net_partial |= g.net_partial;
        self.gpu_w_sum += g.gpu_w_sum;
        self.gpu_w_ms = self.gpu_w_ms.saturating_add(g.gpu_w_ms);
        self.recorded_ms = self.recorded_ms.saturating_add(g.recorded_ms);
        self.partial |= g.partial;
    }

    fn merge_stored(&mut self, g: &storage::StoredProcessGroupAgg) {
        self.max_concurrent = self.max_concurrent.max(g.max_concurrent);
        self.cpu_w_sum += g.cpu_w_sum;
        self.cpu_w_ms = self.cpu_w_ms.saturating_add(g.cpu_w_ms);
        if let Some(pk) = g.cpu_peak {
            self.cpu_peak = Some(self.cpu_peak.map_or(pk, |cur| cur.max(pk)));
        }
        if let Some(pk) = g.memory_peak {
            self.memory_peak = Some(self.memory_peak.map_or(pk, |cur| cur.max(pk)));
        }
        self.disk_w_sum += g.disk_w_sum;
        self.disk_w_ms = self.disk_w_ms.saturating_add(g.disk_w_ms);
        self.disk_bytes_est = self.disk_bytes_est.saturating_add(g.disk_bytes_est);
        self.net_w_sum += g.net_w_sum;
        self.net_w_ms = self.net_w_ms.saturating_add(g.net_w_ms);
        self.net_bytes_est = self.net_bytes_est.saturating_add(g.net_bytes_est);
        self.net_partial |= g.net_partial;
        self.gpu_w_sum += g.gpu_w_sum;
        self.gpu_w_ms = self.gpu_w_ms.saturating_add(g.gpu_w_ms);
        self.recorded_ms = self.recorded_ms.saturating_add(g.recorded_ms);
        self.partial |= g.partial;
    }
}

struct FrameGroupScratch {
    frame_rec_ms: u64,
    inst_count: usize,
    live_count: usize,
    sum_rec: u64,
    cpu_w_sum: f64,
    has_cpu: bool,
    cpu_max_sum: f64,
    cpu_max_one: Option<f64>,
    cpu_max_live: f64,
    cpu_max_w: f64,
    mem_max_sum: f64,
    mem_max_one: Option<f64>,
    mem_max_live: f64,
    mem_max_w: f64,
    disk_w_sum: f64,
    has_disk: bool,
    disk_bytes_est: u64,
    net_w_sum: f64,
    has_net: bool,
    net_bytes_est: u64,
    net_partial: bool,
    gpu_w_sum: f64,
    has_gpu: bool,
    partial: bool,
}

impl FrameGroupScratch {
    fn new(frame_rec_ms: u64) -> Self {
        Self {
            frame_rec_ms: frame_rec_ms.max(1),
            inst_count: 0,
            live_count: 0,
            sum_rec: 0,
            cpu_w_sum: 0.0,
            has_cpu: false,
            cpu_max_sum: 0.0,
            cpu_max_one: None,
            cpu_max_live: 0.0,
            cpu_max_w: 0.0,
            mem_max_sum: 0.0,
            mem_max_one: None,
            mem_max_live: 0.0,
            mem_max_w: 0.0,
            disk_w_sum: 0.0,
            has_disk: false,
            disk_bytes_est: 0,
            net_w_sum: 0.0,
            has_net: false,
            net_bytes_est: 0,
            net_partial: false,
            gpu_w_sum: 0.0,
            has_gpu: false,
            partial: false,
        }
    }

    fn push(&mut self, p: &super::model::ProcessFrame, extra_partial: bool) {
        let rec = p.recorded_ms.max(1);
        let rec_f = rec as f64;
        self.inst_count += 1;
        if !p.exited {
            self.live_count += 1;
        }
        self.sum_rec = self.sum_rec.saturating_add(rec);
        if let Some(avg) = p.cpu.avg() {
            self.cpu_w_sum += avg * rec_f;
            self.has_cpu = true;
        }
        if let Some((pk, _)) = p.cpu.peak() {
            self.cpu_max_sum += pk;
            self.cpu_max_one = Some(self.cpu_max_one.map_or(pk, |cur| cur.max(pk)));
            if !p.exited {
                self.cpu_max_live += pk;
            }
            self.cpu_max_w += pk * rec_f;
        }
        if let Some((pk, _)) = p.memory.peak() {
            self.mem_max_sum += pk;
            self.mem_max_one = Some(self.mem_max_one.map_or(pk, |cur| cur.max(pk)));
            if !p.exited {
                self.mem_max_live += pk;
            }
            self.mem_max_w += pk * rec_f;
        }
        if let Some(avg) = p.disk_bps.avg() {
            self.disk_w_sum += avg * rec_f;
            self.has_disk = true;
        }
        self.disk_bytes_est = self.disk_bytes_est.saturating_add(p.disk_bytes_est);
        if let Some(avg) = p.network_bps.avg() {
            self.net_w_sum += avg * rec_f;
            self.has_net = true;
        }
        self.net_bytes_est = self.net_bytes_est.saturating_add(p.network_bytes_est);
        self.net_partial |= p.network_partial;
        if let Some(avg) = p.gpu.avg() {
            self.gpu_w_sum += avg * rec_f;
            self.has_gpu = true;
        }
        self.partial |= p.partial || extra_partial;
    }

    fn fold_into(self, acc: &mut ProcessGroupAccum) {
        let group_dur = self.frame_rec_ms.min(self.sum_rec.max(1));
        let conc = 1usize
            .max(self.live_count)
            .max(self.sum_rec.div_ceil(group_dur) as usize);
        acc.max_concurrent = acc.max_concurrent.max(conc);
        if self.has_cpu {
            acc.cpu_w_sum += self.cpu_w_sum;
            acc.cpu_w_ms = acc.cpu_w_ms.saturating_add(group_dur);
        }
        if let Some(one) = self.cpu_max_one {
            let pk = if conc >= self.inst_count {
                self.cpu_max_sum
            } else {
                one.max(self.cpu_max_live)
                    .max(self.cpu_max_w / group_dur as f64)
            };
            acc.cpu_peak = Some(acc.cpu_peak.map_or(pk, |cur| cur.max(pk)));
        }
        if let Some(one) = self.mem_max_one {
            let pk = if conc >= self.inst_count {
                self.mem_max_sum
            } else {
                one.max(self.mem_max_live)
                    .max(self.mem_max_w / group_dur as f64)
            };
            acc.memory_peak = Some(acc.memory_peak.map_or(pk, |cur| cur.max(pk)));
        }
        if self.has_disk {
            acc.disk_w_sum += self.disk_w_sum;
            acc.disk_w_ms = acc.disk_w_ms.saturating_add(group_dur);
        }
        acc.disk_bytes_est = acc.disk_bytes_est.saturating_add(self.disk_bytes_est);
        if self.has_net {
            acc.net_w_sum += self.net_w_sum;
            acc.net_w_ms = acc.net_w_ms.saturating_add(group_dur);
        }
        acc.net_bytes_est = acc.net_bytes_est.saturating_add(self.net_bytes_est);
        acc.net_partial |= self.net_partial;
        if self.has_gpu {
            acc.gpu_w_sum += self.gpu_w_sum;
            acc.gpu_w_ms = acc.gpu_w_ms.saturating_add(group_dur);
        }
        acc.recorded_ms = acc.recorded_ms.saturating_add(group_dur);
        acc.partial |= self.partial;
    }
}

struct ProcAccum {
    instance_key: String,
    pid: u32,
    start_time: u64,
    name: String,
    identity_verified: bool,
    cpu: Stat,
    memory: Stat,
    disk_bps: Stat,
    disk_bytes_est: u64,
    network_bps: Stat,
    network_bytes_est: u64,
    network_partial: bool,
    gpu: Stat,
    recorded_ms: u64,
    partial: bool,
    exited: bool,
}

impl ProcAccum {
    fn new(
        instance_key: String,
        pid: u32,
        start_time: u64,
        name: String,
        identity_verified: bool,
    ) -> Self {
        Self {
            instance_key,
            pid,
            start_time,
            name,
            identity_verified,
            cpu: Stat::default(),
            memory: Stat::default(),
            disk_bps: Stat::default(),
            disk_bytes_est: 0,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 0,
            partial: false,
            exited: false,
        }
    }
}

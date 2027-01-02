//! In-memory ring buffer holding every valid raw sample for the configured
//! recent window (default 10 minutes). Released on exit or manual clear.
use std::collections::{BTreeMap, VecDeque};

use crate::common::clean_name;

use super::model::{
    AcceptedEvent, GapMarker, GapReason, MetricKind, RawPayload, RawProcessSample, SpanSet, Stat,
    combine_pair,
};

#[derive(Clone, Debug)]
struct Entry {
    segment_id: u64,
    wall_ms: i64,
    covered_ms: u64,
    interval_ms: u64,
    payload: RawPayload,
}

#[derive(Clone, Debug)]
pub struct RecentSnapshot {
    pub start_ms: i64,
    pub end_ms: i64,
    pub covered_ms: u64,
    pub memory_total: u64,
    pub cpu: Option<f64>,
    pub memory_used: Option<u64>,
    pub disk_read: Option<u64>,
    pub disk_write: Option<u64>,
    pub network_rx: Option<u64>,
    pub network_tx: Option<u64>,
    pub gpu: Option<f64>,
    pub processes: Vec<RawProcessSample>,
}

/// Summary of a raw sample for a specific metric.
#[derive(Clone, Copy, Debug)]
pub struct RawPoint {
    pub wall_ms: i64,
    pub covered_ms: u64,
    pub value: f64,
}

/// Single-pass system + process aggregate over a raw in-memory slice `[start_ms, end_ms)`.
#[derive(Clone, Debug, Default)]
pub struct RecentIntervalSummary {
    pub spans: SpanSet,
    pub cpu: Stat,
    pub memory_used: Stat,
    pub memory_total: u64,
    pub disk_read: Stat,
    pub disk_write: Stat,
    pub disk_total: Stat,
    pub network_rx: Stat,
    pub network_tx: Stat,
    pub network_total: Stat,
    pub gpu: Stat,
    pub processes: Vec<ProcessRecentAgg>,
    pub groups: Vec<ProcessGroupRecentAgg>,
}

/// Time-aligned concurrent program-group aggregate over a raw in-memory slice.
#[derive(Clone, Debug)]
pub struct ProcessGroupRecentAgg {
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

#[derive(Clone, Debug)]
pub struct ProcessRecentAgg {
    pub session_id: String,
    pub instance_key: String,
    pub pid: u32,
    pub start_time: u64,
    pub name: String,
    pub identity_verified: bool,
    pub cpu: Stat,
    pub memory: Stat,
    pub disk_bps: Stat,
    pub disk_bytes_est: u64,
    pub network_bps: Stat,
    pub network_bytes_est: u64,
    pub network_partial: bool,
    pub gpu: Stat,
    pub recorded_ms: u64,
    pub partial: bool,
    pub exited: bool,
}

#[derive(Debug, Default)]
pub struct RecentBuffer {
    session_id: String,
    entries: VecDeque<Entry>,
    gaps: VecDeque<GapMarker>,
    max_span_ms: i64,
    dropped: u64,
}

impl RecentBuffer {
    pub fn new(session_id: String, max_span_ms: i64) -> Self {
        Self {
            session_id,
            entries: VecDeque::new(),
            gaps: VecDeque::new(),
            max_span_ms: max_span_ms.max(60_000),
            dropped: 0,
        }
    }

    pub fn set_max_span_ms(&mut self, max_span_ms: i64) {
        self.max_span_ms = max_span_ms.max(60_000);
        if let Some(latest) = self.entries.back().map(|e| e.wall_ms) {
            self.evict(latest);
        }
    }

    pub fn record_dropped(&mut self, count: u64) {
        self.dropped = self.dropped.saturating_add(count);
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.gaps.clear();
        self.dropped = 0;
    }

    pub fn record_gap(&mut self, gap: GapMarker) {
        if gap.end_ms > gap.start_ms {
            self.gaps.push_back(gap);
            while self.gaps.len() > 128 {
                self.gaps.pop_front();
            }
        }
    }

    pub fn gap_reason_for(&self, start_ms: i64, end_ms: i64) -> Option<GapReason> {
        self.gaps
            .iter()
            .rev()
            .find(|g| g.start_ms < end_ms && g.end_ms > start_ms)
            .map(|g| g.reason)
    }

    pub fn push(&mut self, accepted: AcceptedEvent) {
        if let Some(gap) = accepted.gap {
            self.record_gap(gap);
        }
        let wall_ms = accepted.event.wall_ms;
        self.entries.push_back(Entry {
            segment_id: accepted.segment_id,
            wall_ms,
            covered_ms: accepted.covered_ms.max(1),
            interval_ms: accepted.event.interval_ms.max(250),
            payload: accepted.event.payload,
        });
        self.evict(wall_ms);
    }

    fn evict(&mut self, latest_ms: i64) {
        let cutoff = latest_ms.saturating_sub(self.max_span_ms);
        while self.entries.front().is_some_and(|e| e.wall_ms < cutoff) {
            self.entries.pop_front();
        }
        while self.gaps.front().is_some_and(|g| g.end_ms < cutoff) {
            self.gaps.pop_front();
        }
    }

    /// Covered time range currently in memory (oldest start, latest end).
    pub fn range(&self) -> Option<(i64, i64)> {
        let first = self.entries.front()?;
        let last = self.entries.back()?;
        let start = first.wall_ms.saturating_sub(first.covered_ms as i64);
        Some((start, last.wall_ms))
    }

    /// Extracts valid points for a metric in `[start_ms, end_ms)`.
    pub fn metric_points(&self, metric: MetricKind, start_ms: i64, end_ms: i64) -> Vec<RawPoint> {
        let mut out = Vec::new();
        for e in &self.entries {
            if e.wall_ms < start_ms || e.wall_ms > end_ms {
                continue;
            }
            let sample_start = e.wall_ms.saturating_sub(e.covered_ms as i64);
            if sample_start >= end_ms || e.wall_ms <= start_ms {
                continue;
            }
            let value = match (metric, &e.payload) {
                (MetricKind::Cpu, RawPayload::System(s)) => s.cpu_percent,
                (MetricKind::Memory, RawPayload::System(s)) => Some(s.memory_used as f64),
                (
                    MetricKind::Disk,
                    RawPayload::Disks {
                        total_read_bps,
                        total_write_bps,
                        ..
                    },
                ) => combine_pair(*total_read_bps, *total_write_bps).map(|v| v as f64),
                (
                    MetricKind::Network,
                    RawPayload::Networks {
                        total_rx_bps,
                        total_tx_bps,
                        ..
                    },
                ) => combine_pair(*total_rx_bps, *total_tx_bps).map(|v| v as f64),
                (MetricKind::Gpu, RawPayload::Gpus { peak_usage, .. }) => *peak_usage,
                _ => None,
            };
            if let Some(v) = value.filter(|v| v.is_finite()) {
                out.push(RawPoint {
                    wall_ms: e.wall_ms,
                    covered_ms: e.covered_ms,
                    value: v,
                });
            }
        }
        out
    }

    /// Extracts valid points for a single process instance or grouped program
    /// name in `[start_ms, end_ms)` for chart overlay rendering.
    pub fn overlay_points(
        &self,
        metric: MetricKind,
        start_ms: i64,
        end_ms: i64,
        instance_key: Option<&str>,
        program_name: Option<&str>,
    ) -> Vec<RawPoint> {
        let mut out = Vec::new();
        for e in &self.entries {
            if e.wall_ms < start_ms || e.wall_ms > end_ms {
                continue;
            }
            let sample_start = e.wall_ms.saturating_sub(e.covered_ms as i64);
            if sample_start >= end_ms || e.wall_ms <= start_ms {
                continue;
            }
            let RawPayload::Processes(rows) = &e.payload else {
                continue;
            };
            let mut sum = 0.0f64;
            let mut matched = false;
            for r in rows {
                let hit = match (instance_key, program_name) {
                    (Some(key), _) => r.instance_key == key,
                    (None, Some(name)) => r.name == name,
                    _ => false,
                };
                if !hit {
                    continue;
                }
                let val = match metric {
                    MetricKind::Cpu => r.cpu_percent,
                    MetricKind::Memory => Some(r.memory_bytes as f64),
                    MetricKind::Disk => r.disk_bps.map(|v| v as f64),
                    MetricKind::Network => r.network_bps.map(|v| v as f64),
                    MetricKind::Gpu => r.gpu_percent,
                };
                if let Some(v) = val.filter(|v| v.is_finite()) {
                    sum += v;
                    matched = true;
                }
            }
            if matched {
                out.push(RawPoint {
                    wall_ms: e.wall_ms,
                    covered_ms: e.covered_ms,
                    value: sum,
                });
            }
        }
        out
    }

    /// Maximum memory_total observed in memory (used for Y-axis scaling).
    pub fn max_memory_total(&self) -> u64 {
        self.entries
            .iter()
            .filter_map(|e| match &e.payload {
                RawPayload::System(s) => Some(s.memory_total),
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }

    /// Finds the raw snapshot whose covered span contains `cursor_ms` (or is
    /// within one sample interval within the same segment). Never snaps across
    /// real collection gaps.
    pub fn snapshot_at(&self, cursor_ms: i64) -> Option<RecentSnapshot> {
        let mut anchor_idx: Option<usize> = None;
        let mut best_dist = i64::MAX;

        for (i, e) in self.entries.iter().enumerate() {
            let s = e.wall_ms.saturating_sub(e.covered_ms as i64);
            let grace = (e.interval_ms.min(2_000) / 2) as i64;
            if cursor_ms < s - grace || cursor_ms > e.wall_ms + grace {
                continue;
            }
            let dist = if cursor_ms >= s && cursor_ms <= e.wall_ms {
                0
            } else {
                (cursor_ms - e.wall_ms).abs().min((cursor_ms - s).abs())
            };
            if dist < best_dist {
                best_dist = dist;
                anchor_idx = Some(i);
            }
        }
        let anchor = &self.entries[anchor_idx?];
        let anchor_seg = anchor.segment_id;
        let anchor_end = anchor.wall_ms;
        let anchor_start = anchor_end.saturating_sub(anchor.covered_ms as i64);

        let update = |slot: &mut Option<usize>, idx: usize, e: &Entry| {
            if e.segment_id != anchor_seg {
                return;
            }
            let max_delta = e.interval_ms.max(anchor.interval_ms).min(5_000) as i64;
            let dist = (e.wall_ms - cursor_ms).abs();
            if dist > max_delta {
                return;
            }
            let replace = slot
                .as_ref()
                .is_none_or(|&prev| dist < (self.entries[prev].wall_ms - cursor_ms).abs());
            if replace {
                *slot = Some(idx);
            }
        };

        let mut best_proc: Option<usize> = None;
        let mut best_sys: Option<usize> = None;
        let mut best_disk: Option<usize> = None;
        let mut best_net: Option<usize> = None;
        let mut best_gpu: Option<usize> = None;

        for (i, e) in self.entries.iter().enumerate() {
            match e.payload {
                RawPayload::System(_) => update(&mut best_sys, i, e),
                RawPayload::Disks { .. } => update(&mut best_disk, i, e),
                RawPayload::Networks { .. } => update(&mut best_net, i, e),
                RawPayload::Gpus { .. } => update(&mut best_gpu, i, e),
                RawPayload::Processes(_) => update(&mut best_proc, i, e),
            }
        }

        let (cpu, memory_used, memory_total) = match best_sys.map(|i| &self.entries[i].payload) {
            Some(RawPayload::System(s)) => (s.cpu_percent, Some(s.memory_used), s.memory_total),
            _ => (None, None, 0),
        };
        let (disk_read, disk_write) = match best_disk.map(|i| &self.entries[i].payload) {
            Some(RawPayload::Disks {
                total_read_bps,
                total_write_bps,
                ..
            }) => (*total_read_bps, *total_write_bps),
            _ => (None, None),
        };
        let (network_rx, network_tx) = match best_net.map(|i| &self.entries[i].payload) {
            Some(RawPayload::Networks {
                total_rx_bps,
                total_tx_bps,
                ..
            }) => (*total_rx_bps, *total_tx_bps),
            _ => (None, None),
        };
        let gpu = match best_gpu.map(|i| &self.entries[i].payload) {
            Some(RawPayload::Gpus { peak_usage, .. }) => *peak_usage,
            _ => None,
        };
        let processes = match best_proc.map(|i| &self.entries[i].payload) {
            Some(RawPayload::Processes(rows)) => rows.clone(),
            _ => Vec::new(),
        };
        let covered_ms = best_proc
            .or(best_sys)
            .map_or(anchor.covered_ms, |i| self.entries[i].covered_ms);

        Some(RecentSnapshot {
            start_ms: anchor_start,
            end_ms: anchor_end,
            covered_ms,
            memory_total,
            cpu,
            memory_used,
            disk_read,
            disk_write,
            network_rx,
            network_tx,
            gpu,
            processes,
        })
    }

    /// Aggregates ALL raw system metrics and process attribution inside
    /// `[start_ms, end_ms)` in a single pass.
    pub fn interval_summary(&self, start_ms: i64, end_ms: i64) -> RecentIntervalSummary {
        let mut out = RecentIntervalSummary::default();
        if start_ms >= end_ms {
            return out;
        }
        let mut procs: BTreeMap<String, ProcessRecentAgg> = BTreeMap::new();
        let mut groups: BTreeMap<String, ProcessGroupRecentAgg> = BTreeMap::new();
        let expected_span = (end_ms - start_ms) as u64;

        for e in &self.entries {
            let sample_end = e.wall_ms;
            let sample_start = sample_end.saturating_sub(e.covered_ms as i64);
            let eff_start = sample_start.max(start_ms);
            let eff_end = sample_end.min(end_ms);
            if eff_start >= eff_end {
                continue;
            }
            let dur_ms = (eff_end - eff_start) as u64;
            let clipped = dur_ms < e.covered_ms;
            let at_ms = sample_end;
            out.spans.add(eff_start, eff_end);

            match &e.payload {
                RawPayload::System(s) => {
                    if let Some(cpu) = s.cpu_percent {
                        out.cpu.push(cpu, at_ms);
                    }
                    out.memory_used.push(s.memory_used as f64, at_ms);
                    out.memory_total = out.memory_total.max(s.memory_total);
                }
                RawPayload::Disks {
                    total_read_bps,
                    total_write_bps,
                    ..
                } => {
                    if let Some(r) = total_read_bps {
                        out.disk_read.push(*r as f64, at_ms);
                    }
                    if let Some(w) = total_write_bps {
                        out.disk_write.push(*w as f64, at_ms);
                    }
                    if let Some(tot) = combine_pair(*total_read_bps, *total_write_bps) {
                        out.disk_total.push(tot as f64, at_ms);
                    }
                }
                RawPayload::Networks {
                    total_rx_bps,
                    total_tx_bps,
                    ..
                } => {
                    if let Some(r) = total_rx_bps {
                        out.network_rx.push(*r as f64, at_ms);
                    }
                    if let Some(t) = total_tx_bps {
                        out.network_tx.push(*t as f64, at_ms);
                    }
                    if let Some(tot) = combine_pair(*total_rx_bps, *total_tx_bps) {
                        out.network_total.push(tot as f64, at_ms);
                    }
                }
                RawPayload::Gpus { peak_usage, .. } => {
                    if let Some(g) = peak_usage {
                        out.gpu.push(*g, at_ms);
                    }
                }
                RawPayload::Processes(rows) => {
                    #[derive(Default)]
                    struct TickGroup {
                        count: usize,
                        cpu_sum: f64,
                        cpu_any: bool,
                        mem_sum: f64,
                        disk_bps_sum: f64,
                        disk_bps_any: bool,
                        disk_bytes_est: u64,
                        net_bps_sum: f64,
                        net_bps_any: bool,
                        net_bytes_est: u64,
                        net_partial: bool,
                        gpu_sum: f64,
                        gpu_any: bool,
                    }

                    let secs = dur_ms as f64 / 1000.0;
                    let mut tick_groups: BTreeMap<String, TickGroup> = BTreeMap::new();
                    for r in rows {
                        let agg = procs.entry(r.instance_key.clone()).or_insert_with(|| {
                            ProcessRecentAgg {
                                session_id: self.session_id.clone(),
                                instance_key: r.instance_key.clone(),
                                pid: r.pid,
                                start_time: r.start_time,
                                name: r.name.clone(),
                                identity_verified: r.identity_verified,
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
                        });
                        agg.name.clone_from(&r.name);
                        agg.exited |= r.exited;
                        agg.network_partial |= r.network_partial;
                        agg.partial |= clipped;
                        agg.recorded_ms = agg.recorded_ms.saturating_add(dur_ms).min(expected_span);

                        let gname = clean_name(&r.name).into_owned();
                        let tg = tick_groups.entry(gname).or_default();
                        tg.count += 1;
                        tg.net_partial |= r.network_partial;

                        if let Some(cpu) = r.cpu_percent {
                            agg.cpu.push(cpu, at_ms);
                            tg.cpu_sum += cpu;
                            tg.cpu_any = true;
                        }
                        agg.memory.push(r.memory_bytes as f64, at_ms);
                        tg.mem_sum += r.memory_bytes as f64;
                        if let Some(bps) = r.disk_bps {
                            agg.disk_bps.push(bps as f64, at_ms);
                            let est_bytes = (bps as f64 * secs).round() as u64;
                            agg.disk_bytes_est = agg.disk_bytes_est.saturating_add(est_bytes);
                            tg.disk_bps_sum += bps as f64;
                            tg.disk_bps_any = true;
                            tg.disk_bytes_est = tg.disk_bytes_est.saturating_add(est_bytes);
                        }
                        if let Some(bps) = r.network_bps {
                            agg.network_bps.push(bps as f64, at_ms);
                            let est_bytes = (bps as f64 * secs).round() as u64;
                            agg.network_bytes_est = agg.network_bytes_est.saturating_add(est_bytes);
                            tg.net_bps_sum += bps as f64;
                            tg.net_bps_any = true;
                            tg.net_bytes_est = tg.net_bytes_est.saturating_add(est_bytes);
                        }
                        if let Some(gpu) = r.gpu_percent {
                            agg.gpu.push(gpu, at_ms);
                            tg.gpu_sum += gpu;
                            tg.gpu_any = true;
                        }
                    }

                    let w = dur_ms as f64;
                    for (name, tg) in tick_groups {
                        let g =
                            groups
                                .entry(name.clone())
                                .or_insert_with(|| ProcessGroupRecentAgg {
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
                                });
                        g.max_concurrent = g.max_concurrent.max(tg.count);
                        if tg.cpu_any {
                            g.cpu_w_sum += tg.cpu_sum * w;
                            g.cpu_w_ms = g.cpu_w_ms.saturating_add(dur_ms);
                            g.cpu_peak = Some(g.cpu_peak.map_or(tg.cpu_sum, |p| p.max(tg.cpu_sum)));
                        }
                        g.memory_peak =
                            Some(g.memory_peak.map_or(tg.mem_sum, |p| p.max(tg.mem_sum)));
                        if tg.disk_bps_any {
                            g.disk_w_sum += tg.disk_bps_sum * w;
                            g.disk_w_ms = g.disk_w_ms.saturating_add(dur_ms);
                        }
                        g.disk_bytes_est = g.disk_bytes_est.saturating_add(tg.disk_bytes_est);
                        if tg.net_bps_any {
                            g.net_w_sum += tg.net_bps_sum * w;
                            g.net_w_ms = g.net_w_ms.saturating_add(dur_ms);
                        }
                        g.net_bytes_est = g.net_bytes_est.saturating_add(tg.net_bytes_est);
                        g.net_partial |= tg.net_partial;
                        if tg.gpu_any {
                            g.gpu_w_sum += tg.gpu_sum * w;
                            g.gpu_w_ms = g.gpu_w_ms.saturating_add(dur_ms);
                        }
                        g.recorded_ms = g.recorded_ms.saturating_add(dur_ms).min(expected_span);
                        g.partial |= clipped;
                    }
                }
            }
        }
        out.processes = procs.into_values().collect();
        out.groups = groups.into_values().collect();
        out
    }
}

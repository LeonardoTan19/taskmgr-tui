//! Half-open window aggregation (`[window_start, window_end)`) with watermarked
//! out-of-order tolerance across sampler threads, exact boundary-split rate
//! integration, and lossless merging of frames (5s -> 1m).
use std::collections::BTreeMap;

use super::{
    model::{
        AcceptedEvent, Coverage, DeviceFrame, DeviceKind, Granularity, ProcessFrame,
        RawDeviceSample, RawEvent, RawPayload, SpanSet, Stat, SystemFrame, combine_pair,
    },
    ranking::select_top_processes,
};

/// Floors `wall_ms` to the start of its half-open bucket of size `width_ms`.
pub fn floor_window(wall_ms: i64, width_ms: i64) -> i64 {
    let w = width_ms.max(1);
    wall_ms.div_euclid(w) * w
}

/// Accumulates raw sample slices into a single half-open window
/// `[window_start_ms, window_end_ms)`.
#[derive(Debug)]
pub struct WindowBuilder {
    pub session_id: String,
    pub segment_id: u64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub granularity: Granularity,
    process_limit: usize,
    cpu: Stat,
    memory_used: Stat,
    memory_total: u64,
    swap_used: Stat,
    swap_total: u64,
    disk_read: Stat,
    disk_write: Stat,
    disk_total: Stat,
    network_rx: Stat,
    network_tx: Stat,
    network_total: Stat,
    gpu: Stat,
    gpu_mem_used: Stat,
    gpu_mem_total: u64,
    devices: BTreeMap<(u8, String), DeviceFrame>,
    processes: BTreeMap<String, ProcessFrame>,
    coverage_spans: SpanSet,
    dropped: u64,
}

impl WindowBuilder {
    pub fn new(
        session_id: String,
        segment_id: u64,
        window_start_ms: i64,
        width_ms: i64,
        granularity: Granularity,
        process_limit: usize,
    ) -> Self {
        let w = width_ms.max(1000);
        Self {
            session_id,
            segment_id,
            window_start_ms,
            window_end_ms: window_start_ms.saturating_add(w),
            granularity,
            process_limit,
            cpu: Stat::default(),
            memory_used: Stat::default(),
            memory_total: 0,
            swap_used: Stat::default(),
            swap_total: 0,
            disk_read: Stat::default(),
            disk_write: Stat::default(),
            disk_total: Stat::default(),
            network_rx: Stat::default(),
            network_tx: Stat::default(),
            network_total: Stat::default(),
            gpu: Stat::default(),
            gpu_mem_used: Stat::default(),
            gpu_mem_total: 0,
            devices: BTreeMap::new(),
            processes: BTreeMap::new(),
            coverage_spans: SpanSet::default(),
            dropped: 0,
        }
    }

    pub fn add_dropped(&mut self, count: u64) {
        self.dropped = self.dropped.saturating_add(count);
    }

    pub fn is_empty(&self) -> bool {
        self.coverage_spans.is_empty()
    }

    /// Ingests one clipped slice `[slice_start, slice_end)` belonging to this
    /// window. `owns_point` is true for the single window owning the sample's
    /// point statistics (`Stat`), while rate integrals and duration split cleanly
    /// across every window overlapped by `[sample_start, sample_end)`.
    pub fn ingest_slice(
        &mut self,
        event: &RawEvent,
        slice_start: i64,
        slice_end: i64,
        owns_point: bool,
        split_at_boundary: bool,
    ) {
        let eff_start = slice_start.max(self.window_start_ms);
        let eff_end = slice_end.min(self.window_end_ms);
        if eff_start >= eff_end {
            return;
        }
        let eff_dur = (eff_end - eff_start) as u64;
        let expected_ms = (self.window_end_ms - self.window_start_ms).max(0) as u64;
        let at_ms = event.wall_ms;
        self.coverage_spans.add(eff_start, eff_end);

        match &event.payload {
            RawPayload::System(s) if owns_point => {
                if let Some(cpu) = s.cpu_percent {
                    self.cpu.push(cpu, at_ms);
                }
                self.memory_used.push(s.memory_used as f64, at_ms);
                self.memory_total = self.memory_total.max(s.memory_total);
                self.swap_used.push(s.swap_used as f64, at_ms);
                self.swap_total = self.swap_total.max(s.swap_total);
            }
            RawPayload::Disks {
                total_read_bps,
                total_write_bps,
                devices,
            } if owns_point => {
                if let Some(r) = total_read_bps {
                    self.disk_read.push(*r as f64, at_ms);
                }
                if let Some(w) = total_write_bps {
                    self.disk_write.push(*w as f64, at_ms);
                }
                if let Some(tot) = combine_pair(*total_read_bps, *total_write_bps) {
                    self.disk_total.push(tot as f64, at_ms);
                }
                self.ingest_devices(devices, at_ms);
            }
            RawPayload::Networks {
                total_rx_bps,
                total_tx_bps,
                devices,
            } if owns_point => {
                if let Some(r) = total_rx_bps {
                    self.network_rx.push(*r as f64, at_ms);
                }
                if let Some(t) = total_tx_bps {
                    self.network_tx.push(*t as f64, at_ms);
                }
                if let Some(tot) = combine_pair(*total_rx_bps, *total_tx_bps) {
                    self.network_total.push(tot as f64, at_ms);
                }
                self.ingest_devices(devices, at_ms);
            }
            RawPayload::Gpus {
                peak_usage,
                mem_used_total,
                mem_total,
                devices,
            } if owns_point => {
                if let Some(u) = peak_usage {
                    self.gpu.push(*u, at_ms);
                }
                if let Some(m) = mem_used_total {
                    self.gpu_mem_used.push(*m as f64, at_ms);
                }
                if let Some(t) = mem_total {
                    self.gpu_mem_total = self.gpu_mem_total.max(*t);
                }
                self.ingest_devices(devices, at_ms);
            }
            RawPayload::Processes(rows) => {
                let secs = eff_dur as f64 / 1000.0;
                for r in rows {
                    let entry = self
                        .processes
                        .entry(r.instance_key.clone())
                        .or_insert_with(|| ProcessFrame {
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
                        });
                    entry.name.clone_from(&r.name);
                    entry.exited |= r.exited;
                    entry.network_partial |= r.network_partial;
                    entry.partial |= split_at_boundary;
                    entry.recorded_ms = entry.recorded_ms.saturating_add(eff_dur).min(expected_ms);
                    if owns_point {
                        if let Some(cpu) = r.cpu_percent {
                            entry.cpu.push(cpu, at_ms);
                        }
                        entry.memory.push(r.memory_bytes as f64, at_ms);
                        if let Some(bps) = r.disk_bps {
                            entry.disk_bps.push(bps as f64, at_ms);
                        }
                        if let Some(bps) = r.network_bps {
                            entry.network_bps.push(bps as f64, at_ms);
                        }
                        if let Some(gpu) = r.gpu_percent {
                            entry.gpu.push(gpu, at_ms);
                        }
                    }
                    if let Some(bps) = r.disk_bps {
                        entry.disk_bytes_est = entry
                            .disk_bytes_est
                            .saturating_add((bps as f64 * secs).round() as u64);
                    }
                    if let Some(bps) = r.network_bps {
                        entry.network_bytes_est = entry
                            .network_bytes_est
                            .saturating_add((bps as f64 * secs).round() as u64);
                    }
                }
            }
            _ => {}
        }
    }

    fn ingest_devices(&mut self, devices: &[RawDeviceSample], at_ms: i64) {
        for d in devices {
            let key = (d.kind as u8, d.device_id.clone());
            let entry = self.devices.entry(key).or_insert_with(|| DeviceFrame {
                kind: d.kind,
                device_id: d.device_id.clone(),
                name: d.name.clone(),
                primary: Stat::default(),
                secondary: Stat::default(),
                tertiary: Stat::default(),
            });
            entry.name.clone_from(&d.name);
            if let Some(v) = d.primary {
                entry.primary.push(v, at_ms);
            }
            if let Some(v) = d.secondary {
                entry.secondary.push(v, at_ms);
            }
            if let Some(v) = d.tertiary {
                entry.tertiary.push(v, at_ms);
            }
        }
    }

    pub fn finalize(self, force_partial: bool) -> SystemFrame {
        let expected_ms = self
            .window_end_ms
            .saturating_sub(self.window_start_ms)
            .max(0) as u64;
        let recorded_ms = self.coverage_spans.total_ms().min(expected_ms);
        let partial = force_partial || self.dropped > 0 || recorded_ms < expected_ms;
        let candidates: Vec<_> = self
            .processes
            .into_values()
            .map(|mut p| {
                if p.recorded_ms < expected_ms {
                    p.partial = true;
                }
                p
            })
            .collect();
        let processes = select_top_processes(candidates, self.process_limit);
        SystemFrame {
            session_id: self.session_id,
            segment_id: self.segment_id,
            granularity: self.granularity,
            window_start_ms: self.window_start_ms,
            window_end_ms: self.window_end_ms,
            coverage: Coverage {
                recorded_ms,
                expected_ms,
                partial,
                dropped: self.dropped,
            },
            cpu: self.cpu,
            memory_used: self.memory_used,
            memory_total: self.memory_total,
            swap_used: self.swap_used,
            swap_total: self.swap_total,
            disk_read: self.disk_read,
            disk_write: self.disk_write,
            disk_total: self.disk_total,
            network_rx: self.network_rx,
            network_tx: self.network_tx,
            network_total: self.network_total,
            gpu: self.gpu,
            gpu_mem_used: self.gpu_mem_used,
            gpu_mem_total: self.gpu_mem_total,
            devices: self.devices.into_values().collect(),
            processes,
        }
    }
}

/// Manages open short-term windows with an out-of-order watermark so sibling
/// sampler threads finishing within a few hundred milliseconds merge into the
/// same window instead of overwriting closed frames.
#[derive(Debug)]
pub struct WindowAssembler {
    session_id: String,
    window_ms: i64,
    watermark_ms: i64,
    process_limit: usize,
    active_segment: Option<u64>,
    max_wall_ms: Option<i64>,
    closed_before_ms: Option<i64>,
    open: BTreeMap<i64, WindowBuilder>,
    pending_dropped: u64,
}

impl WindowAssembler {
    pub fn new(session_id: String, window_ms: i64, process_limit: usize) -> Self {
        let w = window_ms.max(1000);
        Self {
            session_id,
            window_ms: w,
            watermark_ms: w.min(2_000),
            process_limit,
            active_segment: None,
            max_wall_ms: None,
            closed_before_ms: None,
            open: BTreeMap::new(),
            pending_dropped: 0,
        }
    }

    pub fn reconfigure(&mut self, window_ms: i64, process_limit: usize) -> Vec<SystemFrame> {
        let w = window_ms.max(1000);
        let flushed = if self.window_ms != w {
            self.flush_partial()
        } else {
            Vec::new()
        };
        self.window_ms = w;
        self.watermark_ms = w.min(2_000);
        self.process_limit = process_limit;
        flushed
    }

    pub fn add_dropped(&mut self, count: u64) {
        if count == 0 {
            return;
        }
        if let Some((_, builder)) = self.open.iter_mut().next_back() {
            builder.add_dropped(count);
        } else {
            self.pending_dropped = self.pending_dropped.saturating_add(count);
        }
    }

    /// Ingests an accepted event covering `[wall_ms - covered_ms, wall_ms)`,
    /// splitting cleanly across window boundaries and returning any windows
    /// whose end time has passed the watermark (or all prior windows on a
    /// segment break).
    pub fn ingest(&mut self, accepted: &AcceptedEvent) -> Vec<SystemFrame> {
        let mut emitted = Vec::new();
        let seg_changed = self
            .active_segment
            .is_some_and(|prev| prev != accepted.segment_id);
        if accepted.segmented || seg_changed {
            emitted.extend(self.flush_partial());
            self.max_wall_ms = None;
            self.closed_before_ms = None;
        }
        self.active_segment = Some(accepted.segment_id);

        let event = &accepted.event;
        let sample_end = event.wall_ms;
        let dur = accepted.covered_ms.max(1) as i64;
        let sample_start = sample_end.saturating_sub(dur);
        // Point stats belong to the half-open bucket containing the end of the
        // covered interval `(sample_end - 1)`.
        let point_bucket = floor_window(sample_end.saturating_sub(1), self.window_ms);

        let first_bucket = floor_window(sample_start, self.window_ms);
        let last_bucket = point_bucket.max(first_bucket);
        let split_at_boundary = first_bucket != last_bucket;

        let mut bucket = first_bucket;
        while bucket <= last_bucket {
            let bucket_end = bucket.saturating_add(self.window_ms);
            if self
                .closed_before_ms
                .is_some_and(|closed| bucket_end <= closed)
            {
                // Too late for an already-sealed frame: never overwrite sealed SQLite rows.
                self.add_dropped(1);
            } else {
                let slice_start = sample_start.max(bucket);
                let slice_end = sample_end.min(bucket_end);
                if slice_start < slice_end {
                    let builder = self.open.entry(bucket).or_insert_with(|| {
                        let mut b = WindowBuilder::new(
                            self.session_id.clone(),
                            accepted.segment_id,
                            bucket,
                            self.window_ms,
                            Granularity::Short,
                            self.process_limit,
                        );
                        if self.pending_dropped > 0 {
                            b.add_dropped(std::mem::take(&mut self.pending_dropped));
                        }
                        b
                    });
                    builder.ingest_slice(
                        event,
                        slice_start,
                        slice_end,
                        bucket == point_bucket,
                        split_at_boundary,
                    );
                }
            }
            bucket = bucket_end;
        }

        let max_wall = self.max_wall_ms.map_or(sample_end, |m| m.max(sample_end));
        self.max_wall_ms = Some(max_wall);
        let seal_before = max_wall.saturating_sub(self.watermark_ms);

        let ready_keys: Vec<i64> = self
            .open
            .iter()
            .filter_map(|(&start, b)| (b.window_end_ms <= seal_before).then_some(start))
            .collect();
        for key in ready_keys {
            if let Some(builder) = self.open.remove(&key)
                && !builder.is_empty()
            {
                let end = builder.window_end_ms;
                self.closed_before_ms = Some(self.closed_before_ms.map_or(end, |c| c.max(end)));
                emitted.push(builder.finalize(false));
            }
        }
        emitted
    }

    /// Flushes all open incomplete windows (e.g. on exit, pause, or segment break)
    /// in ascending chronological order.
    pub fn flush_partial(&mut self) -> Vec<SystemFrame> {
        let mut out = Vec::with_capacity(self.open.len());
        let drained = std::mem::take(&mut self.open);
        for (_, builder) in drained {
            if !builder.is_empty() {
                let end = builder.window_end_ms;
                self.closed_before_ms = Some(self.closed_before_ms.map_or(end, |c| c.max(end)));
                out.push(builder.finalize(true));
            }
        }
        out
    }

    pub fn discard(&mut self) {
        self.open.clear();
        self.max_wall_ms = None;
        self.closed_before_ms = None;
        self.pending_dropped = 0;
    }
}

/// Losslessly merges a set of frames (same session, segment, minute bucket)
/// into a single `Long` (60s) frame. Preserves total sums, valid counts, peaks,
/// earliest peak timestamps, process coverage duration, and partial flags.
pub fn merge_frames(
    session_id: String,
    segment_id: u64,
    bucket_start_ms: i64,
    bucket_width_ms: i64,
    granularity: Granularity,
    frames: &[SystemFrame],
    process_limit: usize,
) -> Option<SystemFrame> {
    if frames.is_empty() {
        return None;
    }
    let expected_ms = bucket_width_ms.max(1000) as u64;
    let mut cpu = Stat::default();
    let mut memory_used = Stat::default();
    let mut memory_total = 0u64;
    let mut swap_used = Stat::default();
    let mut swap_total = 0u64;
    let mut disk_read = Stat::default();
    let mut disk_write = Stat::default();
    let mut disk_total = Stat::default();
    let mut network_rx = Stat::default();
    let mut network_tx = Stat::default();
    let mut network_total = Stat::default();
    let mut gpu = Stat::default();
    let mut gpu_mem_used = Stat::default();
    let mut gpu_mem_total = 0u64;
    let mut recorded_ms = 0u64;
    let mut dropped = 0u64;
    let mut partial = false;
    let mut devices: BTreeMap<(u8, String), DeviceFrame> = BTreeMap::new();
    let mut processes: BTreeMap<String, ProcessFrame> = BTreeMap::new();

    for f in frames {
        cpu.merge(&f.cpu);
        memory_used.merge(&f.memory_used);
        memory_total = memory_total.max(f.memory_total);
        swap_used.merge(&f.swap_used);
        swap_total = swap_total.max(f.swap_total);
        disk_read.merge(&f.disk_read);
        disk_write.merge(&f.disk_write);
        disk_total.merge(&f.disk_total);
        network_rx.merge(&f.network_rx);
        network_tx.merge(&f.network_tx);
        network_total.merge(&f.network_total);
        gpu.merge(&f.gpu);
        gpu_mem_used.merge(&f.gpu_mem_used);
        gpu_mem_total = gpu_mem_total.max(f.gpu_mem_total);
        recorded_ms = recorded_ms.saturating_add(f.coverage.recorded_ms);
        dropped = dropped.saturating_add(f.coverage.dropped);
        partial |= f.coverage.partial;

        for d in &f.devices {
            let key = (d.kind as u8, d.device_id.clone());
            let entry = devices.entry(key).or_insert_with(|| DeviceFrame {
                kind: d.kind,
                device_id: d.device_id.clone(),
                name: d.name.clone(),
                primary: Stat::default(),
                secondary: Stat::default(),
                tertiary: Stat::default(),
            });
            entry.name.clone_from(&d.name);
            entry.primary.merge(&d.primary);
            entry.secondary.merge(&d.secondary);
            entry.tertiary.merge(&d.tertiary);
        }

        for p in &f.processes {
            let entry = processes
                .entry(p.instance_key.clone())
                .or_insert_with(|| ProcessFrame {
                    instance_key: p.instance_key.clone(),
                    pid: p.pid,
                    start_time: p.start_time,
                    name: p.name.clone(),
                    identity_verified: p.identity_verified,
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
                });
            entry.name.clone_from(&p.name);
            entry.cpu.merge(&p.cpu);
            entry.memory.merge(&p.memory);
            entry.disk_bps.merge(&p.disk_bps);
            entry.disk_bytes_est = entry.disk_bytes_est.saturating_add(p.disk_bytes_est);
            entry.network_bps.merge(&p.network_bps);
            entry.network_bytes_est = entry.network_bytes_est.saturating_add(p.network_bytes_est);
            entry.network_partial |= p.network_partial;
            entry.gpu.merge(&p.gpu);
            entry.recorded_ms = entry
                .recorded_ms
                .saturating_add(p.recorded_ms)
                .min(expected_ms);
            entry.partial |= p.partial;
            entry.exited |= p.exited;
        }
    }
    recorded_ms = recorded_ms.min(expected_ms);
    if recorded_ms < expected_ms || dropped > 0 {
        partial = true;
    }
    let candidates: Vec<_> = processes
        .into_values()
        .map(|mut p| {
            if p.recorded_ms < expected_ms {
                p.partial = true;
            }
            p
        })
        .collect();
    let ranked = select_top_processes(candidates, process_limit);
    Some(SystemFrame {
        session_id,
        segment_id,
        granularity,
        window_start_ms: bucket_start_ms,
        window_end_ms: bucket_start_ms.saturating_add(bucket_width_ms.max(1000)),
        coverage: Coverage {
            recorded_ms,
            expected_ms,
            partial,
            dropped,
        },
        cpu,
        memory_used,
        memory_total,
        swap_used,
        swap_total,
        disk_read,
        disk_write,
        disk_total,
        network_rx,
        network_tx,
        network_total,
        gpu,
        gpu_mem_used,
        gpu_mem_total,
        devices: devices.into_values().collect(),
        processes: ranked,
    })
}

/// Helper used by tests and diagnostics to check device kind ordering.
#[allow(dead_code)]
pub fn device_kinds(frame: &SystemFrame) -> Vec<DeviceKind> {
    frame.devices.iter().map(|d| d.kind).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::model::{RawProcessSample, RawSource, RawSystemSample};

    fn accept(
        wall_ms: i64,
        covered_ms: u64,
        payload: RawPayload,
        source: RawSource,
    ) -> AcceptedEvent {
        AcceptedEvent {
            segment_id: 0,
            segmented: false,
            covered_ms,
            gap: None,
            event: RawEvent {
                source,
                wall_ms,
                mono_ms: wall_ms.max(0) as u64,
                interval_ms: covered_ms,
                payload,
            },
        }
    }

    #[test]
    fn splits_rates_across_window_boundary_and_tolerates_out_of_order_sources() {
        let mut asm = WindowAssembler::new("s".into(), 5000, 20);
        // System sample arrives at t=5500 covering [3500, 5500):
        // splits 1500ms into [0, 5000) and 500ms into [5000, 10000).
        let sys = accept(
            5500,
            2000,
            RawPayload::System(RawSystemSample {
                cpu_percent: Some(40.0),
                memory_used: 100,
                memory_total: 1000,
                swap_used: 0,
                swap_total: 0,
            }),
            RawSource::System,
        );
        assert!(asm.ingest(&sys).is_empty());

        // Sibling Processes sample arrives out-of-order at t=4990 covering [2990, 4990)
        // — must still merge into [0, 5000) without overwriting!
        let proc = accept(
            4990,
            2000,
            RawPayload::Processes(vec![RawProcessSample {
                instance_key: "inst:1".into(),
                pid: 42,
                start_time: 10,
                name: "io-worker".into(),
                identity_verified: true,
                cpu_percent: Some(0.0),
                memory_bytes: 100,
                disk_bps: Some(1000),
                network_bps: None,
                network_partial: false,
                gpu_percent: None,
                exited: false,
            }]),
            RawSource::Processes,
        );
        assert!(asm.ingest(&proc).is_empty());

        // Process sample crossing boundary at t=5400 covering [4400, 5400):
        // 600ms in [0, 5000) + 400ms in [5000, 10000) = 1000 B total conserved.
        let cross = accept(
            5400,
            1000,
            RawPayload::Processes(vec![RawProcessSample {
                instance_key: "inst:1".into(),
                pid: 42,
                start_time: 10,
                name: "io-worker".into(),
                identity_verified: true,
                cpu_percent: Some(10.0),
                memory_bytes: 200,
                disk_bps: Some(1000),
                network_bps: None,
                network_partial: false,
                gpu_percent: None,
                exited: false,
            }]),
            RawSource::Processes,
        );
        assert!(asm.ingest(&cross).is_empty());

        let flushed = asm.flush_partial();
        assert_eq!(flushed.len(), 2);
        let f0 = &flushed[0];
        let f1 = &flushed[1];
        assert_eq!(f0.window_start_ms, 0);
        assert_eq!(f1.window_start_ms, 5000);
        // Both windows have the boundary-split disk bytes: 2000 + 600 = 2600 in f0, 400 in f1.
        assert_eq!(f0.processes[0].disk_bytes_est, 2600);
        assert_eq!(f1.processes[0].disk_bytes_est, 400);
        assert_eq!(f0.processes[0].recorded_ms, 2600);
        assert_eq!(f1.processes[0].recorded_ms, 400);
        // Point stats are not double-counted across the split.
        assert_eq!(f0.processes[0].cpu.count, 1);
        assert_eq!(f1.processes[0].cpu.count, 1);
    }

    #[test]
    fn merge_frames_preserves_weighted_average_and_earliest_peak() {
        let f1 = SystemFrame {
            session_id: "s".into(),
            segment_id: 0,
            granularity: Granularity::Short,
            window_start_ms: 0,
            window_end_ms: 5000,
            coverage: Coverage {
                recorded_ms: 5000,
                expected_ms: 5000,
                partial: false,
                dropped: 0,
            },
            cpu: Stat {
                sum: 100.0,
                count: 1,
                max: 100.0,
                max_at_ms: 1000,
            },
            memory_used: Stat::single(1000.0, 1000).unwrap(),
            memory_total: 4000,
            swap_used: Stat::default(),
            swap_total: 0,
            disk_read: Stat::default(),
            disk_write: Stat::default(),
            disk_total: Stat::default(),
            network_rx: Stat::default(),
            network_tx: Stat::default(),
            network_total: Stat::default(),
            gpu: Stat::default(),
            gpu_mem_used: Stat::default(),
            gpu_mem_total: 0,
            devices: vec![],
            processes: vec![],
        };
        let f2 = SystemFrame {
            window_start_ms: 5000,
            window_end_ms: 10_000,
            cpu: Stat {
                sum: 30.0,
                count: 3,
                max: 100.0,
                max_at_ms: 6000,
            },
            ..f1.clone()
        };
        let merged =
            merge_frames("s".into(), 0, 0, 60_000, Granularity::Long, &[f1, f2], 20).unwrap();
        assert!((merged.cpu.avg().unwrap() - 32.5).abs() < 1e-6);
        assert_eq!(merged.cpu.peak(), Some((100.0, 1000)));
        assert!(merged.coverage.partial);
        assert_eq!(merged.coverage.recorded_ms, 10_000);
    }
}

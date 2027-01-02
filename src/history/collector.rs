//! Projects live core readings into privacy-safe raw history events,
//! deduplicates identical source timestamps, computes true monotonic coverage
//! durations, and segments on sleep, clock rollback, or source restarts.
use std::collections::HashMap;

use crate::{
    common::clean_name,
    core::{DiskInfo, GpuInfo, NetworkInfo, ProcessRow, SystemInfo},
};

use super::model::{
    AcceptedEvent, DeviceKind, GapMarker, GapReason, HistoryConfig, RawDeviceSample, RawEvent,
    RawPayload, RawProcessSample, RawSource, RawSystemSample,
};

/// Projects `SystemInfo` into a compact sample.
pub fn project_system(info: &SystemInfo) -> RawPayload {
    RawPayload::System(RawSystemSample {
        cpu_percent: info
            .cpu_percent
            .map(f64::from)
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 100.0)),
        memory_used: info.memory_used,
        memory_total: info.memory_total,
        swap_used: info.swap_used,
        swap_total: info.swap_total,
    })
}

/// Projects disk readings; system totals prefer whole-device sums when present.
pub fn project_disks(rows: &[DiskInfo]) -> RawPayload {
    let (total_read_bps, total_write_bps) = match DiskInfo::device_total(rows) {
        Some((_, [r, w])) => (r, w),
        None => (
            rows.iter().filter_map(|d| d.read_bps).max(),
            rows.iter().filter_map(|d| d.write_bps).max(),
        ),
    };
    let devices = rows
        .iter()
        .map(|d| RawDeviceSample {
            kind: DeviceKind::Disk,
            device_id: d.id.clone(),
            name: clean_name(&d.name).into_owned(),
            primary: d.read_bps.map(|v| v as f64),
            secondary: d.write_bps.map(|v| v as f64),
            tertiary: d.active_percent.map(f64::from).filter(|v| v.is_finite()),
        })
        .collect();
    RawPayload::Disks {
        total_read_bps,
        total_write_bps,
        devices,
    }
}

/// Projects network interface readings and sums online rates.
pub fn project_networks(rows: &[NetworkInfo]) -> RawPayload {
    let sum = |pick: fn(&NetworkInfo) -> Option<u64>| -> Option<u64> {
        let mut any = false;
        let mut total = 0u64;
        for row in rows {
            if let Some(v) = pick(row) {
                any = true;
                total = total.saturating_add(v);
            }
        }
        any.then_some(total)
    };
    let devices = rows
        .iter()
        .map(|n| RawDeviceSample {
            kind: DeviceKind::Network,
            device_id: n.id.clone(),
            name: clean_name(&n.name).into_owned(),
            primary: n.rx_bps.map(|v| v as f64),
            secondary: n.tx_bps.map(|v| v as f64),
            tertiary: n.utilization.map(f64::from).filter(|v| v.is_finite()),
        })
        .collect();
    RawPayload::Networks {
        total_rx_bps: sum(|n| n.rx_bps),
        total_tx_bps: sum(|n| n.tx_bps),
        devices,
    }
}

/// Projects GPU readings without assuming GPU availability.
pub fn project_gpus(rows: &[GpuInfo]) -> RawPayload {
    let peak_usage = rows
        .iter()
        .filter_map(|g| g.usage.map(f64::from).filter(|v| v.is_finite()))
        .reduce(f64::max);
    let mem_used_total = rows
        .iter()
        .filter_map(|g| g.memory_used)
        .reduce(u64::saturating_add);
    let mem_total = rows
        .iter()
        .filter_map(|g| g.memory_total)
        .reduce(u64::saturating_add);
    let devices = rows
        .iter()
        .map(|g| RawDeviceSample {
            kind: DeviceKind::Gpu,
            device_id: g.id.clone(),
            name: clean_name(&g.name).into_owned(),
            primary: g.usage.map(f64::from).filter(|v| v.is_finite()),
            secondary: g.memory_used.map(|v| v as f64),
            tertiary: g.memory_total.map(|v| v as f64),
        })
        .collect();
    RawPayload::Gpus {
        peak_usage,
        mem_used_total,
        mem_total,
        devices,
    }
}

/// Projects processes to privacy-safe metrics (display name only; never exe,
/// command line, cwd, user, or connection addresses).
pub fn project_processes(rows: &[ProcessRow], config: HistoryConfig) -> RawPayload {
    let samples = rows
        .iter()
        .map(|row| {
            let (instance_key, identity_verified) = match row.instance {
                Some(inst) => (format!("inst:{inst:016x}"), true),
                // Never merge unverified instances by PID alone.
                None => (format!("unv:{}:{}", row.key.pid, row.key.start_time), false),
            };
            let metrics = row.metrics.as_deref();
            RawProcessSample {
                instance_key,
                pid: row.key.pid,
                start_time: row.key.start_time,
                name: clean_name(&row.name).into_owned(),
                identity_verified,
                cpu_percent: row
                    .cpu_percent
                    .map(f64::from)
                    .filter(|v| v.is_finite())
                    .map(|v| v.max(0.0)),
                memory_bytes: row.memory_bytes,
                disk_bps: if config.record_disk {
                    metrics.and_then(|m| m.disk_bps)
                } else {
                    None
                },
                network_bps: if config.record_network {
                    metrics.and_then(|m| m.network_bps)
                } else {
                    None
                },
                network_partial: config.record_network
                    && metrics.is_some_and(|m| m.network_partial),
                gpu_percent: None,
                exited: row.exited,
            }
        })
        .collect();
    RawPayload::Processes(samples)
}

#[derive(Clone, Copy, Debug)]
struct SourceClock {
    wall_ms: i64,
    mono_ms: u64,
}

/// Maximum tolerated wall-vs-monotonic drift before starting a new segment.
const CLOCK_DRIFT_MS: i64 = 5_000;
/// Gap threshold relative to the sampling interval treated as sleep/interruption.
const MIN_GAP_MS: u64 = 15_000;

/// Filters duplicate timestamps per source, computes monotonic elapsed durations,
/// and advances `segment_id` on sleep, wall-clock rollback, or clock discontinuity.
#[derive(Debug, Default)]
pub struct Collector {
    segment_id: u64,
    last_by_source: HashMap<RawSource, SourceClock>,
    last_global: Option<SourceClock>,
    /// Tracks unverified process instances seen continuously in the current
    /// segment to break uncertain associations across gaps or restarts.
    unverified_seq: u64,
    unverified_seen: HashMap<(u32, u64), String>,
}

impl Collector {
    pub fn new(_session_id: String) -> Self {
        Self::default()
    }

    /// Explicitly advances the segment (e.g. after pause/disable or clear).
    pub fn new_segment(&mut self) {
        self.segment_id = self.segment_id.saturating_add(1);
        self.last_by_source.clear();
        self.last_global = None;
        self.unverified_seen.clear();
    }

    pub fn reset(&mut self) {
        self.new_segment();
    }

    /// Validates, deduplicates, and computes monotonic coverage for `event`.
    /// Returns `None` if this is a duplicate sample from the same source.
    pub fn accept(&mut self, mut event: RawEvent) -> Option<AcceptedEvent> {
        let base_interval = event.interval_ms.clamp(250, 60_000);
        let gap_limit = base_interval.saturating_mul(4).max(MIN_GAP_MS);
        let mut global_segment_break = false;
        let mut gap_marker: Option<GapMarker> = None;
        let mut source_gap = false;
        let mut covered_ms = base_interval;

        if let Some(prev) = self.last_by_source.get(&event.source).copied() {
            // Drop identical or stale repeated readings from the same source.
            if event.wall_ms == prev.wall_ms && event.mono_ms <= prev.mono_ms {
                return None;
            }
            if event.wall_ms < prev.wall_ms || event.mono_ms < prev.mono_ms {
                global_segment_break = true;
                let lo = event.wall_ms.min(prev.wall_ms);
                let hi = event.wall_ms.max(prev.wall_ms);
                if hi > lo {
                    gap_marker = Some(GapMarker {
                        start_ms: lo,
                        end_ms: hi,
                        reason: GapReason::ClockJump,
                    });
                }
            } else {
                let d_mono = event.mono_ms - prev.mono_ms;
                let d_wall = event.wall_ms.saturating_sub(prev.wall_ms);
                if (d_wall - d_mono as i64).abs() > CLOCK_DRIFT_MS {
                    global_segment_break = true;
                    let reason =
                        if d_wall > d_mono as i64 + CLOCK_DRIFT_MS && d_wall >= MIN_GAP_MS as i64 {
                            GapReason::Sleep
                        } else {
                            GapReason::ClockJump
                        };
                    let gap_end = event.wall_ms.saturating_sub(base_interval as i64);
                    if gap_end > prev.wall_ms {
                        gap_marker = Some(GapMarker {
                            start_ms: prev.wall_ms,
                            end_ms: gap_end,
                            reason,
                        });
                    }
                } else if d_mono > gap_limit {
                    if matches!(event.source, RawSource::System | RawSource::Processes) {
                        global_segment_break = true;
                        let gap_end = event.wall_ms.saturating_sub(base_interval as i64);
                        if gap_end > prev.wall_ms {
                            gap_marker = Some(GapMarker {
                                start_ms: prev.wall_ms,
                                end_ms: gap_end,
                                reason: GapReason::Sleep,
                            });
                        }
                    } else {
                        source_gap = true;
                    }
                } else {
                    // Use true monotonic delta so manual refreshes never double-count time.
                    covered_ms = d_mono.max(1);
                }
            }
        } else if let Some(global) = self.last_global {
            // Check global rollback across distinct sources.
            if event.wall_ms < global.wall_ms.saturating_sub(CLOCK_DRIFT_MS)
                || event.mono_ms < global.mono_ms.saturating_sub(CLOCK_DRIFT_MS as u64)
            {
                global_segment_break = true;
                let lo = event.wall_ms.min(global.wall_ms);
                let hi = event.wall_ms.max(global.wall_ms);
                if hi > lo {
                    gap_marker = Some(GapMarker {
                        start_ms: lo,
                        end_ms: hi,
                        reason: GapReason::ClockJump,
                    });
                }
            }
        }

        if global_segment_break {
            self.segment_id = self.segment_id.saturating_add(1);
            self.last_by_source.clear();
            self.unverified_seen.clear();
            covered_ms = base_interval;
        } else if source_gap {
            covered_ms = base_interval;
        }

        // Break uncertain identity associations when a process lacks a verified
        // instance identifier: if it disappears or exits, assign a fresh key.
        if let RawPayload::Processes(rows) = &mut event.payload {
            let mut next_unverified = HashMap::new();
            for row in rows.iter_mut() {
                if !row.identity_verified {
                    let pair = (row.pid, row.start_time);
                    let key = if !row.exited
                        && let Some(existing) = self.unverified_seen.get(&pair)
                    {
                        existing.clone()
                    } else {
                        self.unverified_seq = self.unverified_seq.saturating_add(1);
                        format!("unv:{}:{}:{}", row.pid, row.start_time, self.unverified_seq)
                    };
                    if !row.exited {
                        next_unverified.insert(pair, key.clone());
                    }
                    row.instance_key = key;
                }
            }
            self.unverified_seen = next_unverified;
        }

        let clock = SourceClock {
            wall_ms: event.wall_ms,
            mono_ms: event.mono_ms,
        };
        self.last_by_source.insert(event.source, clock);
        self.last_global = Some(clock);

        Some(AcceptedEvent {
            segment_id: self.segment_id,
            segmented: global_segment_break,
            covered_ms,
            gap: gap_marker,
            event,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sys_event(wall_ms: i64, mono_ms: u64) -> RawEvent {
        RawEvent {
            source: RawSource::System,
            wall_ms,
            mono_ms,
            interval_ms: 1000,
            payload: RawPayload::System(RawSystemSample {
                cpu_percent: Some(10.0),
                memory_used: 100,
                memory_total: 1000,
                swap_used: 0,
                swap_total: 0,
            }),
        }
    }

    #[test]
    fn deduplicates_uses_monotonic_duration_and_segments_on_rollback_and_sleep() {
        let mut c = Collector::new("s1".into());
        let a1 = c.accept(sys_event(1000, 1000)).unwrap();
        assert_eq!(a1.segment_id, 0);
        assert!(!a1.segmented);
        assert_eq!(a1.covered_ms, 1000);
        // Duplicate same timestamp is dropped.
        assert!(c.accept(sys_event(1000, 1000)).is_none());
        // Manual refresh 300ms later covers 300ms, not 1000ms.
        let a2 = c.accept(sys_event(1300, 1300)).unwrap();
        assert_eq!(a2.segment_id, 0);
        assert_eq!(a2.covered_ms, 300);
        // Sleep / large gap starts segment 1 without integrating across the gap.
        let a3 = c.accept(sys_event(60_000, 60_000)).unwrap();
        assert_eq!(a3.segment_id, 1);
        assert!(a3.segmented);
        assert_eq!(a3.covered_ms, 1000);
        // Wall-clock rollback starts segment 2.
        let a4 = c.accept(sys_event(50_000, 61_000)).unwrap();
        assert_eq!(a4.segment_id, 2);
        assert!(a4.segmented);
        assert_eq!(a4.covered_ms, 1000);
    }

    #[test]
    fn breaks_unverified_process_identity_across_gaps() {
        let mut c = Collector::new("s1".into());
        let make = |wall_ms, mono_ms, rows| RawEvent {
            source: RawSource::Processes,
            wall_ms,
            mono_ms,
            interval_ms: 1000,
            payload: RawPayload::Processes(rows),
        };
        let proc_row = |pid, start_time| RawProcessSample {
            instance_key: String::new(),
            pid,
            start_time,
            name: "demo".into(),
            identity_verified: false,
            cpu_percent: Some(5.0),
            memory_bytes: 10,
            disk_bps: None,
            network_bps: None,
            network_partial: false,
            gpu_percent: None,
            exited: false,
        };
        let a1 = c.accept(make(1000, 1000, vec![proc_row(100, 1)])).unwrap();
        let a2 = c.accept(make(2000, 2000, vec![])).unwrap();
        let a3 = c.accept(make(3000, 3000, vec![proc_row(100, 1)])).unwrap();
        let k1 = match a1.event.payload {
            RawPayload::Processes(r) => r[0].instance_key.clone(),
            _ => unreachable!(),
        };
        assert!(matches!(a2.event.payload, RawPayload::Processes(r) if r.is_empty()));
        let k3 = match a3.event.payload {
            RawPayload::Processes(r) => r[0].instance_key.clone(),
            _ => unreachable!(),
        };
        assert_ne!(k1, k3);
    }
}

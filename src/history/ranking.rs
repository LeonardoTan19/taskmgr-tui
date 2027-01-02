//! Per-window candidate ranking using round-robin selection across CPU,
//! memory, disk, network, and GPU. Always preserves peak candidates including
//! short-lived processes that exited within the window.
use std::collections::HashSet;

use super::model::ProcessFrame;

fn sort_key(p: &ProcessFrame, metric: usize) -> Option<f64> {
    match metric {
        0 => p.cpu.peak().map(|(max, _)| max),
        1 => p.memory.peak().map(|(max, _)| max),
        2 => p
            .disk_bps
            .peak()
            .map(|(max, _)| max)
            .or_else(|| (p.disk_bytes_est > 0).then_some(p.disk_bytes_est as f64)),
        3 => p
            .network_bps
            .peak()
            .map(|(max, _)| max)
            .or_else(|| (p.network_bytes_est > 0).then_some(p.network_bytes_est as f64)),
        4 => p.gpu.peak().map(|(max, _)| max),
        _ => None,
    }
}

/// Selects up to `limit` distinct process instances by taking 1st from each
/// metric ranking, then 2nd from each, deduplicating by `instance_key`.
pub fn select_top_processes(mut candidates: Vec<ProcessFrame>, limit: usize) -> Vec<ProcessFrame> {
    if limit == 0 || candidates.is_empty() {
        return Vec::new();
    }
    if candidates.len() <= limit {
        candidates.sort_by(|a, b| {
            let ca = a.cpu.peak().map(|(v, _)| v).unwrap_or(-1.0);
            let cb = b.cpu.peak().map(|(v, _)| v).unwrap_or(-1.0);
            cb.total_cmp(&ca)
                .then_with(|| {
                    let ma = a.memory.peak().map(|(v, _)| v).unwrap_or(-1.0);
                    let mb = b.memory.peak().map(|(v, _)| v).unwrap_or(-1.0);
                    mb.total_cmp(&ma)
                })
                .then_with(|| a.pid.cmp(&b.pid))
        });
        return candidates;
    }

    // Build per-metric index rankings sorted by peak descending.
    let lists: [Vec<usize>; 5] = std::array::from_fn(|metric| {
        let mut indices: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter_map(|(i, p)| sort_key(p, metric).filter(|v| *v > 0.0).map(|_| i))
            .collect();
        indices.sort_by(|&a, &b| {
            let va = sort_key(&candidates[a], metric).unwrap_or(-1.0);
            let vb = sort_key(&candidates[b], metric).unwrap_or(-1.0);
            vb.total_cmp(&va)
                .then_with(|| candidates[a].pid.cmp(&candidates[b].pid))
        });
        indices
    });

    let mut chosen = Vec::with_capacity(limit);
    let mut seen: HashSet<String> = HashSet::with_capacity(limit);
    let mut cursor = [0usize; 5];

    loop {
        let mut progressed = false;
        for m in 0..lists.len() {
            while cursor[m] < lists[m].len() {
                let idx = lists[m][cursor[m]];
                cursor[m] += 1;
                if seen.insert(candidates[idx].instance_key.clone()) {
                    chosen.push(idx);
                    progressed = true;
                    break;
                }
            }
            if chosen.len() >= limit {
                break;
            }
        }
        if chosen.len() >= limit || !progressed {
            break;
        }
    }

    if chosen.len() < limit {
        let mut fallback: Vec<usize> = (0..candidates.len()).collect();
        fallback.sort_by(|&a, &b| {
            let ma = candidates[a].memory.peak().map(|(v, _)| v).unwrap_or(-1.0);
            let mb = candidates[b].memory.peak().map(|(v, _)| v).unwrap_or(-1.0);
            mb.total_cmp(&ma)
                .then_with(|| candidates[a].pid.cmp(&candidates[b].pid))
        });
        for idx in fallback {
            if seen.insert(candidates[idx].instance_key.clone()) {
                chosen.push(idx);
                if chosen.len() >= limit {
                    break;
                }
            }
        }
    }

    chosen.into_iter().map(|i| candidates[i].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::model::Stat;

    fn proc(key: &str, pid: u32, cpu: f64, mem: f64, disk: f64, net: f64) -> ProcessFrame {
        ProcessFrame {
            instance_key: key.into(),
            pid,
            start_time: 1,
            name: key.into(),
            identity_verified: true,
            cpu: Stat::single(cpu, 1000).unwrap_or_default(),
            memory: Stat::single(mem, 1000).unwrap_or_default(),
            disk_bps: Stat::single(disk, 1000).unwrap_or_default(),
            disk_bytes_est: disk as u64,
            network_bps: Stat::single(net, 1000).unwrap_or_default(),
            network_bytes_est: net as u64,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 1000,
            partial: false,
            exited: false,
        }
    }

    #[test]
    fn round_robin_preserves_disk_and_network_peaks_and_deduplicates() {
        let mut disk_busy = proc("disk-only", 10, 0.5, 100.0, 50_000_000.0, 0.0);
        disk_busy.exited = true;
        let list = vec![
            proc("cpu-1", 1, 90.0, 500.0, 0.0, 0.0),
            proc("cpu-2", 2, 80.0, 400.0, 0.0, 0.0),
            proc("cpu-3", 3, 70.0, 300.0, 0.0, 0.0),
            proc("mem-1", 4, 1.0, 9_000.0, 0.0, 0.0),
            disk_busy,
            proc("net-1", 11, 0.2, 50.0, 0.0, 20_000_000.0),
        ];
        let picked = select_top_processes(list, 4);
        let keys: Vec<_> = picked.iter().map(|p| p.instance_key.as_str()).collect();
        assert_eq!(keys, ["cpu-1", "mem-1", "disk-only", "net-1"]);
        assert!(picked[2].exited);
    }
}

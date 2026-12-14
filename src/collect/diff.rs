use crate::{
    core::{DiskInfo, GpuInfo, NetworkInfo, SourceError, SystemInfo},
    sources::{self, DiskSource, GpuSource, NetworkSource, SystemSource},
};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

/// Keep a baseline only across consecutive successful reads. A long pause or
/// an unusually short read after a delayed sample cannot give a useful rate.
fn continuous(elapsed: Duration, interval: Duration) -> bool {
    elapsed >= Duration::from_millis(200) && elapsed <= interval.saturating_mul(4)
}

fn timed<T, U>(
    interval: Duration,
    mut sample: impl FnMut() -> Result<T, SourceError>,
    mut convert: impl FnMut(T, Option<Duration>) -> U,
) -> impl FnMut() -> Result<U, SourceError> {
    let mut previous = None;
    move || {
        let last = previous.take();
        let value = sample()?;
        let now = Instant::now();
        previous = Some(now);
        let elapsed = last
            .map(|t| now.duration_since(t))
            .filter(|d| continuous(*d, interval));
        Ok(convert(value, elapsed))
    }
}

fn percent(value: Option<f32>) -> Option<f32> {
    value.filter(|v| v.is_finite()).map(|v| v.clamp(0., 100.))
}

pub(super) fn system(interval: Duration) -> impl FnMut() -> Result<SystemInfo, SourceError> {
    let mut source = sources::system_source();
    timed(
        interval,
        move || source.sample(),
        |mut data, elapsed| {
            data.cpu_percent = elapsed.and_then(|_| percent(data.cpu_percent));
            for core in &mut data.cores {
                *core = elapsed.and_then(|_| percent(*core));
            }
            data
        },
    )
}

pub(super) fn gpus(interval: Duration) -> impl FnMut() -> Result<Vec<GpuInfo>, SourceError> {
    let mut known = HashSet::new();
    let mut source = sources::gpu_source();
    timed(
        interval,
        move || source.sample(),
        move |mut devices, elapsed| {
            for gpu in &mut devices {
                gpu.usage = if elapsed.is_some() && known.contains(&gpu.id) {
                    percent(gpu.usage)
                } else {
                    None
                };
            }
            known = devices.iter().map(|gpu| gpu.id.clone()).collect();
            devices
        },
    )
}

type Pair = [Option<u64>; 2];

/// Match by device ID, never by enumeration order. Replace the entire map on
/// each sample, so a reattached device starts without a baseline.
fn rates(
    previous: &HashMap<String, Pair>,
    id: &str,
    current: Pair,
    elapsed: Option<Duration>,
) -> Pair {
    let (Some(old), Some(dt)) = (previous.get(id), elapsed) else {
        return [None; 2];
    };
    std::array::from_fn(|i| {
        let delta = current[i]?.checked_sub(old[i]?)?;
        (u128::from(delta) * 1_000_000_000)
            .checked_div(dt.as_nanos())?
            .try_into()
            .ok()
    })
}

pub(super) fn disks(interval: Duration) -> impl FnMut() -> Result<Vec<DiskInfo>, SourceError> {
    let mut source = sources::disk_source();
    let mut previous = HashMap::new();
    timed(
        interval,
        move || source.sample(),
        move |disks, elapsed| {
            let mut next = HashMap::with_capacity(disks.len());
            let rows = disks
                .into_iter()
                .map(|disk| {
                    let counters = [disk.read_bytes, disk.write_bytes];
                    let [read_bps, write_bps] = rates(&previous, &disk.id, counters, elapsed);
                    next.insert(disk.id.clone(), counters);
                    DiskInfo {
                        id: disk.id,
                        name: disk.name,
                        total: disk.total,
                        available: disk.available,
                        read_bps,
                        write_bps,
                    }
                })
                .collect();
            previous = next;
            rows
        },
    )
}

pub(super) fn networks(
    interval: Duration,
) -> impl FnMut() -> Result<Vec<NetworkInfo>, SourceError> {
    let mut source = sources::network_source();
    let mut previous = HashMap::new();
    timed(
        interval,
        move || source.sample(),
        move |networks, elapsed| {
            let mut next = HashMap::with_capacity(networks.len());
            let rows = networks
                .into_iter()
                .map(|net| {
                    let counters = [Some(net.rx_bytes), Some(net.tx_bytes)];
                    let [rx_bps, tx_bps] = rates(&previous, &net.id, counters, elapsed);
                    next.insert(net.id.clone(), counters);
                    NetworkInfo {
                        id: net.id,
                        name: net.name,
                        rx_bps,
                        tx_bps,
                    }
                })
                .collect();
            previous = next;
            rows
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_use_elapsed_time_and_handle_resets_independently() {
        let old = HashMap::from([("eth0".to_string(), [Some(100), Some(200)])]);
        let counters = [Some(400), Some(0)];
        let dt = Some(Duration::from_millis(1500));
        assert_eq!(rates(&old, "eth0", counters, dt), [Some(200), None]);
        assert_eq!(rates(&old, "eth0", [None, Some(200)], dt), [None, Some(0)]);
        assert_eq!(rates(&old, "eth0", counters, None), [None; 2]);
        assert_eq!(rates(&old, "eth1", counters, dt), [None; 2]);
    }

    #[test]
    fn reject_counter_overflow_and_invalid_time_or_percent() {
        let old = HashMap::from([("a".to_owned(), [Some(0); 2])]);
        for d in [Duration::ZERO, Duration::from_millis(250)] {
            assert_eq!(rates(&old, "a", [Some(u64::MAX); 2], Some(d)), [None; 2]);
        }
        let interval = Duration::from_secs(2);
        assert!(continuous(Duration::from_millis(250), interval));
        assert!(!continuous(Duration::from_secs(60), interval));
        assert!(!continuous(Duration::ZERO, interval));
        assert_eq!(percent(Some(f32::NAN)), None);
        assert_eq!(percent(Some(100.01)), Some(100.));
    }
}

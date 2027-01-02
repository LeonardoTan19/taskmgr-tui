use crate::{
    core::{DiskInfo, DiskTime, Duplex, GpuInfo, LinkSpeed, NetworkInfo, SourceError, SystemInfo},
    sources::{self, DiskSource, GpuSource, NetworkSource, SystemSource},
};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

/// Keep a baseline only across consecutive successful reads. A long pause or
/// an unusually short read after a delayed sample cannot give a useful rate.
pub(super) fn continuous(elapsed: Duration, interval: Duration) -> bool {
    elapsed >= Duration::from_millis(200) && elapsed <= interval.saturating_mul(4)
}

fn timed<T, U>(
    mut sample: impl FnMut() -> Result<T, SourceError>,
    mut convert: impl FnMut(T, Option<Duration>) -> U,
) -> impl FnMut(Duration) -> Result<U, SourceError> {
    let mut previous = None;
    move |interval| {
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

pub(super) fn system() -> impl FnMut(Duration) -> Result<SystemInfo, SourceError> {
    let mut source = sources::system_source();
    timed(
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

pub(super) fn gpus(
    reset: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> impl FnMut(Duration) -> Result<Vec<GpuInfo>, SourceError> {
    let mut known = HashSet::new();
    let mut source = sources::gpu_source();
    timed(
        move || {
            // A pause during a slow read belongs to the next sample.
            let resumed = reset.swap(false, std::sync::atomic::Ordering::Relaxed);
            Ok((source.sample()?, resumed))
        },
        move |(mut devices, resumed), elapsed| {
            for gpu in &mut devices {
                gpu.usage = if !resumed && elapsed.is_some() && known.contains(&gpu.id) {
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
fn rates(previous: Option<Pair>, current: Pair, elapsed: Option<Duration>) -> Pair {
    let (Some(old), Some(dt)) = (previous, elapsed) else {
        return [None; 2];
    };
    std::array::from_fn(|i| {
        let delta = current[i]?.checked_sub(old[i]?)?;
        crate::common::bytes_per_second(delta.into(), dt)
    })
}

fn activity(
    old: Option<DiskTime>,
    current: Option<DiskTime>,
    elapsed: Option<Duration>,
) -> Option<f32> {
    use DiskTime::{BusyMs, Idle};
    let dt = elapsed?.as_secs_f64();
    if dt == 0. {
        return None;
    }
    let fraction = match (old?, current?) {
        (BusyMs(before), BusyMs(now)) => now.checked_sub(before)? as f64 / (dt * 1000.),
        (
            Idle {
                idle: i0,
                query: q0,
            },
            Idle {
                idle: i1,
                query: q1,
            },
        ) => {
            let interval = q1.checked_sub(q0)?;
            if interval == 0 {
                return None;
            }
            // Use the driver's own sampling interval. Concurrent read and write
            // requests can overlap, so summing their durations would overcount.
            1. - i1.checked_sub(i0)? as f64 / interval as f64
        }
        _ => return None,
    };
    percent(Some((100. * fraction) as f32))
}

fn utilization(rx: Option<u64>, tx: Option<u64>, link: Option<LinkSpeed>) -> Option<f32> {
    let (received, sent) = (rx? as f64 * 8., tx? as f64 * 8.);
    let LinkSpeed { rx, tx, duplex } = link?;
    if rx == 0 || tx == 0 {
        return None;
    }
    let (rx, tx) = (received / rx as f64, sent / tx as f64);
    let fraction = match duplex {
        Some(Duplex::Half) => rx + tx,
        _ => rx.max(tx),
    };
    percent(Some((100. * fraction) as f32))
}

pub(super) fn disks() -> impl FnMut(Duration) -> Result<Vec<DiskInfo>, SourceError> {
    let mut source = sources::disk_source();
    let mut previous = HashMap::new();
    timed(
        move || source.sample(),
        move |disks, elapsed| {
            let mut next = HashMap::with_capacity(disks.len());
            let rows = disks
                .into_iter()
                .map(|disk| {
                    let counters = [disk.read_bytes, disk.write_bytes];
                    let old = previous.get(&disk.id).copied();
                    let [read_bps, write_bps] =
                        rates(old.map(|(bytes, _)| bytes), counters, elapsed);
                    next.insert(disk.id.clone(), (counters, disk.time));
                    DiskInfo {
                        active_percent: activity(
                            old.and_then(|(_, time)| time),
                            disk.time,
                            elapsed,
                        ),
                        layout: disk.layout,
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

pub(super) fn networks() -> impl FnMut(Duration) -> Result<Vec<NetworkInfo>, SourceError> {
    let mut source = sources::network_source();
    let mut previous = HashMap::new();
    timed(
        move || source.sample(),
        move |networks, elapsed| {
            let mut next = HashMap::with_capacity(networks.len());
            let rows = networks
                .into_iter()
                .map(|net| {
                    let counters = [Some(net.rx_bytes), Some(net.tx_bytes)];
                    let link = net.link;
                    let old = previous.get(&net.id).copied();
                    let [rx_bps, tx_bps] = rates(old.map(|(bytes, _)| bytes), counters, elapsed);
                    next.insert(net.id.clone(), (counters, link));
                    NetworkInfo {
                        link,
                        utilization: if old.is_some_and(|(_, previous_link)| previous_link == link)
                        {
                            utilization(rx_bps, tx_bps, link)
                        } else {
                            None
                        },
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
    fn busy_time_and_link_utilization_handle_gaps_resets_and_duplex() {
        let dt = Some(Duration::from_millis(500));
        let busy = |ms| Some(DiskTime::BusyMs(ms));
        assert_eq!(activity(busy(200), busy(525), dt), Some(65.));
        assert_eq!(activity(busy(200), busy(800), dt), Some(100.));
        assert_eq!(activity(busy(200), busy(100), dt), None);
        assert_eq!(activity(None, busy(200), dt), None);
        assert_eq!(activity(busy(200), busy(200), dt), Some(0.));
        let rate = |link| utilization(Some(12_500_000), Some(25_000_000), link);
        let gigabit = 1_000_000_000;
        let link = |duplex, tx| {
            Some(LinkSpeed {
                rx: gigabit,
                tx,
                duplex,
            })
        };
        assert_eq!(rate(link(Some(Duplex::Full), gigabit)), Some(20.));
        assert_eq!(rate(link(Some(Duplex::Full), 250_000_000)), Some(80.));
        assert_eq!(rate(link(None, 250_000_000)), Some(80.));
        assert_eq!(rate(link(Some(Duplex::Half), gigabit)), Some(30.));
        assert_eq!(rate(link(Some(Duplex::Half), 500_000_000)), Some(50.));
        assert_eq!(rate(None), None);
        assert_eq!(
            utilization(None, Some(0), link(Some(Duplex::Half), gigabit)),
            None
        );
    }

    #[test]
    fn windows_disk_activity_uses_query_clock_and_rejects_resets() {
        let sample = |idle, query| Some(DiskTime::Idle { idle, query });
        let dt = Some(Duration::from_millis(950));
        let old = sample(20_000_000, 100_000_000);
        assert_eq!(
            activity(old, sample(23_500_000, 110_000_000), dt),
            Some(65.)
        );
        assert_eq!(activity(old, sample(30_000_000, 110_000_000), dt), Some(0.));
        assert_eq!(
            activity(old, sample(20_000_000, 110_000_000), dt),
            Some(100.)
        );
        assert_eq!(activity(old, old, dt), None);
        assert_eq!(activity(old, sample(0, 110_000_000), dt), None);
        assert_eq!(activity(old, sample(21_000_000, 90_000_000), dt), None);
        assert_eq!(activity(old, sample(21_000_000, 110_000_000), None), None);
    }

    #[test]
    fn rates_use_elapsed_time_and_handle_resets_independently() {
        let old = Some([Some(100), Some(200)]);
        let counters = [Some(400), Some(0)];
        let dt = Some(Duration::from_millis(1500));
        assert_eq!(rates(old, counters, dt), [Some(200), None]);
        assert_eq!(rates(old, [None, Some(200)], dt), [None, Some(0)]);
        assert_eq!(rates(old, counters, None), [None; 2]);
        assert_eq!(rates(None, counters, dt), [None; 2]);
    }

    #[test]
    fn reject_counter_overflow_and_invalid_time_or_percent() {
        let old = Some([Some(0); 2]);
        for d in [Duration::ZERO, Duration::from_millis(250)] {
            assert_eq!(rates(old, [Some(u64::MAX); 2], Some(d)), [None; 2]);
        }
        let interval = Duration::from_secs(2);
        assert!(continuous(Duration::from_millis(250), interval));
        assert!(!continuous(Duration::from_secs(60), interval));
        assert!(!continuous(Duration::ZERO, interval));
        assert_eq!(percent(Some(f32::NAN)), None);
        assert_eq!(percent(Some(100.01)), Some(100.));
    }
}

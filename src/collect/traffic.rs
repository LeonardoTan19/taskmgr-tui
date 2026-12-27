use super::store::Inspection;
use crate::{
    core::{ProcessTarget, SourceError},
    sources::{self, TcpCounters},
};
use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct Traffic {
    pub target: ProcessTarget,
    pub generation: u64,
    pub rates: Result<Option<TcpRates>, SourceError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TcpRates {
    pub bps: [u64; 2],
    pub partial: bool,
}

impl super::worker::SampleSize for Traffic {
    fn size(&self) -> usize {
        1
    }
}
impl super::history::Project<()> for Traffic {
    fn project(&self, _: &mut Arc<[String]>) {}
}

// Only sockets visible at both ends have a known delta. Never subtract
// process-wide sums: a closing socket would erase bytes from other sockets.
fn rates<K: Eq + Hash>(
    old: &HashMap<K, [u64; 2]>,
    new: &HashMap<K, [u64; 2]>,
    elapsed: Duration,
) -> Option<TcpRates> {
    let mut total = [0u128; 2];
    let mut matched = 0;
    for (id, now) in new {
        let Some(last) = old.get(id) else { continue };
        matched += 1;
        for i in 0..2 {
            total[i] += u128::from(now[i].checked_sub(last[i])?);
        }
    }
    if matched == 0 && !(old.is_empty() && new.is_empty()) {
        return None;
    }
    let rate = |bytes| crate::common::bytes_per_second(bytes, elapsed);
    Some(TcpRates {
        bps: [rate(total[0])?, rate(total[1])?],
        partial: matched != old.len() || matched != new.len(),
    })
}

#[derive(Default)]
pub(super) struct ListRates {
    sampled: Option<Instant>,
    previous: HashMap<ProcessTarget, ListCounters>,
}

struct ListCounters {
    disk: Option<[u64; 2]>,
    tcp: Option<TcpCounters>,
}

impl ListRates {
    pub fn enrich(&mut self, rows: &mut [crate::core::ProcessRow], interval: Duration) {
        let mut tcp = sources::traffic::sample_many(
            rows.iter()
                .filter(|r| !r.exited && r.instance.is_some())
                .map(|r| r.key.pid),
        )
        .unwrap_or_default();
        let now = Instant::now();
        let elapsed = self
            .sampled
            .replace(now)
            .map(|t| now.duration_since(t))
            .filter(|dt| super::diff::continuous(*dt, interval));
        let disk = sources::disk_reader();
        let verified = sources::verifier();
        let mut next = HashMap::with_capacity(rows.len());
        for row in rows {
            let Some(instance) = row.instance.filter(|_| !row.exited) else {
                continue;
            };
            let target = ProcessTarget {
                key: row.key,
                instance,
            };
            let pid = row.key.pid;
            let current = ListCounters {
                disk: disk(pid).ok(),
                tcp: tcp.remove(&pid).and_then(Result::ok),
            };
            // The pid must still refer to the instance from the list scan.
            if !verified(target) {
                continue;
            }
            if let (Some(old), Some(dt)) = (self.previous.get(&target), elapsed) {
                let disk = old.disk.zip(current.disk).and_then(|(a, b)| {
                    let delta =
                        u128::from(b[0].checked_sub(a[0])?) + u128::from(b[1].checked_sub(a[1])?);
                    crate::common::bytes_per_second(delta, dt)
                });
                let net = old
                    .tcp
                    .as_ref()
                    .zip(current.tcp.as_ref())
                    .and_then(|(a, b)| {
                        let sample = rates(&a.sockets, &b.sockets, dt)?;
                        let [rx, tx] = sample.bps;
                        Some((rx.checked_add(tx)?, sample.partial || a.shared || b.shared))
                    });
                if disk.is_some() || net.is_some() {
                    let m = row.metrics.get_or_insert_with(Default::default);
                    m.disk_bps = disk;
                    m.network_bps = net.map(|(bps, _)| bps);
                    m.network_partial = net.is_some_and(|(_, partial)| partial);
                }
            }
            next.insert(target, current);
        }
        self.previous = next;
    }
}

pub(super) fn sampler(
    request: Arc<Mutex<Inspection>>,
) -> impl FnMut(Duration) -> Result<Traffic, SourceError> {
    let mut previous: Option<(u64, Instant, TcpCounters)> = None;
    move |interval| {
        let (target, generation) = {
            let r = request.lock().unwrap();
            (r.target.ok_or(SourceError::Cancelled)?, r.generation)
        };
        let last = previous.take();
        let read = || {
            if !sources::verified(target) {
                return Err(SourceError::Changed);
            }
            let counters = sources::traffic::sample(target.key.pid)?;
            if !sources::verified(target) {
                return Err(SourceError::Changed);
            }
            let now = Instant::now();
            let result = last.and_then(|(id, time, old)| {
                let dt = now.duration_since(time);
                if id != generation || !super::diff::continuous(dt, interval) {
                    return None;
                }
                rates(&old.sockets, &counters.sockets, dt)
            });
            previous = Some((generation, now, counters));
            Ok(result)
        };
        Ok(Traffic {
            target,
            generation,
            rates: read(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    #[test]
    fn list_rates_follow_live_loopback_and_reject_changed_instances() {
        use crate::sources::{ProcessDemand, ProcessSource};
        use std::{
            io::{Read, Write},
            net::{TcpListener, TcpStream},
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        let mut source = sources::process_source();
        // Linux defers identity verification for processes born in this clock tick.
        let mut rows = (0..10)
            .find_map(|_| {
                let mut rows = source.sample(ProcessDemand::List).unwrap();
                rows.retain(|r| r.key.pid == std::process::id() && r.instance.is_some());
                if rows.is_empty() {
                    std::thread::sleep(Duration::from_millis(20));
                    return None;
                }
                Some(rows)
            })
            .unwrap();
        let mut list = ListRates::default();
        let interval = Duration::from_secs(1);
        list.enrich(&mut rows, interval);
        assert!(rows[0].metrics.is_none());
        client.write_all(&[1; 4096]).unwrap();
        server.read_exact(&mut [0; 4096]).unwrap();
        list.sampled = Some(Instant::now() - interval);
        list.enrich(&mut rows, interval);
        let metrics = rows[0].metrics.take().unwrap();
        assert!(metrics.network_bps.unwrap() > 0);
        assert!(metrics.disk_bps.is_some());
        rows[0].instance = Some(rows[0].instance.unwrap() ^ 1);
        list.sampled = Some(Instant::now() - interval);
        list.enrich(&mut rows, interval);
        assert!(rows[0].metrics.is_none() && list.previous.is_empty());
    }

    #[test]
    fn short_connections_do_not_turn_an_unknown_delta_into_zero() {
        let dt = Duration::from_secs(1);
        let empty = HashMap::new();
        let one = HashMap::from([(1, [100, 200])]);
        let other = HashMap::from([(2, [100, 200])]);
        let both = HashMap::from([(1, [100, 200]), (2, [100, 200])]);
        for (a, b) in [(&empty, &one), (&one, &empty), (&one, &other)] {
            assert_eq!(rates(a, b, dt), None);
        }
        for (a, b) in [(&one, &both), (&both, &one)] {
            assert_eq!(
                rates(a, b, dt),
                Some(TcpRates {
                    bps: [0, 0],
                    partial: true
                })
            );
        }
        assert_eq!(
            rates(&empty, &empty, dt),
            Some(TcpRates {
                bps: [0, 0],
                partial: false
            })
        );
    }

    #[test]
    fn only_surviving_sockets_contribute_and_resets_leave_gaps() {
        let old = HashMap::from([(1, [10, 90]), (2, [5000, 6000]), (3, [1, 1])]);
        let new = HashMap::from([(1, [50, 100]), (4, [9999, 9999]), (3, [5, 1])]);
        let dt = Duration::from_millis(500);
        assert_eq!(
            rates(&old, &new, dt),
            Some(TcpRates {
                bps: [88, 20],
                partial: true
            })
        );
        assert_eq!(rates(&new, &old, dt), None);
        assert_eq!(rates(&old, &HashMap::new(), dt), None);
        assert_eq!(
            rates(&new, &new, dt),
            Some(TcpRates {
                bps: [0, 0],
                partial: false
            })
        );
        assert_eq!(rates(&new, &new, Duration::ZERO), None);
    }
}

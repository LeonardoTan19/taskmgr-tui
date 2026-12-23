use std::{
    io,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};

use crate::{
    common::join_until,
    sources::{ProcessDemand, ProcessSource, process_source},
};

use super::{Snapshot, diff, store::Store, worker::Worker};
use crate::{
    core::Domain,
    sources::{Native, ServiceSource, SessionSource, StartupSource},
};

fn schedule(mut intervals: [Duration; 8], active: Domain, recording: bool) -> [Duration; 8] {
    use Domain::*;
    let domains = [
        Performance,
        Processes,
        Performance,
        Performance,
        Performance,
        Services,
        Startup,
        Sessions,
    ];
    for (interval, domain) in intervals.iter_mut().zip(domains) {
        let recorded = recording && matches!(domain, Performance | Processes);
        if domain != active && !recorded {
            *interval = interval.saturating_mul(2);
        }
    }
    intervals
}

// The recording owns this request. Dropping it restores list-only sampling
// even when the writer exits with an error.
pub struct Tracking {
    pid: u32,
    instance: u64,
    first: Mutex<Option<SyncSender<Option<String>>>>,
}
type Requests = Arc<Mutex<Weak<Tracking>>>;

pub struct Sampler {
    requests: Requests,
    store: Arc<Store>,
    workers: Vec<(Domain, Worker)>,
}

impl Sampler {
    pub fn track(&self, pid: u32, instance: u64) -> (Arc<Tracking>, Receiver<Option<String>>) {
        let (tx, rx) = sync_channel(1);
        let tracking = Arc::new(Tracking {
            pid,
            instance,
            first: Mutex::new(Some(tx)),
        });
        *self.requests.lock().unwrap() = Arc::downgrade(&tracking);
        self.refresh(Domain::Processes);
        (tracking, rx)
    }

    pub fn store(&self) -> Arc<Store> {
        self.store.clone()
    }

    pub fn start(intervals: [Duration; 8], points: usize) -> io::Result<Self> {
        let intervals = schedule(intervals, Domain::default(), false);
        let mut sampler = Self::performance(intervals, points.max(1))?;
        let store = &sampler.store;
        sampler.workers.extend([
            (
                Domain::Processes,
                Self::processes(
                    store,
                    intervals[1],
                    None,
                    sampler.requests.clone(),
                    process_source,
                    ProcessDemand::List,
                )?,
            ),
            (
                Domain::Services,
                Worker::spawn(
                    store,
                    "services",
                    intervals[5],
                    0,
                    |s| &mut s.services,
                    None,
                    || |_| Native.services(),
                )?,
            ),
            (
                Domain::Startup,
                Worker::spawn(
                    store,
                    "startup",
                    intervals[6],
                    0,
                    |s| &mut s.startup,
                    None,
                    || |_| Native.startup(),
                )?,
            ),
            (
                Domain::Sessions,
                Worker::spawn(
                    store,
                    "sessions",
                    intervals[7],
                    0,
                    |s| &mut s.sessions,
                    None,
                    || |_| Native.sessions(),
                )?,
            ),
            (
                Domain::Network,
                Worker::spawn(
                    store,
                    "endpoints",
                    super::worker::PAUSED,
                    0,
                    |s| &mut s.endpoints,
                    None,
                    || |_| super::endpoints::sample(),
                )?,
            ),
        ]);
        Ok(sampler)
    }

    pub fn headless(
        intervals: [Duration; 8],
        first: Option<SyncSender<Snapshot>>,
        pid: Option<u32>,
    ) -> io::Result<Self> {
        let mut sampler = Self::performance(intervals, 0)?;
        if first.is_some() {
            sampler.workers.push((
                Domain::Processes,
                Self::processes(
                    &sampler.store,
                    intervals[1],
                    first,
                    sampler.requests.clone(),
                    process_source,
                    pid.map_or(ProcessDemand::Discover, |pid| ProcessDemand::Details {
                        pid,
                        instance: None,
                    }),
                )?,
            ));
        }
        Ok(sampler)
    }

    #[cfg(test)]
    pub(crate) fn sample_once<S: ProcessSource + 'static>(
        store: &Arc<Store>,
        factory: impl FnOnce() -> S + Send + std::panic::UnwindSafe + 'static,
    ) {
        let (tx, rx) = sync_channel(1);
        let worker = Self::processes(
            store,
            Duration::from_secs(60),
            Some(tx),
            Requests::default(),
            factory,
            ProcessDemand::List,
        )
        .unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        worker.disconnect().join().unwrap();
    }

    fn processes<S: ProcessSource + 'static>(
        store: &Arc<Store>,
        interval: Duration,
        first: Option<SyncSender<Snapshot>>,
        requests: Requests,
        factory: impl FnOnce() -> S + Send + std::panic::UnwindSafe + 'static,
        mut initial: ProcessDemand,
    ) -> io::Result<Worker> {
        let subscriptions = store.subscriptions.clone();
        Worker::spawn(
            store,
            "processes",
            interval,
            0,
            |s| &mut s.processes,
            first,
            move || {
                let mut source = factory();
                move |_| {
                    let request = requests.lock().unwrap().upgrade();
                    let demand = request.as_ref().map_or_else(
                        || std::mem::take(&mut initial),
                        |r| ProcessDemand::Details {
                            pid: r.pid,
                            instance: Some(r.instance),
                        },
                    );
                    source.applications(subscriptions.applications());
                    let result = source.sample(demand);
                    if let Some(r) = request
                        && let Some(tx) = r.first.lock().unwrap().take()
                    {
                        let exe = result
                            .as_ref()
                            .ok()
                            .and_then(|rows| {
                                rows.iter().find(|row| {
                                    row.key.pid == r.pid && row.instance == Some(r.instance)
                                })
                            })
                            .and_then(|row| row.metrics.as_ref()?.exe.clone());
                        let _ = tx.try_send(exe);
                    }
                    result
                }
            },
        )
    }

    fn performance(intervals: [Duration; 8], points: usize) -> io::Result<Self> {
        let store = Arc::new(Store::default());
        let workers = [
            Worker::spawn(
                &store,
                "system",
                intervals[0],
                points,
                |s| &mut s.system,
                None,
                diff::system,
            )?,
            Worker::spawn(
                &store,
                "disks",
                intervals[2],
                points,
                |s| &mut s.disks,
                None,
                diff::disks,
            )?,
            Worker::spawn(
                &store,
                "networks",
                intervals[3],
                points,
                |s| &mut s.networks,
                None,
                diff::networks,
            )?,
            Worker::spawn(
                &store,
                "gpus",
                intervals[4],
                points,
                |s| &mut s.gpus,
                None,
                diff::gpus,
            )?,
        ]
        .into_iter()
        .map(|w| (Domain::Performance, w))
        .collect();
        Ok(Self {
            store,
            workers,
            requests: Default::default(),
        })
    }

    pub fn update_frame(&self, frame: &mut Snapshot, domain: Domain, window: Duration) -> bool {
        self.store.update_frame(frame, domain, window)
    }

    pub fn refresh(&self, domain: Domain) {
        for (_, worker) in self.workers.iter().filter(|(group, _)| *group == domain) {
            worker.refresh();
        }
    }

    pub fn configure(
        &self,
        intervals: [Duration; 8],
        points: usize,
        active: Domain,
        recording: bool,
        switched: bool,
    ) {
        let [
            system,
            processes,
            disks,
            networks,
            gpus,
            services,
            startup,
            sessions,
        ] = schedule(intervals, active, recording);
        let endpoints = if active == Domain::Network {
            intervals[3]
        } else {
            super::worker::PAUSED
        };
        for ((domain, worker), interval) in self.workers.iter().zip([
            system, disks, networks, gpus, processes, services, startup, sessions, endpoints,
        ]) {
            worker.configure(
                interval,
                if *domain == Domain::Performance {
                    points
                } else {
                    0
                },
                switched && *domain == active,
            );
        }
    }

    pub fn stopped(&self) -> impl Iterator<Item = &str> {
        self.workers
            .iter()
            .filter_map(|(_, worker)| worker.stopped_name())
    }

    pub fn stop(self) {
        let deadline = Instant::now() + Duration::from_millis(250);
        let workers: Vec<_> = self
            .workers
            .into_iter()
            .map(|(_, worker)| worker.disconnect())
            .collect();

        for worker in workers {
            join_until(worker, deadline);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inactive_domains_double_their_own_intervals_except_during_recording() {
        let intervals = [1, 3, 7, 2, 4, 9, 60, 30].map(Duration::from_secs);
        for (active, recording, expected) in [
            (Domain::Processes, false, [2, 3, 14, 4, 8, 18, 120, 60]),
            (Domain::Performance, false, [1, 6, 7, 2, 4, 18, 120, 60]),
            (Domain::Services, false, [2, 6, 14, 4, 8, 9, 120, 60]),
            (Domain::Startup, true, [1, 3, 7, 2, 4, 18, 60, 60]),
            (Domain::Sessions, true, [1, 3, 7, 2, 4, 18, 120, 30]),
        ] {
            assert_eq!(
                schedule(intervals, active, recording),
                expected.map(Duration::from_secs)
            );
        }
    }
}

use std::{
    io,
    panic::catch_unwind,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    common::join_until,
    sources::{ProcessDemand, ProcessSource, process_source},
};

use super::{DomainView, SampleState, Snapshot, diff, store::Store};
use crate::{
    core::{Domain, SourceError},
    sources::{Native, ServiceSource, SessionSource, StartupSource},
};

const MIN_INTERVAL: Duration = Duration::from_millis(250);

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

struct Worker {
    wake: SyncSender<()>,
    thread: JoinHandle<()>,
    settings: Arc<std::sync::Mutex<(Duration, usize)>>,
}
impl Worker {
    fn configure(&self, interval: Duration, capacity: usize, refresh: bool) {
        let mut current = self.settings.lock().unwrap();
        let next = (interval.max(MIN_INTERVAL), capacity);
        // A longer period can be picked up at the old deadline without
        // triggering an extra sample on the page we just left.
        let wake = refresh || next.0 < current.0 || next.1 != current.1;
        *current = next;
        if wake {
            let _ = self.wake.try_send(());
        }
    }
}

trait SampleSize {
    fn size(&self) -> usize;
}
impl<T> SampleSize for Vec<T> {
    fn size(&self) -> usize {
        self.len()
    }
}
impl SampleSize for crate::core::SystemInfo {
    fn size(&self) -> usize {
        self.cores.len()
    }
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
                    ProcessDemand::List,
                )?,
            ),
            (
                Domain::Services,
                Self::spawn_domain(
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
                Self::spawn_domain(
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
                Self::spawn_domain(
                    store,
                    "sessions",
                    intervals[7],
                    0,
                    |s| &mut s.sessions,
                    None,
                    || |_| Native.sessions(),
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
                    pid.map_or(ProcessDemand::Discover, |pid| ProcessDemand::Details {
                        pid,
                        instance: None,
                    }),
                )?,
            ));
        }
        Ok(sampler)
    }

    fn processes(
        store: &Arc<Store>,
        interval: Duration,
        first: Option<SyncSender<Snapshot>>,
        requests: Requests,
        mut initial: ProcessDemand,
    ) -> io::Result<Worker> {
        #[cfg(windows)]
        let subscriptions = store.subscriptions.clone();
        Self::spawn_domain(
            store,
            "processes",
            interval,
            0,
            |s| &mut s.processes,
            first,
            move || {
                let mut source = process_source();
                move |_| {
                    let request = requests.lock().unwrap().upgrade();
                    let demand = request.as_ref().map_or_else(
                        || std::mem::take(&mut initial),
                        |r| ProcessDemand::Details {
                            pid: r.pid,
                            instance: Some(r.instance),
                        },
                    );
                    #[cfg(windows)]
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
            Self::spawn_domain(
                &store,
                "system",
                intervals[0],
                points,
                |s| &mut s.system,
                None,
                diff::system,
            )?,
            Self::spawn_domain(
                &store,
                "disks",
                intervals[2],
                points,
                |s| &mut s.disks,
                None,
                diff::disks,
            )?,
            Self::spawn_domain(
                &store,
                "networks",
                intervals[3],
                points,
                |s| &mut s.networks,
                None,
                diff::networks,
            )?,
            Self::spawn_domain(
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

    fn spawn_domain<
        T: SampleSize + super::history::Project<H> + 'static,
        H: 'static,
        F: FnMut(Duration) -> Result<T, SourceError> + 'static,
    >(
        store: &Arc<Store>,
        name: &'static str,
        interval: Duration,
        capacity: usize,
        domain: fn(&mut Snapshot) -> &mut DomainView<T, H>,
        first: Option<SyncSender<Snapshot>>,
        factory: impl FnOnce() -> F + Send + std::panic::UnwindSafe + 'static,
    ) -> io::Result<Worker> {
        let interval = interval.max(MIN_INTERVAL);
        let publisher = store.clone();
        publisher.update(domain, |view| view.interval = interval);
        let (tx, rx) = sync_channel(1);
        let settings = Arc::new(std::sync::Mutex::new((interval, capacity)));
        let control = settings.clone();
        let worker = thread::Builder::new()
            .name(format!("{name}-sampler"))
            .spawn(move || {
                // Only the constructor crosses the thread boundary. In particular,
                // the GPU source itself need not implement Send.
                let outcome = catch_unwind(|| {
                    let mut first = first;
                    let mut sample = factory();
                    let mut ids = Arc::default();
                    let mut last_failure = None;
                    let mut last_slow = None;
                    loop {
                        let (interval, capacity) = *control.lock().unwrap();
                        publisher.update(domain, |v| {
                            v.interval = interval;
                            let extra = v.history.len().saturating_sub(capacity);
                            v.history.drain(..extra);
                        });
                        let started = Instant::now();
                        let result = sample(interval);
                        let elapsed = started.elapsed();
                        if let Err(error) = &result {
                            if last_failure.is_none_or(|(e, t): (_, Instant)| {
                                e != *error || t.elapsed() >= Duration::from_secs(60)
                            }) {
                                tracing::warn!(name, ?error, ?elapsed, "sampling failed");
                                last_failure = Some((*error, started));
                            }
                        } else if last_failure.take().is_some() {
                            tracing::info!(name, "sampling recovered")
                        }
                        if elapsed > interval.saturating_mul(2)
                            && last_slow
                                .is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(60))
                        {
                            tracing::warn!(
                                name,
                                ?elapsed,
                                ?interval,
                                count = result.as_ref().ok().map(SampleSize::size),
                                "slow sample"
                            );
                            last_slow = Some(started);
                        }
                        publisher.publish_domain(domain, result, capacity, &mut ids);
                        // Capture the exact first publication even if the CLI is delayed.
                        if let Some(tx) = first.take() {
                            let view = publisher.view();
                            let _ = tx.try_send(view);
                        }
                        if !wait_for_next(&rx, started, || control.lock().unwrap().0) {
                            break;
                        }
                    }
                });
                if outcome.is_err() {
                    publisher.update(domain, |view| view.state = SampleState::Stopped);
                    tracing::error!(name, "sampler stopped after a panic");
                }
            })?;
        Ok(Worker {
            wake: tx,
            thread: worker,
            settings,
        })
    }

    pub fn update_frame(&self, frame: &mut Snapshot, domain: Domain, window: Duration) -> bool {
        self.store.update_frame(frame, domain, window)
    }

    pub fn refresh(&self, domain: Domain) {
        // A pending request already wakes the worker. No need to queue a second one.
        for (_, worker) in self.workers.iter().filter(|(group, _)| *group == domain) {
            let _ = worker.wake.try_send(());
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
        for ((domain, worker), interval) in self.workers.iter().zip([
            system, disks, networks, gpus, processes, services, startup, sessions,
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
            .filter(|(_, w)| w.thread.is_finished())
            .filter_map(|(_, w)| w.thread.thread().name())
    }

    pub fn stop(self) {
        let deadline = Instant::now() + Duration::from_millis(250);
        let workers: Vec<_> = self
            .workers
            .into_iter()
            .map(|(_, worker)| {
                drop(worker.wake);
                worker.thread
            })
            .collect();

        for worker in workers {
            join_until(worker, deadline);
        }
    }
}

/// A manual refresh can shorten the current cycle, but never below MIN_INTERVAL.
fn wait_for_next(
    requests: &Receiver<()>,
    started: Instant,
    interval: impl Fn() -> Duration,
) -> bool {
    let mut refresh = false;
    loop {
        let period = if refresh { MIN_INTERVAL } else { interval() };
        let remaining = period.saturating_sub(started.elapsed());
        match requests.recv_timeout(remaining) {
            Ok(()) => refresh = true,
            Err(RecvTimeoutError::Timeout) => {
                if refresh || started.elapsed() >= interval() {
                    return true;
                }
            }
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ProcessRow;

    struct PanickingSource;

    impl ProcessSource for PanickingSource {
        fn sample(&mut self, _: ProcessDemand) -> Result<Vec<ProcessRow>, SourceError> {
            panic!("simulated sampler fault");
        }
    }

    #[test]
    fn worker_panic_is_isolated_and_visible_to_the_next_frame() {
        let store = Arc::new(Store::default());
        let worker = Sampler::spawn_domain(
            &store,
            "processes",
            Duration::ZERO,
            0,
            |s| &mut s.processes,
            None,
            || |_| PanickingSource.sample(ProcessDemand::List),
        )
        .unwrap();
        worker.thread.join().unwrap();
        let frame = store.frame_view();
        assert_eq!(frame.processes.interval, MIN_INTERVAL);
        assert_eq!(frame.processes.state, SampleState::Stopped);
        assert!(frame.processes.data.is_none());
        assert_eq!(frame.system.state, SampleState::Pending);
    }

    #[test]
    fn refresh_shortens_wait_and_disconnect_stops_worker() {
        let (tx, rx) = sync_channel(1);
        tx.send(()).unwrap();
        assert!(wait_for_next(&rx, Instant::now() - MIN_INTERVAL, || {
            Duration::from_secs(1)
        }));
        drop(tx);
        assert!(!wait_for_next(&rx, Instant::now(), || Duration::from_secs(
            1
        )));
    }

    #[test]
    fn extending_interval_defers_the_old_deadline() {
        let (tx, rx) = sync_channel(1);
        let sender = std::cell::RefCell::new(Some(tx));
        let first = std::cell::Cell::new(true);
        let due = wait_for_next(&rx, Instant::now() - MIN_INTERVAL, || {
            if first.replace(false) {
                MIN_INTERVAL
            } else {
                // Simulate a longer period followed by shutdown at the old deadline.
                sender.borrow_mut().take();
                Duration::from_secs(60)
            }
        });
        assert!(!due);
    }

    #[test]
    fn reconfiguration_wakes_idle_worker_and_trims_history() {
        let store = Arc::new(Store::default());
        let worker = Sampler::spawn_domain(
            &store,
            "disks",
            Duration::from_secs(60),
            10,
            |s| &mut s.disks,
            None,
            || |_| Ok(Vec::new()),
        )
        .unwrap();
        let wait = |count, interval| {
            let end = Instant::now() + Duration::from_secs(3);
            loop {
                let view = store.frame_view().disks;
                if view.history.len() == count && view.interval == interval {
                    return;
                }
                assert!(Instant::now() < end);
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait(1, Duration::from_secs(60));
        worker.wake.send(()).unwrap();
        wait(2, Duration::from_secs(60));
        worker.configure(Duration::from_secs(5), 1, false);
        wait(1, Duration::from_secs(5));
        drop(worker.wake);
        worker.thread.join().unwrap();
    }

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

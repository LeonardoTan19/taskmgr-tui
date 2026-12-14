use std::{
    io,
    panic::catch_unwind,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    common::join_until,
    sources::{ProcessSource, process_source},
};

use super::{DomainView, SampleState, Snapshot, diff, store::Store};
use crate::{
    core::{Domain, SourceError},
    sources::{Native, ServiceSource, SessionSource, StartupSource},
};

const MIN_INTERVAL: Duration = Duration::from_millis(250);

struct Worker {
    wake: SyncSender<()>,
    thread: JoinHandle<()>,
    settings: Arc<std::sync::Mutex<(Duration, usize)>>,
}
impl Worker {
    fn configure(&self, interval: Duration, capacity: usize) {
        let mut current = self.settings.lock().unwrap();
        let next = (interval.max(MIN_INTERVAL), capacity);
        if *current != next {
            *current = next;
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

pub struct Sampler {
    store: Arc<Store>,
    workers: Vec<(Domain, Worker)>,
}

impl Sampler {
    pub fn store(&self) -> Arc<Store> {
        self.store.clone()
    }

    pub fn start(intervals: [Duration; 8], points: usize) -> io::Result<Self> {
        let mut sampler = Self::performance(intervals, points.max(1))?;
        let store = &sampler.store;
        sampler.workers.extend([
            (
                Domain::Processes,
                Self::processes(store, intervals[1], None)?,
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
                    |_| || Native.services(),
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
                    |_| || Native.startup(),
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
                    |_| || Native.sessions(),
                )?,
            ),
        ]);
        Ok(sampler)
    }

    pub fn headless(
        intervals: [Duration; 8],
        first: Option<SyncSender<Snapshot>>,
    ) -> io::Result<Self> {
        let mut sampler = Self::performance(intervals, 0)?;
        if first.is_some() {
            sampler.workers.push((
                Domain::Processes,
                Self::processes(&sampler.store, intervals[1], first)?,
            ));
        }
        Ok(sampler)
    }

    fn processes(
        store: &Arc<Store>,
        interval: Duration,
        first: Option<SyncSender<Snapshot>>,
    ) -> io::Result<Worker> {
        Self::spawn_domain(
            store,
            "processes",
            interval,
            0,
            |s| &mut s.processes,
            first,
            |_| {
                let mut source = process_source();
                move || source.sample()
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
        Ok(Self { store, workers })
    }

    fn spawn_domain<T: SampleSize + 'static, F: FnMut() -> Result<T, SourceError> + 'static>(
        store: &Arc<Store>,
        name: &'static str,
        interval: Duration,
        capacity: usize,
        domain: fn(&mut Snapshot) -> &mut DomainView<T>,
        first: Option<SyncSender<Snapshot>>,
        factory: fn(Duration) -> F,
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
                    let mut interval = interval;
                    let mut sample = factory(interval);
                    let mut last_failure = None;
                    let mut last_slow = None;
                    loop {
                        let (next, capacity) = *control.lock().unwrap();
                        if interval != next {
                            interval = next;
                            sample = factory(interval);
                        }
                        publisher.update(domain, |v| {
                            v.interval = interval;
                            let extra = v.history.len().saturating_sub(capacity);
                            v.history.drain(..extra);
                        });
                        let started = Instant::now();
                        let result = sample();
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
                        publisher.publish_domain(domain, result, capacity);
                        // Capture the exact first publication even if the CLI is delayed.
                        if let Some(tx) = first.take() {
                            let view = publisher.view();
                            let _ = tx.try_send(view);
                        }
                        if !wait_for_next(&rx, started, interval) {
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

    pub fn frame_if_changed(
        &self,
        previous: Option<&Snapshot>,
        domain: Domain,
    ) -> Option<Snapshot> {
        self.store.frame_if_changed(previous, domain)
    }

    pub fn refresh(&self, domain: Domain) {
        // A pending request already wakes the worker. No need to queue a second one.
        for (_, worker) in self.workers.iter().filter(|(group, _)| *group == domain) {
            let _ = worker.wake.try_send(());
        }
    }

    pub fn configure(&self, intervals: [Duration; 8], points: usize) {
        let [
            system,
            processes,
            disks,
            networks,
            gpus,
            services,
            startup,
            sessions,
        ] = intervals;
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
fn wait_for_next(requests: &Receiver<()>, started: Instant, mut interval: Duration) -> bool {
    loop {
        let remaining = interval.saturating_sub(started.elapsed());
        match requests.recv_timeout(remaining) {
            Ok(()) => interval = MIN_INTERVAL,
            Err(RecvTimeoutError::Timeout) => return true,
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
        fn sample(&mut self) -> Result<Vec<ProcessRow>, SourceError> {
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
            |_| || PanickingSource.sample(),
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
        assert!(wait_for_next(
            &rx,
            Instant::now() - MIN_INTERVAL,
            Duration::from_secs(1)
        ));
        drop(tx);
        assert!(!wait_for_next(&rx, Instant::now(), Duration::from_secs(1)));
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
            |_| || Ok(Vec::new()),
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
        worker.configure(Duration::from_secs(5), 1);
        wait(1, Duration::from_secs(5));
        drop(worker.wake);
        worker.thread.join().unwrap();
    }
}

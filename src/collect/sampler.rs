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

#[derive(Clone, Debug)]
pub struct SamplingPlan {
    pub system: Duration,
    pub processes: Duration,
    pub disks: Duration,
    pub networks: Duration,
    pub services: Duration,
    pub startup: Duration,
    pub sessions: Duration,
    pub gpus: Duration,
    pub history_points: usize,
}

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
    performance: [Worker; 4],
    store: Arc<Store>,
    processes: Worker,
    services: Worker,
    startup: Worker,
    sessions: Worker,
}

impl Sampler {
    pub fn start(plan: SamplingPlan) -> io::Result<Self> {
        let store = Arc::new(Store::default());
        let processes = Self::spawn_domain(
            &store,
            "processes",
            plan.processes,
            0,
            |s| &mut s.processes,
            |_| {
                let mut source = process_source();
                move || source.sample()
            },
        )?;
        let points = plan.history_points.max(1);
        let performance = [
            Self::spawn_domain(
                &store,
                "system",
                plan.system,
                points,
                |s| &mut s.system,
                diff::system,
            )?,
            Self::spawn_domain(
                &store,
                "disks",
                plan.disks,
                points,
                |s| &mut s.disks,
                diff::disks,
            )?,
            Self::spawn_domain(
                &store,
                "networks",
                plan.networks,
                points,
                |s| &mut s.networks,
                diff::networks,
            )?,
            Self::spawn_domain(
                &store,
                "gpus",
                plan.gpus,
                points,
                |s| &mut s.gpus,
                diff::gpus,
            )?,
        ];
        Ok(Self {
            services: Self::spawn_domain(
                &store,
                "services",
                plan.services,
                0,
                |s| &mut s.services,
                |_| || Native.services(),
            )?,
            startup: Self::spawn_domain(
                &store,
                "startup",
                plan.startup,
                0,
                |s| &mut s.startup,
                |_| || Native.startup(),
            )?,
            sessions: Self::spawn_domain(
                &store,
                "sessions",
                plan.sessions,
                0,
                |s| &mut s.sessions,
                |_| || Native.sessions(),
            )?,
            store,
            processes,
            performance,
        })
    }

    fn spawn_domain<T: SampleSize + 'static, F: FnMut() -> Result<T, SourceError> + 'static>(
        store: &Arc<Store>,
        name: &'static str,
        interval: Duration,
        capacity: usize,
        domain: fn(&mut Snapshot) -> &mut DomainView<T>,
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
        let workers = match domain {
            Domain::Performance => self.performance.as_slice(),
            Domain::Processes => std::slice::from_ref(&self.processes),
            Domain::Services => std::slice::from_ref(&self.services),
            Domain::Startup => std::slice::from_ref(&self.startup),
            Domain::Sessions => std::slice::from_ref(&self.sessions),
        };
        for worker in workers {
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
        for (worker, interval) in self.performance.iter().zip([system, disks, networks, gpus]) {
            worker.configure(interval, points);
        }
        self.processes.configure(processes, 0);
        self.services.configure(services, 0);
        self.startup.configure(startup, 0);
        self.sessions.configure(sessions, 0);
    }

    pub fn stopped(&self) -> impl Iterator<Item = &str> {
        self.performance
            .iter()
            .chain([
                &self.processes,
                &self.services,
                &self.startup,
                &self.sessions,
            ])
            .filter(|w| w.thread.is_finished())
            .filter_map(|w| w.thread.thread().name())
    }

    pub fn stop(self) {
        // Closing the only sender interrupts even a long scheduled wait.
        let deadline = Instant::now() + Duration::from_millis(250);

        let workers: Vec<_> = self
            .performance
            .into_iter()
            .chain([self.processes, self.services, self.startup, self.sessions])
            .map(|worker| {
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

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
use crate::core::SourceError;

const MIN_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Debug)]
pub struct SamplingPlan {
    pub system: Duration,
    pub processes: Duration,
    pub disks: Duration,
    pub networks: Duration,
    pub gpus: Duration,
    pub history_points: usize,
}

type Worker = (SyncSender<()>, JoinHandle<()>);

pub struct Sampler {
    performance: [Worker; 4],
    store: Arc<Store>,
    processes: Worker,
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
            store,
            processes,
            performance,
        })
    }

    fn spawn_domain<T: 'static, F: FnMut() -> Result<T, SourceError> + 'static>(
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
        let worker = thread::Builder::new()
            .name(format!("{name}-sampler"))
            .spawn(move || {
                // Only the constructor crosses the thread boundary. In particular,
                // the GPU source itself need not implement Send.
                let outcome = catch_unwind(|| {
                    let mut sample = factory(interval);
                    loop {
                        let started = Instant::now();
                        publisher.publish_domain(domain, sample(), capacity);
                        if !wait_for_next(&rx, started, interval) {
                            break;
                        }
                    }
                });
                if outcome.is_err() {
                    publisher.update(domain, |view| view.state = SampleState::Stopped);
                    tracing::error!(name, "performance sampler stopped after a panic");
                }
            })?;
        Ok((tx, worker))
    }

    pub fn frame_if_changed(
        &self,
        previous: Option<&Snapshot>,
        performance: bool,
    ) -> Option<Snapshot> {
        self.store.frame_if_changed(previous, performance)
    }

    pub fn refresh_now(&self) {
        // A pending request already wakes the worker. No need to queue a second one.
        let _ = self.processes.0.try_send(());
    }

    pub fn refresh_performance(&self) {
        for (sender, _) in &self.performance {
            let _ = sender.try_send(());
        }
    }

    pub fn stop(self) {
        // Closing the only sender interrupts even a long scheduled wait.
        let deadline = Instant::now() + Duration::from_millis(250);

        let workers: Vec<_> = self
            .performance
            .into_iter()
            .chain([self.processes])
            .map(|(sender, worker)| {
                drop(sender);
                worker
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
        let (_tx, worker) = Sampler::spawn_domain(
            &store,
            "processes",
            Duration::ZERO,
            0,
            |s| &mut s.processes,
            |_| || PanickingSource.sample(),
        )
        .unwrap();
        worker.join().unwrap();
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
}

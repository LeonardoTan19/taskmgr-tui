use super::{DomainView, SampleState, Snapshot, Store, history::Project};
use crate::core::SourceError;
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
const MIN_INTERVAL: Duration = Duration::from_millis(250);
pub(super) struct Worker {
    wake: SyncSender<()>,
    thread: JoinHandle<()>,
    settings: Arc<std::sync::Mutex<Settings>>,
}

struct Settings {
    interval: Duration,
    capacity: usize,
    once: bool,
}

/// Disable periodic sampling while still accepting explicit one-shot requests.
pub(super) const PAUSED: Duration = Duration::MAX;

impl Worker {
    pub(super) fn refresh(&self) {
        // One pending wake already guarantees a refresh.
        let _ = self.wake.try_send(());
    }

    /// Request one sample even when periodic sampling is disabled.
    pub(super) fn refresh_once(&self) {
        self.settings.lock().unwrap().once = true;
        self.refresh();
    }

    pub(super) fn stopped_name(&self) -> Option<&str> {
        if self.thread.is_finished() {
            self.thread.thread().name()
        } else {
            None
        }
    }

    pub(super) fn disconnect(self) -> JoinHandle<()> {
        drop(self.wake);
        self.thread
    }

    pub(super) fn configure(&self, interval: Duration, capacity: usize, refresh: bool) {
        let mut current = self.settings.lock().unwrap();
        let interval = interval.max(MIN_INTERVAL);
        // A longer period can be picked up at the old deadline without
        // triggering an extra sample on the page we just left.
        let wake = refresh || interval < current.interval || capacity != current.capacity;
        current.interval = interval;
        current.capacity = capacity;
        if wake {
            self.refresh();
        }
    }
}

pub(super) trait SampleSize {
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

impl Worker {
    pub(super) fn spawn<
        T: SampleSize + Project<H> + super::feed::IntoSamplePayload + 'static,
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
        let settings = Arc::new(std::sync::Mutex::new(Settings {
            interval,
            capacity,
            once: false,
        }));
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
                        let (interval, capacity, once) = {
                            let mut settings = control.lock().unwrap();
                            (
                                settings.interval,
                                settings.capacity,
                                std::mem::take(&mut settings.once),
                            )
                        };
                        if interval == PAUSED && !once {
                            if rx.recv().is_err() {
                                break;
                            }
                            continue;
                        }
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
                        let success = result.is_ok();
                        publisher.publish_domain(domain, result, capacity, &mut ids);
                        // Capture the first successful publication even if the CLI is delayed.
                        if success && let Some(tx) = first.take() {
                            let view = publisher.view();
                            let _ = tx.try_send(view);
                        }
                        if !wait_for_next(&rx, started, || control.lock().unwrap().interval) {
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
        if period == PAUSED {
            if requests.recv().is_err() {
                return false;
            }
            refresh = true;
            continue;
        }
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
    use crate::{
        core::{Domain, ProcessRow},
        sources::{ProcessDemand, ProcessSource},
    };
    #[test]
    fn paused_worker_ignores_refresh_until_enabled_and_shuts_down() {
        let store = Arc::new(Store::default());
        let (tx, rx) = sync_channel(2);
        let worker = Worker::spawn(
            &store,
            "endpoints",
            PAUSED,
            0,
            |s| &mut s.endpoints,
            None,
            move || {
                move |_| {
                    tx.try_send(()).unwrap();
                    Ok(Vec::new())
                }
            },
        )
        .unwrap();
        worker.refresh();
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Err(RecvTimeoutError::Timeout)
        );
        worker.configure(MIN_INTERVAL, 0, true);
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        worker.configure(PAUSED, 0, false);
        assert_eq!(
            rx.recv_timeout(MIN_INTERVAL * 2),
            Err(RecvTimeoutError::Timeout)
        );
        worker.configure(MIN_INTERVAL, 0, true);
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        worker.configure(PAUSED, 0, false);
        worker.disconnect().join().unwrap();
    }

    #[test]
    fn first_publication_shares_data_but_only_the_frame_includes_history() {
        use crate::{core::SystemInfo, sources::SystemSource};

        struct FixedSystem;
        impl SystemSource for FixedSystem {
            fn sample(&mut self) -> Result<SystemInfo, SourceError> {
                Ok(SystemInfo {
                    memory_used: 1234,
                    ..Default::default()
                })
            }
        }

        let store = Arc::new(Store::default());
        let (tx, rx) = sync_channel(1);
        let worker = Worker::spawn(
            &store,
            "system",
            Duration::from_secs(60),
            1,
            |s| &mut s.system,
            Some(tx),
            || |_| FixedSystem.sample(),
        )
        .unwrap();
        let recorded = rx.recv_timeout(Duration::from_secs(3)).unwrap().system;
        drop(worker.wake);
        worker.thread.join().unwrap();

        let mut frame = Snapshot::default();
        assert!(store.update_frame(&mut frame, Domain::Performance, Duration::from_secs(60)));
        assert_eq!(recorded.state, SampleState::Ready);
        assert!(recorded.history.is_empty());
        assert!(Arc::ptr_eq(
            recorded.data.as_ref().unwrap(),
            frame.system.data.as_ref().unwrap()
        ));
        assert_eq!(frame.system.history.len(), 1);
        let (time, point) = &frame.system.history[0];
        assert_eq!(Some(*time), recorded.sampled_instant);
        assert_eq!(point.memory_used, 1234);
    }

    struct PanickingSource;

    impl ProcessSource for PanickingSource {
        fn sample(&mut self, _: ProcessDemand) -> Result<Vec<ProcessRow>, SourceError> {
            panic!("simulated sampler fault");
        }
    }

    #[test]
    fn worker_panic_is_isolated_and_visible_to_the_next_frame() {
        let store = Arc::new(Store::default());
        let worker = Worker::spawn(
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
        let worker = Worker::spawn(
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
}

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

use super::{SampleState, Snapshot, store::Store};

const MIN_INTERVAL: Duration = Duration::from_millis(250);

pub struct Sampler {
    store: Arc<Store>,
    refresh: SyncSender<()>,
    worker: JoinHandle<()>,
}

impl Sampler {
    pub fn start(interval: Duration) -> io::Result<Self> {
        Self::spawn(interval, process_source)
    }

    fn spawn<S: ProcessSource>(
        interval: Duration,
        factory: impl FnOnce() -> S + Send + std::panic::UnwindSafe + 'static,
    ) -> io::Result<Self> {
        if interval < MIN_INTERVAL {
            tracing::warn!(?interval, "process sample interval clamped to 250ms");
        }
        let interval = interval.max(MIN_INTERVAL);
        let store = Arc::new(Store::new(interval));
        let publisher = store.clone();
        let (refresh, requests) = sync_channel(1);
        let worker = thread::Builder::new()
            .name("process-sampler".into())
            .spawn(move || {
                let outcome = catch_unwind(|| {
                    let mut source = factory();
                    loop {
                        let started = Instant::now();
                        publisher.publish(source.sample());
                        if !wait_for_next(&requests, started, interval) {
                            break;
                        }
                    }
                });
                if outcome.is_err() {
                    publisher.set_state(SampleState::Stopped);
                    tracing::error!("process sampler stopped after a panic");
                }
            })?;
        Ok(Self {
            store,
            refresh,
            worker,
        })
    }

    pub fn frame_view(&self) -> Snapshot {
        self.store.frame_view()
    }

    pub fn refresh_now(&self) {
        // A pending request already wakes the worker. No need to queue a second one.
        let _ = self.refresh.try_send(());
    }

    pub fn stop(self) {
        // Closing the only sender interrupts even a long scheduled wait.
        drop(self.refresh);
        join_until(self.worker, Instant::now() + Duration::from_millis(250));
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
    use crate::core::{ProcessRow, SourceError};

    struct PanickingSource;

    impl ProcessSource for PanickingSource {
        fn sample(&mut self) -> Result<Vec<ProcessRow>, SourceError> {
            panic!("simulated sampler fault");
        }
    }

    #[test]
    fn worker_panic_is_isolated_and_visible_to_the_next_frame() {
        let sampler = Sampler::spawn(Duration::ZERO, || PanickingSource).unwrap();
        sampler.worker.join().unwrap();
        let frame = sampler.store.frame_view();
        assert_eq!(frame.interval, MIN_INTERVAL);
        assert_eq!(frame.state, SampleState::Stopped);
        assert!(frame.processes.is_none());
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

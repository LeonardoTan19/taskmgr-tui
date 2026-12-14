use std::{
    cell::Cell,
    io,
    panic::catch_unwind,
    sync::{
        Arc,
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    common::join_until,
    core::{ProcessTarget, SourceError, Termination},
    sources::{ProcessControl, process_control},
};

use super::{CommandDone, SubmitError, policy::Policy};

const CAPACITY: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(2);

struct Command {
    target: ProcessTarget,
    deadline: Instant,
}

struct Dispatcher {
    policy: Arc<Policy>,
    requests: SyncSender<Command>,
}

impl Drop for Dispatcher {
    fn drop(&mut self) {
        // Also cancel queued operations if the UI unwinds instead of calling stop.
        self.policy.close();
    }
}

pub struct Executor {
    dispatch: Dispatcher,
    results: Receiver<CommandDone>,
    outstanding: Cell<usize>,
    worker: JoinHandle<()>,
}

impl Executor {
    pub fn start(readonly: bool) -> io::Result<Self> {
        Self::spawn(readonly, process_control)
    }

    fn spawn<C: ProcessControl>(
        readonly: bool,
        factory: impl Fn() -> C + Send + std::panic::RefUnwindSafe + 'static,
    ) -> io::Result<Self> {
        let policy = Arc::new(Policy::new(readonly));
        let gate = policy.clone();
        let (requests, queue) = sync_channel::<Command>(CAPACITY);
        let (replies, results) = sync_channel(CAPACITY);
        let worker = thread::Builder::new()
            .name("command-executor".into())
            .spawn(move || {
                for Command { target, deadline } in queue {
                    let result = if gate.check().is_err() {
                        Ok(Termination::Cancelled)
                    } else if Instant::now() >= deadline {
                        Err(SourceError::Timeout)
                    } else {
                        catch_unwind(|| factory().terminate(&target, deadline)).unwrap_or_else(
                            |_| {
                                gate.close();
                                tracing::error!(
                                    "process controller panicked; disabling further commands"
                                );
                                Err(SourceError::Unavailable)
                            },
                        )
                    };
                    if replies.send(CommandDone { target, result }).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            dispatch: Dispatcher { policy, requests },
            results,
            outstanding: Cell::new(0),
            worker,
        })
    }

    pub fn is_readonly(&self) -> bool {
        self.dispatch.policy.is_readonly()
    }

    pub fn submit(&self, target: ProcessTarget) -> Result<(), SubmitError> {
        self.dispatch.policy.check()?;
        // Reserve one reply slot until try_result consumes it. Shutdown can never
        // block on a full reply queue, even when the UI stops reading immediately.
        let count = self.outstanding.get();
        if count == CAPACITY {
            return Err(SubmitError::Full);
        }
        let command = Command {
            target,
            deadline: Instant::now() + TIMEOUT,
        };
        self.dispatch
            .requests
            .try_send(command)
            .map_err(|e| match e {
                TrySendError::Full(_) => SubmitError::Full,
                TrySendError::Disconnected(_) => SubmitError::Closed,
            })?;
        self.outstanding.set(count + 1);
        Ok(())
    }

    pub fn try_result(&self) -> Option<CommandDone> {
        let result = self.results.try_recv().ok()?;
        self.outstanding.set(self.outstanding.get() - 1);
        Some(result)
    }

    pub fn stop(self) {
        drop(self.dispatch);
        join_until(self.worker, Instant::now() + TIMEOUT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ProcessKey;

    fn target(pid: u32) -> ProcessTarget {
        ProcessTarget {
            key: ProcessKey {
                pid,
                start_time: 100,
            },
            instance: 1234,
        }
    }

    struct MockControl(SyncSender<SyncSender<()>>);

    impl ProcessControl for MockControl {
        fn terminate(
            &mut self,
            target: &ProcessTarget,
            _deadline: Instant,
        ) -> Result<Termination, SourceError> {
            if target.key.pid == 10 {
                let (resume, wait) = sync_channel(1);
                self.0.send(resume).unwrap();
                wait.recv_timeout(TIMEOUT).unwrap();
            }
            Ok(Termination::Exited)
        }
    }

    #[test]
    fn readonly_rejects_before_enqueuing() {
        let executor = Executor::spawn::<MockControl>(true, || unreachable!()).unwrap();
        assert!(executor.is_readonly());
        assert_eq!(executor.submit(target(2)), Err(SubmitError::ReadOnly));
        assert!(executor.try_result().is_none());
        executor.stop();
    }

    #[test]
    fn controller_panic_reports_failure_and_disables_further_writes() {
        let executor =
            Executor::spawn::<MockControl>(false, || panic!("controller fault")).unwrap();
        executor.submit(target(9)).unwrap();
        let reply = executor.results.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(reply.target, target(9));
        assert_eq!(reply.result, Err(SourceError::Unavailable));
        assert_eq!(executor.submit(target(10)), Err(SubmitError::Closed));
        executor.stop();
    }

    #[test]
    fn shutdown_cancels_pending_work_even_if_results_are_not_polled() {
        let (begin, started) = sync_channel(1);
        let executor = Executor::spawn(false, move || MockControl(begin.clone())).unwrap();
        executor.submit(target(9)).unwrap();
        executor.submit(target(10)).unwrap();
        let resume = started.recv_timeout(TIMEOUT).unwrap();
        // Processing 10 means 9 has a buffered result. Consume it to release a slot.
        assert_eq!(executor.try_result().unwrap().target, target(9));
        for i in 1..CAPACITY {
            executor.submit(target(10 + i as u32)).unwrap();
        }
        assert_eq!(executor.submit(target(99)), Err(SubmitError::Full));
        drop(executor.dispatch);
        resume.send(()).unwrap();

        // Results remain buffered while the worker drains the queue and exits.
        executor.worker.join().unwrap();
        let replies: Vec<_> = executor.results.try_iter().collect();
        assert_eq!(replies.len(), CAPACITY);
        assert_eq!(replies[0].result, Ok(Termination::Exited));
        for (i, reply) in replies.iter().enumerate().skip(1) {
            assert_eq!(reply.target, target(10 + i as u32));
            assert_eq!(reply.result, Ok(Termination::Cancelled));
        }
    }
}

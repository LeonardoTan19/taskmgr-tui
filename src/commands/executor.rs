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
    core::{SourceError, Termination},
    sources::{ProcessControl, process_control},
};

use super::{CommandDone, Request, SubmitError, policy::Policy};

const CAPACITY: usize = 8;
const CHANGE_TIMEOUT: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(2);

struct Command {
    epoch: u64,
    request: Request,
    deadline: Instant,
}

fn guarded<T>(
    gate: &Policy,
    epoch: u64,
    deadline: Instant,
    execute: impl FnOnce() -> Result<T, SourceError> + std::panic::UnwindSafe,
) -> Result<T, SourceError> {
    if gate.check().ok() != Some(epoch) {
        return Err(SourceError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(SourceError::Timeout);
    }
    catch_unwind(execute).unwrap_or_else(|_| {
        gate.close();
        tracing::error!("controller panicked; disabling further commands");
        Err(SourceError::Unavailable)
    })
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

    #[cfg(test)]
    pub(crate) fn execute_processes<C: ProcessControl>(
        targets: Vec<crate::core::ProcessTarget>,
        factory: impl Fn() -> C + Send + std::panic::RefUnwindSafe + 'static,
    ) -> CommandDone {
        let executor = Self::spawn(false, factory).unwrap();
        executor.submit(targets).unwrap();
        let done = executor.wait_result();
        executor.stop().unwrap();
        done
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
                for Command {
                    request,
                    deadline,
                    epoch,
                } in queue
                {
                    let started = Instant::now();
                    let done = match request {
                        Request::Change(change) => {
                            let result = guarded(&gate, epoch, deadline, || {
                                crate::sources::apply(&crate::sources::Native, &change, deadline)
                            });
                            CommandDone::Changed(change, result)
                        }
                        Request::Processes(targets) => {
                            let mut results = Vec::with_capacity(targets.len());
                            for target in targets {
                                let result = guarded(&gate, epoch, deadline, || {
                                    factory().terminate(&target, deadline)
                                });
                                let result = match result {
                                    Err(SourceError::Cancelled) => Ok(Termination::Cancelled),
                                    other => other,
                                };
                                results.push((target, result));
                            }
                            CommandDone::Processes(results)
                        }
                    };
                    let elapsed = started.elapsed();
                    match &done {
                        CommandDone::Changed(change, result) => tracing::info!(
                            domain=?change.domain(), ?result, ?elapsed, "change completed"
                        ),
                        CommandDone::Processes(results) => {
                            let (mut exited, mut skipped, mut cancelled, mut failed) = (0, 0, 0, 0);
                            for (_, result) in results {
                                match result {
                                    Ok(Termination::Exited) => exited += 1,
                                    Ok(Termination::Skipped) => skipped += 1,
                                    Ok(Termination::Cancelled) => cancelled += 1,
                                    Err(_) => failed += 1,
                                }
                            }
                            tracing::info!(
                                exited,
                                skipped,
                                cancelled,
                                failed,
                                ?elapsed,
                                "termination completed"
                            );
                        }
                    }
                    if replies.send(done).is_err() {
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

    pub fn set_readonly(&self, value: bool) {
        self.dispatch.policy.set_readonly(value)
    }

    pub fn is_readonly(&self) -> bool {
        self.dispatch.policy.is_readonly()
    }

    pub fn submit(&self, request: impl Into<Request>) -> Result<(), SubmitError> {
        let epoch = self.dispatch.policy.check()?;
        // Reserve one reply slot until try_result consumes it. Shutdown can never
        // block on a full reply queue, even when the UI stops reading immediately.
        let count = self.outstanding.get();
        if count == CAPACITY {
            return Err(SubmitError::Full);
        }
        let request = request.into();
        let timeout = match request {
            Request::Processes(_) => TIMEOUT,
            Request::Change(_) => CHANGE_TIMEOUT,
        };
        let command = Command {
            epoch,
            request,
            deadline: Instant::now() + timeout,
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

    #[cfg(test)]
    fn wait_result(&self) -> CommandDone {
        let result = self.results.recv_timeout(TIMEOUT).unwrap();
        self.outstanding.set(self.outstanding.get() - 1);
        result
    }

    pub fn try_result(&self) -> Option<CommandDone> {
        let result = self.results.try_recv().ok()?;
        self.outstanding.set(self.outstanding.get() - 1);
        Some(result)
    }

    pub fn stop(self) -> io::Result<()> {
        drop(self.dispatch);
        // Closing the policy cancels queued work. Allow the in-flight operation
        // its full budget, then a short grace period to publish all replies.
        let deadline = Instant::now() + CHANGE_TIMEOUT + Duration::from_millis(250);
        for _ in 0..self.outstanding.get() {
            self.results
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|error| match error {
                    std::sync::mpsc::RecvTimeoutError::Timeout => {
                        io::Error::new(io::ErrorKind::TimedOut, "command shutdown timed out")
                    }
                    std::sync::mpsc::RecvTimeoutError::Disconnected => {
                        io::Error::other("command worker exited without a result")
                    }
                })?;
        }
        join_until(self.worker, deadline);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{ProcessKey, ProcessTarget};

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
        assert_eq!(executor.submit(vec![target(2)]), Err(SubmitError::ReadOnly));
        assert_eq!(
            executor.submit(Request::Change(crate::core::Change::Service {
                name: "demo.service".into(),
                start: true
            })),
            Err(SubmitError::ReadOnly)
        );
        assert!(executor.try_result().is_none());
        executor.stop().unwrap();
    }

    #[test]
    fn controller_panic_reports_failure_and_disables_further_writes() {
        let executor =
            Executor::spawn::<MockControl>(false, || panic!("controller fault")).unwrap();
        executor.submit(vec![target(9)]).unwrap();
        let reply = executor.wait_result();
        assert_eq!(reply.results()[0].0, target(9));
        assert_eq!(reply.results()[0].1, Err(SourceError::Unavailable));
        assert_eq!(executor.submit(vec![target(10)]), Err(SubmitError::Closed));
        executor.stop().unwrap();
    }

    #[test]
    fn stop_drains_outstanding_results_and_reports_a_missing_reply() {
        let (begin, _started) = sync_channel(1);
        let executor = Executor::spawn(false, move || MockControl(begin.clone())).unwrap();
        for pid in 1..=CAPACITY {
            executor.submit(vec![target(pid as u32)]).unwrap();
        }
        executor.stop().unwrap();

        let executor = Executor::spawn::<MockControl>(false, || unreachable!()).unwrap();
        // Simulate a worker exiting without its final reply.
        executor.outstanding.set(1);
        assert!(executor.stop().is_err());
    }

    #[test]
    fn shutdown_cancels_pending_work_even_if_results_are_not_polled() {
        let (begin, started) = sync_channel(1);
        let executor = Executor::spawn(false, move || MockControl(begin.clone())).unwrap();
        executor.submit(vec![target(9)]).unwrap();
        executor.submit(vec![target(10)]).unwrap();
        let resume = started.recv_timeout(TIMEOUT).unwrap();
        // Processing 10 means 9 has a buffered result. Consume it to release a slot.
        assert_eq!(executor.try_result().unwrap().results()[0].0, target(9));
        for i in 1..CAPACITY {
            executor.submit(vec![target(10 + i as u32)]).unwrap();
        }
        assert_eq!(executor.submit(vec![target(99)]), Err(SubmitError::Full));
        drop(executor.dispatch);
        resume.send(()).unwrap();

        // Results remain buffered while the worker drains the queue and exits.
        executor.worker.join().unwrap();
        let replies: Vec<_> = executor.results.try_iter().collect();
        assert_eq!(replies.len(), CAPACITY);
        assert_eq!(replies[0].results()[0].1, Ok(Termination::Exited));
        for (i, reply) in replies.iter().enumerate().skip(1) {
            assert_eq!(reply.results()[0].0, target(10 + i as u32));
            assert_eq!(reply.results()[0].1, Ok(Termination::Cancelled));
        }
    }

    #[test]
    fn shutdown_checks_each_member_of_one_batch() {
        let (begin, started) = sync_channel(1);
        let executor = Executor::spawn(false, move || MockControl(begin.clone())).unwrap();
        executor.submit(vec![target(10), target(11)]).unwrap();
        let resume = started.recv_timeout(TIMEOUT).unwrap();
        drop(executor.dispatch);
        resume.send(()).unwrap();
        executor.worker.join().unwrap();
        let done = executor.results.try_recv().unwrap();
        assert_eq!(
            done.results(),
            [
                (target(10), Ok(Termination::Exited)),
                (target(11), Ok(Termination::Cancelled))
            ]
        );
        assert!(executor.results.try_recv().is_err());
    }
    #[test]
    fn readonly_revokes_old_batches_even_if_reenabled() {
        let (begin, started) = sync_channel(1);
        let executor = Executor::spawn(false, move || MockControl(begin.clone())).unwrap();
        executor.submit(vec![target(10), target(11)]).unwrap();
        let resume = started.recv_timeout(TIMEOUT).unwrap();
        executor.submit(vec![target(12)]).unwrap();
        executor.set_readonly(true);
        assert_eq!(
            executor.submit(vec![target(13)]),
            Err(SubmitError::ReadOnly)
        );
        executor.set_readonly(false);
        executor.submit(vec![target(14)]).unwrap();
        resume.send(()).unwrap();
        let results: Vec<_> = (0..3)
            .flat_map(|_| executor.wait_result().results().to_vec())
            .collect();
        assert_eq!(
            results,
            [
                (target(10), Ok(Termination::Exited)),
                (target(11), Ok(Termination::Cancelled)),
                (target(12), Ok(Termination::Cancelled)),
                (target(14), Ok(Termination::Exited))
            ]
        );
        executor.stop().unwrap();
    }
}

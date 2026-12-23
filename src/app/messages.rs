use crate::{
    commands::{CommandDone, Request, SubmitError},
    core::Termination,
    i18n::tr,
};
impl Request {
    pub(super) fn message(&self) -> String {
        match self {
            Self::Processes(targets) => msg!(
                "processes.termination.waiting_for_exit",
                pid = targets.last().expect("confirmed root").key.pid
            ),
            Self::Change(change) => msg!(
                "commands.change.pending",
                action = crate::common::clean_name(&change.label())
            ),
        }
    }
}

pub(super) fn submission_message(message: String, result: Result<(), SubmitError>) -> String {
    match result {
        Ok(()) => message,
        Err(SubmitError::ReadOnly) => tr("commands.readonly").into(),
        Err(SubmitError::Full) => tr("commands.queue_full").into(),
        Err(SubmitError::Closed) => tr("commands.executor_stopped").into(),
    }
}

pub(super) fn result_message(done: CommandDone) -> String {
    let results = match done {
        CommandDone::Processes(results) => results,
        CommandDone::Changed(change, result) => {
            return match result {
                Ok(()) => msg!(
                    "commands.change.done",
                    action = crate::common::clean_name(&change.label())
                ),
                Err(error) => msg!(
                    "commands.change.failed",
                    error = error,
                    action = crate::common::clean_name(&change.label())
                ),
            };
        }
    };
    if results.len() != 1 {
        let (mut exited, mut skipped, mut cancelled, mut failed, mut timeout) = (0, 0, 0, 0, 0);
        for (_, result) in results {
            match result {
                Ok(Termination::Exited) => exited += 1,
                Ok(Termination::Skipped) => skipped += 1,
                Ok(Termination::Cancelled) => cancelled += 1,
                Err(crate::core::SourceError::Timeout) => timeout += 1,
                Err(_) => failed += 1,
            }
        }
        return msg!(
            "processes.termination.summary",
            exited = exited,
            skipped = skipped,
            cancelled = cancelled,
            failed = failed,
            timeout = timeout
        );
    }
    let (target, result) = results[0];
    let pid = target.key.pid;
    match result {
        Ok(Termination::Exited) => msg!("processes.termination.exited", pid = pid),
        Ok(Termination::Skipped) => msg!("processes.termination.skipped", pid = pid),
        Ok(Termination::Cancelled) => msg!("processes.termination.cancelled", pid = pid),
        Err(error) => msg!("processes.termination.failed", pid = pid, error = error),
    }
}

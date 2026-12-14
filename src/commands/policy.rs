use std::sync::atomic::{AtomicBool, Ordering};

use super::SubmitError;

pub(super) struct Policy {
    readonly: bool,
    closed: AtomicBool,
}

impl Policy {
    pub(super) fn new(readonly: bool) -> Self {
        Self {
            readonly,
            closed: AtomicBool::new(false),
        }
    }

    pub(super) fn is_readonly(&self) -> bool {
        self.readonly
    }

    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    // The executor's final check is the start of an in-flight operation.
    pub(super) fn check(&self) -> Result<(), SubmitError> {
        if self.closed.load(Ordering::SeqCst) {
            Err(SubmitError::Closed)
        } else if self.readonly {
            Err(SubmitError::ReadOnly)
        } else {
            Ok(())
        }
    }
}

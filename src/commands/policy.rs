use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

use super::SubmitError;

// Each write-enabled period gets a different even number. A brief switch
// to readonly invalidates old queued targets even if writes resume immediately.
const CLOSED: u64 = u64::MAX;
pub(super) struct Policy(AtomicU64);

impl Policy {
    pub(super) fn new(readonly: bool) -> Self {
        Self(AtomicU64::new(readonly.into()))
    }
    pub(super) fn is_readonly(&self) -> bool {
        self.0.load(SeqCst) & 1 != 0
    }
    pub(super) fn set_readonly(&self, readonly: bool) {
        // Only the UI changes modes. A racing close must always win.
        let n = self.0.load(SeqCst);
        if n != CLOSED && (n & 1 != 0) != readonly {
            let _ = self.0.compare_exchange(n, n + 1, SeqCst, SeqCst);
        }
    }
    pub(super) fn close(&self) {
        self.0.store(CLOSED, SeqCst);
    }
    pub(super) fn check(&self) -> Result<u64, SubmitError> {
        match self.0.load(SeqCst) {
            CLOSED => Err(SubmitError::Closed),
            n if n & 1 != 0 => Err(SubmitError::ReadOnly),
            n => Ok(n),
        }
    }
}

use std::{
    sync::{Arc, RwLock},
    time::{Duration, Instant, SystemTime},
};

use crate::core::{ProcessRow, SourceError};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SampleState {
    #[default]
    Pending,
    Ready,
    Failed(SourceError),
    Stopped,
}

/// A frame owns its handles. Neither rendering nor input processing needs a lock.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub processes: Option<Arc<Vec<ProcessRow>>>,
    pub state: SampleState,
    pub sampled_at: Option<SystemTime>,
    pub sampled_instant: Option<Instant>,
    pub interval: Duration,
}

pub(super) struct Store(RwLock<Snapshot>);

impl Store {
    pub(super) fn new(interval: Duration) -> Self {
        Self(RwLock::new(Snapshot {
            interval,
            ..Snapshot::default()
        }))
    }

    pub(super) fn frame_view(&self) -> Snapshot {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(super) fn publish(&self, sample: Result<Vec<ProcessRow>, SourceError>) {
        match sample {
            Ok(rows) => {
                let data = Arc::new(rows);
                let at = SystemTime::now();
                let instant = Instant::now();
                let mut snapshot = self.0.write().unwrap_or_else(|e| e.into_inner());
                snapshot.sampled_at = Some(at);
                snapshot.sampled_instant = Some(instant);
                snapshot.state = SampleState::Ready;
                let previous = snapshot.processes.replace(data);
                // Releasing many process names may take longer than publishing.
                drop(snapshot);
                drop(previous);
            }
            Err(error) => self.set_state(SampleState::Failed(error)),
        }
    }

    pub(super) fn set_state(&self, state: SampleState) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).state = state;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_success_failure_and_recovery_are_distinct() {
        let store = Store::new(Duration::from_secs(1));
        assert_eq!(store.frame_view().state, SampleState::Pending);
        store.publish(Err(SourceError::Unsupported));
        let unsupported = store.frame_view();
        assert_eq!(
            unsupported.state,
            SampleState::Failed(SourceError::Unsupported)
        );
        assert!(unsupported.processes.is_none());
        assert!(unsupported.sampled_at.is_none());

        store.publish(Ok(vec![]));
        let first = store.frame_view();
        let data = first.processes.as_ref().unwrap();
        assert!(data.is_empty());
        assert!(first.sampled_at.is_some());
        assert!(first.sampled_instant.is_some());

        store.publish(Err(SourceError::Denied));
        let failed = store.frame_view();
        assert_eq!(failed.state, SampleState::Failed(SourceError::Denied));
        assert!(Arc::ptr_eq(data, failed.processes.as_ref().unwrap()));
        assert_eq!(failed.sampled_at, first.sampled_at);
        assert_eq!(failed.sampled_instant, first.sampled_instant);

        store.publish(Ok(vec![]));
        let recovered = store.frame_view();
        assert_eq!(recovered.state, SampleState::Ready);
        assert!(!Arc::ptr_eq(data, recovered.processes.as_ref().unwrap()));
        assert_eq!(first.state, SampleState::Ready);
    }
}

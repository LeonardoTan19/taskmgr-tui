//! Read-only queries over one sample. Missing values never satisfy a comparison.
use crate::collect::DomainView;
#[cfg(not(feature = "query"))]
use crate::core::ProcessRow;
#[cfg(feature = "query")]
pub use crate::{
    collect::Snapshot,
    core::{ProcessKey, ProcessRow},
};
use std::sync::{Arc, Weak};

pub type ProcessSnapshot = DomainView<Vec<ProcessRow>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Field {
    Name,
    User,
    #[default]
    Pid,
    Cpu,
    Memory,
}

#[cfg(feature = "query")]
mod filter;
#[cfg(feature = "query")]
pub use filter::{Filter, Unit};

pub struct Search(String);

impl Search {
    pub(crate) fn new(text: &str) -> Self {
        Self(text.to_lowercase())
    }

    pub(crate) fn matches(&self, row: &ProcessRow) -> bool {
        let filter = &self.0;
        let contains = |text: &str| {
            if text.is_ascii() {
                text.as_bytes()
                    .windows(filter.len())
                    .any(|part| part.eq_ignore_ascii_case(filter.as_bytes()))
            } else {
                text.to_lowercase().contains(filter)
            }
        };
        filter.is_empty()
            || contains(&row.name)
            || (filter.bytes().all(|b| b.is_ascii_digit())
                && row.key.pid.to_string().contains(filter))
            || row.user.as_deref().is_some_and(contains)
    }
}

#[derive(Default, Clone)]
pub(crate) struct Subscriptions(Arc<()>);

/// Keep this guard alive while application metadata is needed.
#[must_use]
pub struct ApplicationSubscription {
    _request: Weak<()>,
}

impl crate::collect::Store {
    pub fn subscribe_applications(&self) -> Option<ApplicationSubscription> {
        cfg!(windows).then(|| self.subscriptions.subscribe())
    }
}

impl Subscriptions {
    fn subscribe(&self) -> ApplicationSubscription {
        ApplicationSubscription {
            _request: Arc::downgrade(&self.0),
        }
    }

    pub(crate) fn applications(&self) -> bool {
        Arc::weak_count(&self.0) > 0
    }
}

#[test]
fn subscriptions_are_independent() {
    let requests = Subscriptions::default();
    let a = requests.subscribe();
    let b = requests.subscribe();
    drop(a);
    assert!(requests.applications());
    drop(b);
    assert!(!requests.applications());
}

#[cfg(feature = "query")]
pub mod endpoints;

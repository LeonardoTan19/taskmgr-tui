//! Read-only queries over one sample. Missing values never satisfy a comparison.
use crate::{DomainView, ProcessRow, Snapshot};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Text,
    Identifier,
    Percent,
    Bytes,
}

impl Field {
    pub fn unit(self) -> Unit {
        match self {
            Self::Name | Self::User => Unit::Text,
            Self::Pid => Unit::Identifier,
            Self::Cpu => Unit::Percent,
            Self::Memory => Unit::Bytes,
        }
    }
}

pub enum Filter {
    Contains(Search),
    CpuAtLeast(f32),
    MemoryAtLeast(u64),
    All(Vec<Self>),
    Any(Vec<Self>),
}

pub struct Search(String);

impl Filter {
    pub fn search(text: &str) -> Self {
        Self::Contains(Search(text.to_lowercase()))
    }

    pub fn matches(&self, row: &ProcessRow) -> bool {
        match self {
            Self::CpuAtLeast(min) => row.cpu_percent.is_some_and(|v| v >= *min),
            Self::MemoryAtLeast(min) => row.memory_bytes >= *min,
            Self::All(parts) => parts.iter().all(|p| p.matches(row)),
            Self::Any(parts) => parts.iter().any(|p| p.matches(row)),
            Self::Contains(Search(filter)) => {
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
    }
}

impl Snapshot {
    pub fn query_processes<'a>(
        &'a self,
        filter: &'a Filter,
    ) -> impl Iterator<Item = &'a ProcessRow> {
        self.processes
            .data
            .iter()
            .flat_map(|rows| rows.iter())
            .filter(|row| filter.matches(row))
    }
}

#[derive(Default, Clone)]
pub(crate) struct Subscriptions(Arc<()>);

/// Keep this guard alive while application metadata is needed.
#[must_use]
pub struct ApplicationSubscription {
    _request: Weak<()>,
}

impl crate::Store {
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

    #[cfg(any(windows, test))]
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

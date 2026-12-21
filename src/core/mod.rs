mod metrics;
pub use metrics::{
    DiskCounters, DiskInfo, DiskKind, DiskLayout, GpuInfo, NetworkCounters, NetworkInfo, SystemInfo,
};
mod process;

pub use process::{
    Application, ProcessKey, ProcessMetrics, ProcessRow, ProcessTarget, Termination,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceError {
    Unavailable,
    Denied,
    Unsupported,
    Io,
    Timeout,
    Changed,
    Cancelled,
}

pub mod process_tree;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    #[default]
    Processes,
    Performance,
    Services,
    Startup,
    Sessions,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Service {
        name: String,
        start: bool,
    },
    Startup {
        id: String,
        enable: bool,
        revision: u64,
    },
}

impl Change {
    pub fn domain(&self) -> Domain {
        match self {
            Self::Service { .. } => Domain::Services,
            Self::Startup { .. } => Domain::Startup,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub status: EntryStatus,
    pub detail: String,
    pub change: Option<Change>,
}

impl Domain {
    pub const ORDER: [Self; 5] = [
        Self::Processes,
        Self::Performance,
        Self::Services,
        Self::Startup,
        Self::Sessions,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    Native(String),
    Enabled,
    Disabled,
    #[cfg(windows)]
    Unknown,
    #[cfg(windows)]
    Active,
    #[cfg(windows)]
    Disconnected,
    #[cfg(windows)]
    Other,
    #[cfg(windows)]
    Running,
    #[cfg(windows)]
    Stopped,
    #[cfg(windows)]
    Paused,
    #[cfg(windows)]
    Starting,
    #[cfg(windows)]
    Stopping,
    #[cfg(windows)]
    Transition,
}
impl From<&str> for EntryStatus {
    fn from(value: &str) -> Self {
        Self::Native(value.to_owned())
    }
}

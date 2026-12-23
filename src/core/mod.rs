mod endpoint;
pub use endpoint::{Endpoint, EndpointRow, Owner, Protocol};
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
    Network,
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
    pub const ORDER: [Self; 6] = [
        Self::Processes,
        Self::Performance,
        Self::Services,
        Self::Startup,
        Self::Sessions,
        Self::Network,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    Native(String),
    Startup(Option<bool>),
    #[allow(dead_code, reason = "Some session sources only report a terminal name")]
    Session(SessionState),
    Service {
        state: ServiceState,
        native: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "Some session sources only report a terminal name")]
pub enum SessionState {
    Active,
    Disconnected,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    Stopped,
    #[allow(dead_code, reason = "Only pausable services report this state")]
    Paused,
    Starting,
    Stopping,
    Transition,
    #[allow(
        dead_code,
        reason = "Some sources only distinguish running and stopped"
    )]
    Failed,
    #[allow(
        dead_code,
        reason = "An active service need not have a running process"
    )]
    Active,
}

impl EntryStatus {
    pub fn native_service(&self) -> Option<&str> {
        match self {
            Self::Service { native, .. } => native.as_deref(),
            _ => None,
        }
    }
}

impl From<&str> for EntryStatus {
    fn from(value: &str) -> Self {
        Self::Native(value.to_owned())
    }
}

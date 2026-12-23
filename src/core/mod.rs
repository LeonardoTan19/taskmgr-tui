mod entry;
pub use entry::{Entry, EntryStatus, ServiceState, SessionState};
mod endpoint;
pub use endpoint::{Endpoint, EndpointRow, Owner, Protocol};
mod metrics;
pub use metrics::{
    DiskCounters, DiskInfo, DiskKind, DiskLayout, GpuInfo, NetworkCounters, NetworkInfo, SystemInfo,
};
mod process;

pub use process::{
    Application, ProcessField, ProcessKey, ProcessMetrics, ProcessRow, ProcessTarget, Termination,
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

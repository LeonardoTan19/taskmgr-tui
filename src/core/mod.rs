mod entry;
pub use entry::{Entry, EntryStatus, ServiceState, SessionState, StartupInfo};
mod endpoint;
pub use endpoint::{Endpoint, EndpointRow, Owner, Protocol};
mod metrics;
pub use metrics::{
    DiskCounters, DiskInfo, DiskKind, DiskLayout, DiskTime, GpuInfo, LinkSpeed, NetworkCounters,
    NetworkInfo, SystemInfo,
};
mod process;

pub use process::{
    Application, ProcessField, ProcessKey, ProcessMetrics, ProcessRow, ProcessTarget, Profile,
    Termination,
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

/// Socket ID -> physical cores -> OS logical processor IDs.
pub type CpuTopology = std::collections::BTreeMap<usize, Vec<Vec<usize>>>;

#[derive(Debug, Clone)]
pub struct MachineInfo {
    pub os: Result<String, SourceError>,
    pub kernel: Result<String, SourceError>,
    pub arch: String,
    pub processor: Result<String, SourceError>,
    pub environment: Result<&'static str, SourceError>,
    pub topology: Result<CpuTopology, SourceError>,
    pub physical: Result<usize, SourceError>,
    pub uptime: Result<u64, SourceError>,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    #[default]
    Processes,
    Performance,
    Services,
    Startup,
    Sessions,
    Network,
    System,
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

/// Used for presentation only. Two successive instances may share a start second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProcessKey {
    pub pid: u32,
    pub start_time: u64,
}

/// Only the platform adapter interprets the opaque instance identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProcessTarget {
    pub key: ProcessKey,
    pub instance: u64,
}

#[derive(Clone, Debug)]
pub struct ProcessRow {
    pub parent: Option<u32>,
    pub key: ProcessKey,
    pub target: Option<ProcessTarget>,
    pub name: String,
    pub user: Option<String>,
    pub cpu_percent: Option<f32>,
    pub metrics: ProcessMetrics,
    pub memory_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Termination {
    Exited,
    Skipped,
    Cancelled,
}

#[derive(Clone, Debug, Default)]
pub struct ProcessMetrics {
    // Recording also supports protected rows that cannot be terminated.
    pub instance: Option<u64>,
    pub exited: bool,
    pub exe: Option<String>,
    pub virtual_memory: u64,
    pub read_bps: Option<u64>,
    pub write_bps: Option<u64>,
}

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
    pub cpu_percent: Option<f32>,
    pub memory_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Termination {
    Exited,
    Skipped,
    Cancelled,
}

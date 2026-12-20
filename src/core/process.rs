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
    pub instance: Option<u64>,
    pub can_terminate: bool,
    pub exited: bool,
    pub name: String,
    pub user: Option<std::sync::Arc<str>>,
    pub cpu_percent: Option<f32>,
    pub metrics: Option<Box<ProcessMetrics>>,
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
    pub application: Option<Application>,
    pub exe: Option<String>,
    pub virtual_memory: u64,
    pub read_bps: Option<u64>,
    pub write_bps: Option<u64>,
}

impl ProcessRow {
    pub fn target(&self) -> Option<ProcessTarget> {
        if self.exited || !self.can_terminate {
            return None;
        }
        Some(ProcessTarget {
            key: self.key,
            instance: self.instance?,
        })
    }
}

/// Only populated for verified instances in the current desktop session.
#[derive(Clone, Debug)]
pub struct Application {
    pub owner_sid: String,
    pub id: Option<String>,
    pub window: bool,
}

mod change;
mod interrupt;
mod performance;
mod process;
mod storage;

#[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
#[cfg_attr(windows, path = "windows/mod.rs")]
mod platform;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::TestProcess;

// Exercise Windows layout parsing on Linux as well.
#[cfg(all(test, target_os = "linux"))]
#[path = "windows/storage.rs"]
mod windows_storage;

#[cfg(all(test, target_os = "linux"))]
#[path = "windows/link.rs"]
mod windows_link;

#[cfg(all(test, target_os = "linux"))]
#[path = "windows/startup/tasks.rs"]
mod windows_tasks;

#[cfg(all(test, target_os = "linux"))]
#[path = "windows/startup/approval.rs"]
mod windows_approval;

pub use change::apply;
pub(crate) use process::Inspector;

pub(crate) fn verifier() -> impl Fn(ProcessTarget) -> bool {
    let ids = platform::process::Identities::before_refresh();
    move |target| ids.instance(target.key) == Some(target.instance)
}

pub(crate) fn verified(target: ProcessTarget) -> bool {
    verifier()(target)
}
pub use interrupt::interrupt;
pub(crate) use performance::machine_info;
pub use performance::{
    DiskSource, GpuSource, NetworkSource, SystemSource, disk_source, gpu_source, network_source,
    system_source,
};
pub use platform::config_path;
pub(crate) use platform::endpoints;
pub(crate) use platform::process::disk_reader;
pub(crate) use platform::traffic;

use platform::{service, startup};

use crate::core::{Change, Entry, ProcessRow, ProcessTarget, SourceError, Termination};
use std::time::Instant;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TcpCounters {
    pub sockets: std::collections::HashMap<traffic::SocketId, [u64; 2]>,
    // Only a batch covering multiple processes can detect shared ownership.
    pub shared: bool,
}

#[derive(Clone, Copy, Default)]
pub enum ProcessDemand {
    #[default]
    List,
    #[cfg(test)]
    Discover,
    #[cfg(test)]
    Details { pid: u32, instance: Option<u64> },
}

impl ProcessDemand {
    fn is_discovery(self) -> bool {
        match self {
            #[cfg(test)]
            Self::Discover => true,
            _ => false,
        }
    }
}

pub trait ProcessSource {
    fn applications(&mut self, _enabled: bool) {}
    fn sample(&mut self, demand: ProcessDemand) -> Result<Vec<ProcessRow>, SourceError>;
}

pub trait ProcessControl {
    fn terminate(
        &mut self,
        target: &ProcessTarget,
        deadline: Instant,
    ) -> Result<Termination, SourceError>;
}

pub fn process_source() -> impl ProcessSource {
    platform::process::Sampler::default()
}

pub fn process_control() -> impl ProcessControl {
    Control
}

struct Control;

fn can_target(pid: u32) -> bool {
    pid > 1 && pid != std::process::id()
}

impl ProcessControl for Control {
    fn terminate(
        &mut self,
        target: &ProcessTarget,
        deadline: Instant,
    ) -> Result<Termination, SourceError> {
        if !can_target(target.key.pid) {
            return Err(SourceError::Denied);
        }
        if Instant::now() >= deadline {
            return Err(SourceError::Timeout);
        }
        platform::process::terminate(target, deadline)
    }
}

// A nonzero sub-millisecond remainder should still allow one wait.
fn remaining_ms(deadline: Instant) -> Result<u32, SourceError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(SourceError::Timeout);
    }
    Ok(remaining.as_millis().clamp(1, i32::MAX as u128) as u32)
}

type Entries = Result<Vec<Entry>, SourceError>;
pub trait ServiceSource {
    fn services(&self) -> Entries;
    fn set_service(&self, name: &str, start: bool, deadline: Instant) -> Result<(), SourceError>;
}

pub trait StartupSource {
    fn startup(&self) -> Entries;
    fn writable_startup(&self, _id: &str, _deadline: Instant) -> Entries {
        self.startup()
    }
    fn set_startup(
        &self,
        id: &str,
        enable: bool,
        revision: u64,
        deadline: Instant,
    ) -> Result<(), SourceError>;
}

pub struct Native;
impl ServiceSource for Native {
    fn services(&self) -> Entries {
        service::services()
    }
    fn set_service(&self, name: &str, start: bool, deadline: Instant) -> Result<(), SourceError> {
        service::set(name, start, deadline)
    }
}
impl StartupSource for Native {
    fn startup(&self) -> Entries {
        startup::startup()
    }
    fn writable_startup(&self, id: &str, deadline: Instant) -> Entries {
        startup::writable(id, deadline)
    }
    fn set_startup(
        &self,
        id: &str,
        enable: bool,
        revision: u64,
        deadline: Instant,
    ) -> Result<(), SourceError> {
        startup::set(id, enable, revision, deadline)
    }
}

fn io_error(error: std::io::Error) -> SourceError {
    use std::io::ErrorKind::*;
    match error.kind() {
        PermissionDenied => SourceError::Denied,
        NotFound => SourceError::Unavailable,
        TimedOut => SourceError::Timeout,
        _ => SourceError::Io,
    }
}

fn revision(value: impl std::hash::Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

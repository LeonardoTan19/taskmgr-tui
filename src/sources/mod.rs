mod interrupt;
pub use interrupt::interrupt;
mod change;
#[cfg_attr(windows, path = "windows/endpoints.rs")]
#[cfg_attr(target_os = "linux", path = "linux/endpoints.rs")]
pub(crate) mod endpoints;
pub use change::apply;
#[cfg(test)]
mod tests;

use crate::core::{Change, Entry, ProcessRow, ProcessTarget, SourceError, Termination};
use std::time::Instant;

#[cfg(target_os = "linux")]
#[path = "linux/process.rs"]
mod native;
#[cfg(windows)]
#[path = "windows/process.rs"]
mod native;
#[path = "sysinfo/process.rs"]
mod process;

#[derive(Clone, Copy, Default)]
pub enum ProcessDemand {
    #[default]
    List,
    Discover,
    Details {
        pid: u32,
        instance: Option<u64>,
    },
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
    process::Sampler::default()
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
        native::terminate(target, deadline)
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

#[path = "sysinfo/performance.rs"]
mod performance;
#[cfg(target_os = "linux")]
#[path = "linux/storage.rs"]
mod storage;
#[cfg(any(windows, test))]
#[path = "windows/storage.rs"]
mod windows_storage;
pub use performance::{
    DiskSource, GpuSource, NetworkSource, SystemSource, disk_source, gpu_source, network_source,
    system_source,
};

pub fn config_path() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    let dir = std::env::home_dir()?.join(".config");
    #[cfg(windows)]
    let dir = std::path::PathBuf::from(std::env::var_os("APPDATA")?);
    Some(dir.join("taskmgr-tui").join("config.toml"))
}

#[cfg_attr(windows, path = "windows/service.rs")]
#[cfg_attr(target_os = "linux", path = "linux/service.rs")]
mod service;
#[cfg_attr(windows, path = "windows/session.rs")]
#[cfg_attr(target_os = "linux", path = "linux/session.rs")]
mod session;
#[cfg_attr(windows, path = "windows/startup.rs")]
#[cfg_attr(target_os = "linux", path = "linux/startup.rs")]
mod startup;

type Entries = Result<Vec<Entry>, SourceError>;
pub trait ServiceSource {
    fn services(&self) -> Entries;
    fn set_service(&self, name: &str, start: bool, deadline: Instant) -> Result<(), SourceError>;
}

pub trait StartupSource {
    fn startup(&self) -> Entries;
    fn set_startup(&self, id: &str, enable: bool, revision: u64) -> Result<(), SourceError>;
}

pub trait SessionSource {
    fn sessions(&self) -> Entries;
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
impl SessionSource for Native {
    fn sessions(&self) -> Entries {
        session::sessions()
    }
}
impl StartupSource for Native {
    fn startup(&self) -> Entries {
        startup::startup()
    }
    fn set_startup(&self, id: &str, enable: bool, revision: u64) -> Result<(), SourceError> {
        startup::set(id, enable, revision)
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

#[cfg(windows)]
fn win_error(error: windows::core::Error) -> SourceError {
    use windows::Win32::Foundation::*;
    match error.code() {
        E_ACCESSDENIED => SourceError::Denied,
        c if c == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => SourceError::Changed,
        c if c == ERROR_SERVICE_REQUEST_TIMEOUT.to_hresult() => SourceError::Timeout,
        _ => SourceError::Io,
    }
}

use crate::core::{ProcessRow, ProcessTarget, SourceError, Termination};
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
    #[cfg(windows)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::{Child, Command, Stdio},
        thread,
        time::Duration,
    };

    #[test]
    fn self_is_visible_but_never_a_target() {
        let mut source = process_source();
        let rows = source.sample(ProcessDemand::List).unwrap();
        assert!(rows.windows(2).all(|w| w[0].key.pid < w[1].key.pid));
        assert!(rows.iter().all(|row| row.cpu_percent.is_none()));
        let me = rows
            .iter()
            .find(|row| row.key.pid == std::process::id())
            .unwrap();
        assert!(me.target().is_none());
        assert!(me.user.as_ref().is_some_and(|user| !user.is_empty()));
        thread::sleep(Duration::from_millis(250));
        let cpu = (0..5)
            .find_map(|attempt| {
                if attempt > 0 {
                    thread::sleep(Duration::from_millis(250));
                }
                let next = source
                    .sample(ProcessDemand::List)
                    .unwrap()
                    .into_iter()
                    .find(|row| row.key == me.key)?;
                assert!(std::sync::Arc::ptr_eq(
                    me.user.as_ref().unwrap(),
                    next.user.as_ref().unwrap()
                ));
                next.cpu_percent
            })
            .expect("cpu is reported after warm-up samples");
        assert!((0.0..=100.0).contains(&cpu));
        assert!(!can_target(me.key.pid));
        assert!(!can_target(0));
        assert!(!can_target(1));
    }

    #[test]
    fn extended_metrics_follow_the_verified_instance_only() {
        let mut source = process_source();
        let pid = std::process::id();
        let deadline = Instant::now() + Duration::from_secs(4);
        let instance = loop {
            let rows = source.sample(ProcessDemand::List).unwrap();
            assert!(rows.iter().all(|row| row.metrics.is_none()));
            if let Some(id) = rows
                .iter()
                .find(|r| r.key.pid == pid)
                .and_then(|r| r.instance)
            {
                break id;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(100));
        };
        let demand = ProcessDemand::Details {
            pid,
            instance: Some(instance),
        };
        let rows = source.sample(demand).unwrap();
        let mut extended = rows.iter().filter(|r| r.metrics.is_some());
        let row = extended.next().unwrap();
        assert!(extended.next().is_none());
        assert_eq!(row.key.pid, pid);
        assert!(row.target().is_none());
        assert_eq!(row.metrics.as_ref().unwrap().read_bps, None);
        let stale = ProcessDemand::Details {
            pid,
            instance: Some(instance ^ 1),
        };
        for mode in [stale, ProcessDemand::List] {
            assert!(
                source
                    .sample(mode)
                    .unwrap()
                    .iter()
                    .all(|r| r.metrics.is_none())
            );
        }
    }

    #[test]
    fn stale_or_expired_targets_do_not_terminate_our_child() {
        // Run only this test in a fresh process, so the test needs no platform
        // utilities and never targets anything except its own direct child.
        const CHILD: &str = "TASKMGR_PROCESS_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            thread::sleep(Duration::from_secs(15));
            return;
        }
        struct Guard(Child);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut child = Guard(
            Command::new(std::env::current_exe().unwrap())
                .arg("stale_or_expired_targets_do_not_terminate_our_child")
                .env(CHILD, "1")
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let pid = child.0.id();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut source = process_source();
        let target = loop {
            let rows = source.sample(ProcessDemand::List).unwrap();
            if let Some(target) = rows
                .iter()
                .find(|r| r.key.pid == pid)
                .and_then(|r| r.target())
            {
                break target;
            }
            assert!(
                Instant::now() < deadline,
                "could not identify the test child"
            );
            thread::sleep(Duration::from_millis(250));
        };
        let mut control = process_control();
        let stale = ProcessTarget {
            instance: target.instance ^ 1,
            ..target
        };
        assert_eq!(
            control.terminate(&target, Instant::now()),
            Err(SourceError::Timeout)
        );
        assert_eq!(
            control.terminate(&stale, deadline),
            Ok(Termination::Skipped)
        );
        assert!(child.0.try_wait().unwrap().is_none());
        assert_eq!(
            control.terminate(&target, deadline),
            Ok(Termination::Exited)
        );
        assert!(!child.0.wait().unwrap().success());
    }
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

use crate::core::{Change, Entry};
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

pub fn apply(
    source: &(impl ServiceSource + StartupSource),
    change: &Change,
    deadline: Instant,
) -> Result<(), SourceError> {
    remaining_ms(deadline)?;
    match change {
        Change::Service { name, start } => source.set_service(name, *start, deadline),
        Change::Startup {
            id,
            enable,
            revision,
        } => {
            if !source
                .startup()?
                .iter()
                .any(|row| row.change.as_ref() == Some(change))
            {
                return Err(SourceError::Changed);
            }
            remaining_ms(deadline)?;
            source.set_startup(id, *enable, *revision)?;
            let verified = source.startup()?.into_iter().any(|row| match row.change {
                Some(Change::Startup {
                    id: key,
                    enable: next,
                    ..
                }) => key == *id && next != *enable,
                _ => false,
            });
            if verified {
                Ok(())
            } else {
                Err(SourceError::Changed)
            }
        }
    }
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

#[cfg(test)]
mod change_tests {
    use super::*;
    use std::{cell::Cell, time::Duration};

    #[derive(Default)]
    struct Fake {
        writes: Cell<usize>,
        ignore: bool,
    }
    impl StartupSource for Fake {
        fn startup(&self) -> Entries {
            Ok(vec![Entry {
                name: "demo".into(),
                status: "".into(),
                detail: String::new(),
                change: Some(Change::Startup {
                    id: "demo".into(),
                    enable: self.ignore || self.writes.get() == 0,
                    revision: 1,
                }),
            }])
        }
        fn set_startup(&self, _: &str, _: bool, _: u64) -> Result<(), SourceError> {
            self.writes.set(self.writes.get() + 1);
            Ok(())
        }
    }
    impl ServiceSource for Fake {
        fn services(&self) -> Entries {
            unreachable!()
        }
        fn set_service(&self, _: &str, _: bool, _: Instant) -> Result<(), SourceError> {
            Err(SourceError::Denied)
        }
    }
    #[test]
    fn expired_changed_denied_and_unconfirmed_are_distinct() {
        let mut fake = Fake::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        let change = |revision| Change::Startup {
            id: "demo".into(),
            enable: true,
            revision,
        };
        assert_eq!(
            apply(&fake, &change(1), Instant::now()),
            Err(SourceError::Timeout)
        );
        assert_eq!(
            apply(&fake, &change(2), deadline),
            Err(SourceError::Changed)
        );
        assert_eq!(fake.writes.get(), 0);
        fake.ignore = true;
        assert_eq!(
            apply(&fake, &change(1), deadline),
            Err(SourceError::Changed)
        );
        fake.ignore = false;
        fake.writes.set(0);
        assert_eq!(apply(&fake, &change(1), deadline), Ok(()));
        assert_eq!(
            apply(
                &fake,
                &Change::Service {
                    name: "demo".into(),
                    start: false
                },
                deadline
            ),
            Err(SourceError::Denied)
        );
    }
}

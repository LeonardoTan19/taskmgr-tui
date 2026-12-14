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

pub trait ProcessSource {
    fn sample(&mut self) -> Result<Vec<ProcessRow>, SourceError>;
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

pub fn termination_description() -> &'static str {
    native::TERMINATION_DESCRIPTION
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
        let rows = source.sample().unwrap();
        assert!(rows.windows(2).all(|w| w[0].key.pid < w[1].key.pid));
        assert!(rows.iter().all(|row| row.cpu_percent.is_none()));
        let me = rows
            .iter()
            .find(|row| row.key.pid == std::process::id())
            .unwrap();
        assert!(me.target.is_none());
        thread::sleep(Duration::from_millis(250));
        let cpu = source
            .sample()
            .unwrap()
            .into_iter()
            .find(|row| row.key == me.key)
            .unwrap()
            .cpu_percent
            .unwrap();
        assert!((0.0..=100.0).contains(&cpu));
        assert!(!can_target(me.key.pid));
        assert!(!can_target(0));
        assert!(!can_target(1));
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
            let rows = source.sample().unwrap();
            if let Some(target) = rows
                .iter()
                .find(|r| r.key.pid == pid)
                .and_then(|r| r.target)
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

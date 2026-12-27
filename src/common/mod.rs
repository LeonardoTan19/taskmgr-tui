mod local_time;
mod locales;

pub use local_time::local_time;
pub use locales::{DEFAULT_LOCALE, LANGUAGE_CHOICES, LOCALES};

use std::{
    borrow::Cow,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// A blocked OS read must not prevent the UI from restoring the terminal.
pub fn join_until(handle: JoinHandle<()>, deadline: Instant) {
    while !handle.is_finished() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        thread::sleep(remaining.min(Duration::from_millis(5)));
    }
    let _ = handle.join();
}

/// Keep system-provided text confined to one visible field, including in dialogs.
pub fn clean_name(name: &str) -> Cow<'_, str> {
    let unsafe_char = |ch: char| {
        ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    if name.contains(unsafe_char) {
        Cow::Owned(name.replace(unsafe_char, "�"))
    } else {
        Cow::Borrowed(name)
    }
}

pub(crate) fn bytes_per_second(delta: u128, elapsed: Duration) -> Option<u64> {
    delta
        .checked_mul(1_000_000_000)?
        .checked_div(elapsed.as_nanos())?
        .try_into()
        .ok()
}

#[test]
fn byte_rates_check_time_and_overflow() {
    assert_eq!(bytes_per_second(3, Duration::from_millis(500)), Some(6));
    assert_eq!(bytes_per_second(0, Duration::from_secs(1)), Some(0));
    assert_eq!(bytes_per_second(1, Duration::ZERO), None);
    assert_eq!(bytes_per_second(u128::MAX, Duration::from_secs(1)), None);
    assert_eq!(
        bytes_per_second(u64::MAX.into(), Duration::from_nanos(1)),
        None
    );
}

pub fn bytes(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if value < 1024. {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    unreachable!("all u64 byte counts fit into EiB")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interval {
    Periodic(Duration),
    Foreground(Duration),
    OnDemand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sampling {
    System,
    Processes,
    Disks,
    Networks,
    Gpus,
    Services,
    Startup,
    Sessions,
    Endpoints,
    Traffic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Intervals {
    pub system: Duration,
    pub processes: Duration,
    pub disks: Duration,
    pub networks: Duration,
    pub gpus: Duration,
    pub services: Interval,
    pub startup: Interval,
    pub sessions: Interval,
}

impl Intervals {
    pub fn get(self, kind: Sampling) -> Interval {
        use Interval::Periodic;
        match kind {
            Sampling::System => Periodic(self.system),
            Sampling::Processes => Periodic(self.processes),
            Sampling::Disks => Periodic(self.disks),
            Sampling::Networks | Sampling::Endpoints | Sampling::Traffic => Periodic(self.networks),
            Sampling::Gpus => Periodic(self.gpus),
            Sampling::Services => self.services,
            Sampling::Startup => self.startup,
            Sampling::Sessions => self.sessions,
        }
    }
}

/// Per-user application data, separate from configuration and logs.
pub fn data_dir() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    #[cfg(windows)]
    let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os = "linux")]
    let root = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|p| p.join(".local/share")));
    Some(root?.join("taskmgr-tui"))
}

/// Never truncate existing data or expose new files to other users on Unix.
pub fn private_file_options() -> std::fs::OpenOptions {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

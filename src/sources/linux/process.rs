use crate::core::{ProcessKey, ProcessRow, ProcessTarget, SourceError, Termination};
use crate::sources::{
    ProcessDemand, ProcessSource,
    process::{History, refresh_kind},
    remaining_ms,
};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::{fs, io, time::Instant};
use sysinfo::{CpuRefreshKind, ProcessesToUpdate, System};

#[derive(Default)]
pub(in crate::sources) struct Sampler {
    system: Option<System>,
    history: History,
}

impl ProcessSource for Sampler {
    fn sample(&mut self, demand: ProcessDemand) -> Result<Vec<ProcessRow>, SourceError> {
        // Retry initialization after transient failures on the sampling thread.
        if self.system.is_none() {
            let mut system = System::new().map_err(|_| SourceError::Unavailable)?;
            system.refresh_cpu_list(CpuRefreshKind::nothing());
            self.system = Some(system);
        }

        self.history.refresh_users();
        let identities = Identities::before_refresh();
        let discover = matches!(demand, ProcessDemand::Discover);
        let system = self.system.as_mut().ok_or(SourceError::Unavailable)?;
        let count = system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            refresh_kind(discover),
        );
        // A successful local enumeration must include at least this process.
        if count == 0 || system.processes().is_empty() {
            self.history.clear();
            return Err(SourceError::Unavailable);
        }

        let mut batch = self.history.batch(demand, system.cpus().len());
        let mut rows = Vec::with_capacity(count);
        for p in system.processes().values() {
            rows.push(batch.row(p, |key| identities.instance(key)));
        }
        if discover {
            // Release the executable paths cached during the one-off name search.
            self.system = None;
        }
        batch.finish(&mut rows);
        Ok(rows)
    }
}

pub(in crate::sources) struct Identities {
    cutoff: Option<u64>,
}

impl Identities {
    pub fn before_refresh() -> Self {
        // PID-based syscalls and /proc must refer to the same namespace.
        let matching_pid = fs::read_link("/proc/self")
            .is_ok_and(|pid| pid.to_str().and_then(|s| s.parse().ok()) == Some(std::process::id()));
        let cutoff = if matching_pid { boot_ticks() } else { None };
        Self { cutoff }
    }

    pub fn instance(&self, key: ProcessKey) -> Option<u64> {
        let cutoff = self.cutoff?;
        let ticks = read_ticks(key.pid).ok()?;
        // Only publish identities which predate the sysinfo scan. This also
        // excludes same-tick PID reuse until that tick has elapsed.
        (ticks < cutoff).then_some(ticks)
    }
}

fn boot_ticks() -> Option<u64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: sysconf takes a constant and ts is writable for clock_gettime.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if hz <= 0 || unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) } != 0 {
        return None;
    }
    Some(ts.tv_sec as u64 * hz as u64 + ts.tv_nsec as u64 * hz as u64 / 1_000_000_000)
}

pub(crate) fn disk_reader() -> impl Fn(u32) -> Result<[u64; 2], SourceError> {
    |pid| {
        let io = fs::read_to_string(format!("/proc/{pid}/io")).map_err(crate::sources::io_error)?;
        let counter = |key: &str| {
            io.lines()
                .find_map(|line| line.strip_prefix(key))?
                .trim()
                .parse::<u64>()
                .ok()
        };
        Ok([
            counter("read_bytes:").ok_or(SourceError::Io)?,
            counter("write_bytes:").ok_or(SourceError::Io)?,
        ])
    }
}

fn read_ticks(pid: u32) -> io::Result<u64> {
    let bytes = fs::read(format!("/proc/{pid}/stat"))?;
    parse_ticks(&bytes).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn parse_ticks(stat: &[u8]) -> Option<u64> {
    // comm (field 2) can contain spaces, ')' and invalid UTF-8. Field 22
    // is the raw start time measured in ticks since boot.
    let end = stat.iter().rposition(|&b| b == b')')?;
    std::str::from_utf8(&stat[end + 1..])
        .ok()?
        .split_ascii_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

fn failure(error: io::Error) -> Result<Termination, SourceError> {
    match error.raw_os_error() {
        Some(libc::ESRCH | libc::ENOENT) => Ok(Termination::Skipped),
        Some(libc::EPERM | libc::EACCES) => Err(SourceError::Denied),
        Some(libc::ENOSYS) => Err(SourceError::Unsupported),
        _ => Err(SourceError::Io),
    }
}

pub(in crate::sources) fn terminate(
    target: &ProcessTarget,
    deadline: Instant,
) -> Result<Termination, SourceError> {
    let pid = target.key.pid;
    // SAFETY: pidfd_open takes a PID and zero flags. The returned descriptor
    // is owned by this function and closed on every path.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0u32) };
    if fd < 0 {
        return failure(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    // Open first. If the PID is recycled after this check the descriptor
    // still names only the original process.
    match read_ticks(pid) {
        Ok(ticks) if ticks != target.instance => return Ok(Termination::Skipped),
        Err(e) => return failure(e),
        _ => {}
    }
    remaining_ms(deadline)?;
    // SAFETY: fd stays open; null asks the kernel to construct siginfo.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            libc::SIGTERM,
            std::ptr::null::<libc::siginfo_t>(),
            0u32,
        )
    };
    if sent < 0 {
        return failure(io::Error::last_os_error());
    }

    let mut poll = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        let timeout = remaining_ms(deadline)?;
        // SAFETY: poll points to one initialized pollfd with a live fd.
        let result = unsafe { libc::poll(&mut poll, 1, timeout as i32) };
        if result > 0 {
            return if poll.revents & (libc::POLLIN | libc::POLLHUP) != 0 {
                Ok(Termination::Exited)
            } else {
                Err(SourceError::Io)
            };
        }
        if result < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return Err(SourceError::Io);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_raw_ticks_after_arbitrary_comm() {
        let stat =
            b"7 (foo \xff) bar)) R 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 89765432 23";
        assert_eq!(parse_ticks(stat), Some(89765432));
        assert_eq!(parse_ticks(b"7 (truncated) S"), None);
    }
}

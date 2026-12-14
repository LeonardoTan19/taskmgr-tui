use super::remaining_ms;
use crate::core::{ProcessKey, ProcessTarget, SourceError, Termination};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Instant, SystemTime};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, FILETIME, GetLastError,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

pub(super) const TERMINATION_DESCRIPTION: &str = "强制终止";

pub(super) struct Identities {
    cutoff: u64,
}

impl Identities {
    pub fn before_refresh() -> Self {
        let cutoff = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        Self { cutoff }
    }

    pub fn instance(&self, key: ProcessKey) -> Option<u64> {
        // A process without a sysinfo handle has a zero start time. Also
        // defer newly created processes until the next full second.
        if key.start_time == 0 || key.start_time >= self.cutoff {
            return None;
        }
        let handle = open(key.pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
        let instance = creation_time(&handle).ok()?;
        let unix_seconds = (instance / 10_000_000).checked_sub(11_644_473_600)?;
        (unix_seconds == key.start_time).then_some(instance)
    }
}

fn open(pid: u32, access: u32) -> Result<OwnedHandle, u32> {
    // SAFETY: OpenProcess returns a new handle or null. OwnedHandle takes
    // ownership exactly once and closes it on all paths.
    unsafe {
        let handle = OpenProcess(access, 0, pid);
        if handle.is_null() {
            Err(GetLastError())
        } else {
            Ok(OwnedHandle::from_raw_handle(handle))
        }
    }
}

fn creation_time(handle: &OwnedHandle) -> Result<u64, SourceError> {
    let mut created = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: handle stays open; all four output pointers are distinct.
    let result = unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut created,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if result == 0 {
        return Err(last_error());
    }
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

fn last_error() -> SourceError {
    // SAFETY: GetLastError reads the calling thread's last Win32 error.
    match unsafe { GetLastError() } {
        ERROR_ACCESS_DENIED => SourceError::Denied,
        ERROR_NOT_SUPPORTED => SourceError::Unsupported,
        _ => SourceError::Io,
    }
}

pub(super) fn terminate(
    target: &ProcessTarget,
    deadline: Instant,
) -> Result<Termination, SourceError> {
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
    let handle = match open(target.key.pid, access) {
        Ok(handle) => handle,
        Err(ERROR_INVALID_PARAMETER) => return Ok(Termination::Skipped),
        Err(ERROR_ACCESS_DENIED) => return Err(SourceError::Denied),
        Err(ERROR_NOT_SUPPORTED) => return Err(SourceError::Unsupported),
        Err(_) => return Err(SourceError::Io),
    };
    if creation_time(&handle)? != target.instance {
        return Ok(Termination::Skipped);
    }

    // SAFETY: the same live handle, with query, synchronize and termination
    // rights, is used to check identity, request termination and wait.
    unsafe {
        let raw = handle.as_raw_handle();
        match WaitForSingleObject(raw, 0) {
            WAIT_OBJECT_0 => return Ok(Termination::Skipped),
            WAIT_TIMEOUT => {}
            _ => return Err(last_error()),
        }
        remaining_ms(deadline)?;
        if TerminateProcess(raw, 1) == 0 {
            return Err(last_error());
        }
        match WaitForSingleObject(raw, remaining_ms(deadline)?) {
            WAIT_OBJECT_0 => Ok(Termination::Exited),
            WAIT_TIMEOUT => Err(SourceError::Timeout),
            _ => Err(last_error()),
        }
    }
}

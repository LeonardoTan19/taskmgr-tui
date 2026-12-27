use crate::core::{ProcessKey, ProcessRow, ProcessTarget, SourceError, Termination};
use crate::sources::{
    ProcessDemand, ProcessSource,
    process::{History, refresh_kind},
    remaining_ms,
};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Instant, SystemTime};
use sysinfo::{CpuRefreshKind, ProcessesToUpdate, System};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, FILETIME, GetLastError,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

#[derive(Default)]
pub(in crate::sources) struct Sampler {
    system: Option<System>,
    history: History,
    applications: bool,
}

impl ProcessSource for Sampler {
    fn applications(&mut self, enabled: bool) {
        self.applications = enabled;
    }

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
        let desktop = self.applications.then(Desktop::capture).flatten();
        let mut batch = self.history.batch(demand, system.cpus().len());
        let mut rows = Vec::with_capacity(count);
        for p in system.processes().values() {
            let mut row = batch.row(p, |key| identities.instance(key));
            if let (Some(desktop), Some(instance), Some(uid)) =
                (&desktop, row.instance, p.user_id())
                && let Some(app) = desktop.application(row.key.pid, instance, uid.to_string())
            {
                row.metrics.get_or_insert_with(Default::default).application = Some(app);
            }

            rows.push(row);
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

// Generic process I/O also includes sockets and devices. Only publish disk
// counters from the full process snapshot when the OS grants access.
pub(crate) fn disk_reader() -> impl Fn(u32) -> Result<[u64; 2], SourceError> {
    let rows = disk_snapshot();
    move |pid| {
        rows.as_ref()
            .map_err(|e| *e)?
            .get(&pid)
            .copied()
            .ok_or(SourceError::Unavailable)
    }
}

fn disk_snapshot() -> Result<std::collections::HashMap<u32, [u64; 2]>, SourceError> {
    use ntapi::ntexapi::{NtQuerySystemInformation, SystemFullProcessInformation};
    use windows_sys::Win32::Foundation::{STATUS_ACCESS_DENIED, STATUS_PRIVILEGE_NOT_HELD};
    let mut buf = Vec::<u64>::new();
    for _ in 0..5 {
        let mut used = 0;
        let bytes = u32::try_from(buf.len() * 8).map_err(|_| SourceError::Io)?;
        let ptr = if bytes == 0 {
            std::ptr::null_mut()
        } else {
            buf.as_mut_ptr().cast()
        };
        // SAFETY: null on the size query, then an aligned writable buffer of bytes length.
        let status = unsafe {
            NtQuerySystemInformation(SystemFullProcessInformation, ptr, bytes, &mut used)
        };
        if status as u32 == 0xc0000004 && used > bytes && used <= 128 * 1024 * 1024 {
            buf.resize((used as usize).div_ceil(8) + 8192, 0);
            continue;
        }
        if matches!(status, STATUS_ACCESS_DENIED | STATUS_PRIVILEGE_NOT_HELD) {
            return Err(SourceError::Denied);
        }
        if status != 0 || used > bytes {
            return Err(SourceError::Unavailable);
        }
        // SAFETY: used is bounded by the initialized allocation. Only read bytes.
        let data = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), used as usize) };
        return parse_disks(data).ok_or(SourceError::Io);
    }
    Err(SourceError::Unavailable)
}

fn parse_disks(mut data: &[u8]) -> Option<std::collections::HashMap<u32, [u64; 2]>> {
    use ntapi::ntexapi::{
        PROCESS_DISK_COUNTERS as Disk, SYSTEM_EXTENDED_THREAD_INFORMATION as Thread,
        SYSTEM_PROCESS_INFORMATION as Process, SYSTEM_PROCESS_INFORMATION_EXTENSION as Extension,
    };
    use std::mem::offset_of;
    let mut rows = std::collections::HashMap::new();
    loop {
        let next = u32::from_ne_bytes(data.get(..4)?.try_into().ok()?) as usize;
        let row = if next == 0 { data } else { data.get(..next)? };
        let word = |at| {
            Some(u32::from_ne_bytes(
                row.get(at..)?.get(..4)?.try_into().ok()?,
            ))
        };
        let pid = word(offset_of!(Process, UniqueProcessId))?;
        let threads = word(offset_of!(Process, NumberOfThreads))? as usize;
        let extension =
            offset_of!(Process, Threads).checked_add(threads.checked_mul(size_of::<Thread>())?)?;
        let counters = row
            .get(extension..)?
            .get(offset_of!(Extension, DiskCounters)..)?;
        let value = |at| {
            Some(u64::from_ne_bytes(
                counters.get(at..)?.get(..8)?.try_into().ok()?,
            ))
        };
        rows.insert(
            pid,
            [
                value(offset_of!(Disk, BytesRead))?,
                value(offset_of!(Disk, BytesWritten))?,
            ],
        );
        if next == 0 {
            return Some(rows);
        }
        data = data.get(next..)?;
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

pub(in crate::sources) fn terminate(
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

use std::collections::HashSet;
use windows_sys::Win32::{
    Foundation::{APPMODEL_ERROR_NO_APPLICATION, APPMODEL_ERROR_NO_PACKAGE, HWND, LPARAM},
    Storage::Packaging::Appx::GetApplicationUserModelId,
    System::RemoteDesktop::ProcessIdToSessionId,
    UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
    },
};

struct Desktop {
    session: u32,
    windows: HashSet<u32>,
}

fn session(pid: u32) -> Option<u32> {
    let mut id = 0;
    // SAFETY: the output pointer is valid for the duration of the call.
    (unsafe { ProcessIdToSessionId(pid, &mut id) } != 0).then_some(id)
}

impl Desktop {
    pub fn capture() -> Option<Self> {
        unsafe extern "system" fn visit(hwnd: HWND, context: LPARAM) -> i32 {
            // SAFETY: EnumWindows runs synchronously. Only this callback
            // accesses the set while enumeration is in progress.
            unsafe {
                if IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
                    let mut pid = 0;
                    if GetWindowThreadProcessId(hwnd, &mut pid) != 0 {
                        (*(context as *mut HashSet<u32>)).insert(pid);
                    }
                }
            }
            1
        }
        let session = session(std::process::id())?;
        let mut windows = HashSet::new();
        // SAFETY: windows outlives the synchronous callbacks above.
        (unsafe { EnumWindows(Some(visit), (&raw mut windows) as LPARAM) } != 0)
            .then_some(Self { session, windows })
    }

    pub fn application(
        &self,
        pid: u32,
        instance: u64,
        owner_sid: String,
    ) -> Option<crate::core::Application> {
        if !owner_sid.starts_with("S-") || session(pid)? != self.session {
            return None;
        }
        let handle = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
        if creation_time(&handle).ok()? != instance {
            return None;
        }
        let mut buffer = [0u16; 256];
        let mut length = buffer.len() as u32;
        // SAFETY: the handle is held throughout and length is in UTF-16 units.
        let result = unsafe {
            GetApplicationUserModelId(handle.as_raw_handle(), &mut length, buffer.as_mut_ptr())
        };
        let id = match result {
            0 if length > 1 => Some(String::from_utf16(buffer.get(..length as usize - 1)?).ok()?),
            APPMODEL_ERROR_NO_APPLICATION | APPMODEL_ERROR_NO_PACKAGE => None,
            _ => return None,
        };
        Some(crate::core::Application {
            owner_sid,
            id,
            window: self.windows.contains(&pid),
        })
    }
}

#[test]
fn disk_counters_follow_extended_threads_and_stay_within_each_entry() {
    use ntapi::ntexapi::{
        SYSTEM_EXTENDED_THREAD_INFORMATION as Thread, SYSTEM_PROCESS_INFORMATION as Process,
    };
    use std::mem::offset_of;
    let offset = offset_of!(Process, Threads) + size_of::<Thread>();
    let mut row = vec![0u8; offset + 40];
    let threads = offset_of!(Process, NumberOfThreads);
    let pid = offset_of!(Process, UniqueProcessId);
    row[threads] = 1;
    row[pid] = 55;
    row[offset] = 13;
    row[offset + 8] = 17;
    assert_eq!(parse_disks(&row).unwrap()[&55], [13, 17]);
    assert!(parse_disks(&row[..offset + 15]).is_none());
    row[..4].copy_from_slice(&(offset as u32).to_ne_bytes());
    assert!(parse_disks(&row).is_none());
}

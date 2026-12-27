use super::win_error;
use crate::core::{EntryStatus, StartupInfo};
mod approval;
mod tasks;
use crate::sources::{Change, Entries, Entry, SourceError, io_error, remaining_ms, revision};
use std::{
    env, fs,
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{Foundation::*, System::Registry::*},
    core::{HSTRING, Owned, PWSTR},
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
fn approval_path(group: &str) -> String {
    format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{group}")
}
fn scope(machine: bool) -> (HKEY, &'static str) {
    if machine {
        (HKEY_LOCAL_MACHINE, "HKLM")
    } else {
        (HKEY_CURRENT_USER, "HKCU")
    }
}
fn read_approval(
    root: HKEY,
    path: &HSTRING,
    name: &str,
) -> Result<(Option<bool>, [u8; 12]), SourceError> {
    let mut data = [0u8; 12];
    let mut size = 12;
    let result = unsafe {
        RegGetValueW(
            root,
            path,
            &HSTRING::from(name),
            RRF_RT_REG_BINARY | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    // Only edit the known 12-byte enabled/disabled records. Preserve policy states.
    let enabled = match result {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Some(true),
        ERROR_SUCCESS if size == 12 => approval::enabled(&data),
        ERROR_SUCCESS | ERROR_MORE_DATA | ERROR_UNSUPPORTED_TYPE => None,
        e => return Err(transaction_error(e.ok().unwrap_err())),
    };
    Ok((enabled, data))
}

fn entry(machine: bool, group: &str, name: String, stamp: u64) -> Result<Entry, SourceError> {
    let (root, scope) = scope(machine);
    let (enabled, data) = read_approval(root, &HSTRING::from(approval_path(group)), &name)?;
    let id = format!(r"{scope}\{group}\{name}");
    let detail = if group == "Run" {
        format!(r"{scope}\{RUN}\{name}")
    } else {
        startup_folder(machine)?.join(&name).display().to_string()
    };
    Ok(Entry {
        name,
        detail: detail.clone(),
        status: EntryStatus::Startup(Box::new(StartupInfo {
            source: if group == "Run" {
                "Run"
            } else {
                "StartupFolder"
            },
            scope: if machine { "machine" } else { "user" },
            state: StartupInfo::state(enabled),
            command: if group == "StartupFolder" {
                detail.clone()
            } else {
                String::new()
            },
            context: String::new(),
            reason: enabled.is_none().then_some("startup.reason.protected"),
        })),
        change: enabled.map(|on| Change::Startup {
            id,
            enable: !on,
            revision: revision((scope, group, &detail, stamp, data)),
        }),
    })
}

fn open_run(
    machine: bool,
    path: &str,
    view: REG_SAM_FLAGS,
) -> Result<Option<Owned<HKEY>>, SourceError> {
    let mut key = HKEY::default();
    unsafe {
        match RegOpenKeyExW(
            scope(machine).0,
            &HSTRING::from(path),
            None,
            KEY_QUERY_VALUE | view,
            &mut key,
        ) {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => return Ok(None),
            e => e.ok().map_err(win_error)?,
        }
        Ok(Some(Owned::new(key)))
    }
}

fn run_entries(
    machine: bool,
    once: bool,
    alternate: bool,
    rows: &mut Vec<Entry>,
) -> Result<(), SourceError> {
    // HKCU Software is shared between registry views. Some installers
    // explicitly create a Wow6432Node subkey there.
    let path = match (machine, alternate, once) {
        (false, true, false) => r"Software\Wow6432Node\Microsoft\Windows\CurrentVersion\Run",
        (false, true, true) => r"Software\Wow6432Node\Microsoft\Windows\CurrentVersion\RunOnce",
        (_, _, true) => ONCE,
        _ => RUN,
    };
    let view = if alternate && machine {
        KEY_WOW64_32KEY
    } else {
        KEY_WOW64_64KEY
    };
    let Some(handle) = open_run(machine, path, view)? else {
        return Ok(());
    };
    unsafe {
        let mut name = vec![0u16; 16384];
        let mut data = vec![0u8; 65536];
        for index in 0.. {
            let (mut len, mut size, mut kind) = (name.len() as u32, data.len() as u32, 0);
            match RegEnumValueW(
                *handle,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut size),
            ) {
                ERROR_NO_MORE_ITEMS => break,
                ERROR_MORE_DATA => {
                    rows.push(Entry::missing(
                        format!("{} {path} #{index}", scope(machine).1),
                        SourceError::Io,
                    ));
                    continue;
                }
                e => e.ok().map_err(win_error)?,
            }
            if len == 0
                || name[..len as usize].contains(&0)
                || (kind != REG_SZ.0 && kind != REG_EXPAND_SZ.0)
            {
                continue;
            }
            let Ok(name) = String::from_utf16(&name[..len as usize]) else {
                rows.push(Entry::missing(
                    format!("{} {path} #{index}", scope(machine).1),
                    SourceError::Io,
                ));
                continue;
            };
            let bytes = &data[..size as usize];
            let command = String::from_utf16_lossy(
                &bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes(*b))
                    .take_while(|v| *v != 0)
                    .collect::<Vec<_>>(),
            );
            if once || alternate {
                let source = match (once, alternate) {
                    (true, true) => "RunOnce32",
                    (true, false) => "RunOnce",
                    _ => "Run32",
                };
                let enabled = if once {
                    Some(true)
                } else {
                    // Without an explicit Run32 approval, the effective
                    // state in this alternate view is unverified.
                    read_approval(
                        scope(machine).0,
                        &HSTRING::from(approval_path(source)),
                        &name,
                    )
                    .ok()
                    .and_then(|(_, data)| approval::enabled(&data))
                };
                rows.push(Entry {
                    detail: format!(r"{}\{path}\{name}", scope(machine).1),
                    name,
                    change: None,
                    status: EntryStatus::Startup(Box::new(StartupInfo {
                        source,
                        scope: if machine { "machine" } else { "user" },
                        state: StartupInfo::state(enabled),
                        command,
                        context: if alternate {
                            "32-bit".into()
                        } else {
                            String::new()
                        },
                        reason: Some(if once {
                            "startup.reason.once"
                        } else {
                            "startup.reason.view"
                        }),
                    })),
                });
            } else {
                let mut row = match entry(machine, "Run", name.clone(), revision((kind, bytes))) {
                    Ok(row) => row,
                    Err(e) => {
                        rows.push(Entry::missing(name, e));
                        continue;
                    }
                };
                if let EntryStatus::Startup(info) = &mut row.status {
                    info.command = command;
                }
                rows.push(row);
            }
        }
    }
    Ok(())
}
fn startup_folder(machine: bool) -> Result<PathBuf, SourceError> {
    let base = env::var_os(if machine { "PROGRAMDATA" } else { "APPDATA" })
        .ok_or(SourceError::Unavailable)?;
    Ok(PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
}
// Hold the same file open without write/delete sharing during commit.
// Enumeration only needs attributes and must not block other applications.
fn folder_file(path: &std::path::Path, protect: bool) -> Result<(u64, fs::File), SourceError> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::*;
    let mut options = fs::OpenOptions::new();
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    if protect {
        options.read(true).share_mode(FILE_SHARE_READ);
    } else {
        options.access_mode(FILE_READ_ATTRIBUTES);
    }
    let file = options.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound
            || e.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32)
        {
            SourceError::Changed
        } else {
            io_error(e)
        }
    })?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the handle and info is writable for this call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(SourceError::Changed);
    }
    let stamp = revision((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.ftCreationTime.dwHighDateTime,
        info.ftCreationTime.dwLowDateTime,
        info.ftLastWriteTime.dwHighDateTime,
        info.ftLastWriteTime.dwLowDateTime,
        info.nFileSizeHigh,
        info.nFileSizeLow,
        info.dwFileAttributes,
    ));
    Ok((stamp, file))
}

fn folder_entries(machine: bool, rows: &mut Vec<Entry>) -> Result<(), SourceError> {
    let path = startup_folder(machine)?;
    let files = match fs::read_dir(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        other => other.map_err(io_error)?,
    };
    for file in files {
        let file = file.map_err(io_error)?;
        let kind = file.file_type().map_err(io_error)?;
        let Ok(name) = file.file_name().into_string() else {
            continue;
        };
        if kind.is_file() && !name.eq_ignore_ascii_case("desktop.ini") {
            match folder_file(&file.path(), false) {
                Ok((stamp, _)) => rows.push(entry(machine, "StartupFolder", name, stamp)?),
                Err(error) => rows.push(Entry::missing(file.path().display().to_string(), error)),
            }
        }
    }
    Ok(())
}

fn disabled_records(machine: bool, group: &str, rows: &mut Vec<Entry>) -> Result<(), SourceError> {
    let path = approval_path(group);
    let Some(key) = open_run(machine, &path, KEY_WOW64_64KEY)? else {
        return Ok(());
    };
    let mut name = vec![0u16; 16384];
    for index in 0.. {
        let mut data = [0u8; 12];
        let (mut len, mut size, mut kind) = (name.len() as u32, data.len() as u32, 0);
        // SAFETY: the value name and binary buffer match their supplied lengths.
        match unsafe {
            RegEnumValueW(
                *key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut size),
            )
        } {
            ERROR_NO_MORE_ITEMS => break,
            ERROR_MORE_DATA => continue,
            e => e.ok().map_err(win_error)?,
        }
        if len == 0 || kind != REG_BINARY.0 || size != 12 || approval::enabled(&data) != Some(false)
        {
            continue;
        }
        let Ok(name) = String::from_utf16(&name[..len as usize]) else {
            continue;
        };
        let detail = format!(r"{}\{path}\{name}", scope(machine).1);
        approval::disabled_record(
            rows,
            if machine { "machine" } else { "user" },
            group,
            name,
            detail,
        );
    }
    Ok(())
}

fn has_second_view() -> bool {
    #[cfg(target_pointer_width = "64")]
    {
        true
    }
    #[cfg(target_pointer_width = "32")]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, IsWow64Process};
        let mut wow = 0;
        IsWow64Process(GetCurrentProcess(), &mut wow) != 0 && wow != 0
    }
}

pub fn startup() -> Entries {
    let mut rows = Vec::new();
    for machine in [false, true] {
        let root = scope(machine).1;
        // HKCU Software is shared across views. HKLM Software is redirected.
        for (once, alternate, label) in [
            (false, false, "Run"),
            (true, false, "RunOnce"),
            (false, true, "Run32"),
            (true, true, "RunOnce32"),
        ] {
            if alternate && !has_second_view() {
                continue;
            }
            if let Err(e) = run_entries(machine, once, alternate, &mut rows) {
                rows.push(Entry::missing(format!("{root} {label}"), e));
            }
        }
        if let Err(e) = folder_entries(machine, &mut rows) {
            rows.push(Entry::missing(format!("{root} StartupFolder"), e));
        }
        for group in ["Run", "Run32", "StartupFolder"] {
            if let Err(e) = disabled_records(machine, group, &mut rows) {
                rows.push(Entry::missing(format!("{root} StartupApproved {group}"), e));
            }
        }
    }
    if let Err(e) = tasks::collect(&mut rows) {
        rows.push(Entry::missing("TaskScheduler / StartupTask".into(), e));
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}
pub fn writable(id: &str, deadline: Instant) -> Entries {
    remaining_ms(deadline)?;
    let (machine, group, name) = approval::target(id)?;
    let (row, _) = current(machine, group, name, false)?;
    Ok(vec![row])
}

fn current(
    machine: bool,
    group: &str,
    name: &str,
    protect: bool,
) -> Result<(Entry, Option<fs::File>), SourceError> {
    let (stamp, guard) = match group {
        "Run" => unsafe {
            let handle = open_run(machine, RUN, KEY_WOW64_64KEY)?.ok_or(SourceError::Changed)?;
            let mut data = vec![0u8; 65536];
            let mut size = data.len() as u32;
            let mut kind = REG_VALUE_TYPE::default();
            match RegQueryValueExW(
                *handle,
                &HSTRING::from(name),
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut size),
            ) {
                ERROR_FILE_NOT_FOUND | ERROR_MORE_DATA => return Err(SourceError::Changed),
                e => e.ok().map_err(win_error)?,
            }
            if kind != REG_SZ && kind != REG_EXPAND_SZ {
                return Err(SourceError::Changed);
            }
            (revision((kind.0, &data[..size as usize])), None)
        },
        "StartupFolder" => {
            let (stamp, file) = folder_file(&startup_folder(machine)?.join(name), protect)?;
            (stamp, Some(file))
        }
        _ => return Err(SourceError::Changed),
    };
    Ok((entry(machine, group, name.to_owned(), stamp)?, guard))
}

fn transaction_error(error: windows::core::Error) -> SourceError {
    match error.code() {
        c if c == ERROR_TRANSACTIONAL_CONFLICT.to_hresult()
            || c == ERROR_KEY_DELETED.to_hresult() =>
        {
            SourceError::Changed
        }
        c if c == ERROR_TRANSACTION_ALREADY_ABORTED.to_hresult()
            || c == ERROR_TRANSACTION_NOT_ACTIVE.to_hresult() =>
        {
            SourceError::Timeout
        }
        c if c == ERROR_NOT_SUPPORTED.to_hresult()
            || c == ERROR_TRANSACTIONS_UNSUPPORTED_REMOTE.to_hresult() =>
        {
            SourceError::Unsupported
        }
        _ => win_error(error),
    }
}

// Stage the value privately. Re-read the committed view after staging so a
// competing write that won before the transaction cannot be silently lost.
fn write_approval<G>(
    root: HKEY,
    path: &HSTRING,
    name: &str,
    data: &[u8; 12],
    deadline: Instant,
    verify: impl FnOnce() -> Result<G, SourceError>,
) -> Result<(), SourceError> {
    use windows::Win32::Storage::FileSystem::{
        CommitTransaction, CreateTransaction, RollbackTransaction,
    };
    let timeout = remaining_ms(deadline)?;
    // SAFETY: all strings and buffers live through the synchronous calls.
    // The key closes before the transaction. Never fall back to a plain write.
    unsafe {
        let tx = Owned::new(
            CreateTransaction(
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                0,
                0,
                timeout,
                None,
            )
            .map_err(transaction_error)?,
        );
        let result = (|| {
            let mut key = HKEY::default();
            RegCreateKeyTransactedW(
                root,
                path,
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE | KEY_WOW64_64KEY,
                None,
                &mut key,
                None,
                *tx,
                None,
            )
            .ok()
            .map_err(transaction_error)?;
            let key = Owned::new(key);
            RegSetValueExW(*key, &HSTRING::from(name), None, REG_BINARY, Some(data))
                .ok()
                .map_err(transaction_error)?;
            let _guard = verify()?;
            remaining_ms(deadline)?;
            CommitTransaction(*tx).map_err(transaction_error)
        })();
        if result.is_err() {
            let _ = RollbackTransaction(*tx);
        }
        result
    }
}

pub(in crate::sources) fn set(
    id: &str,
    enable: bool,
    expected: u64,
    deadline: Instant,
) -> Result<(), SourceError> {
    let (machine, group, name) = approval::target(id)?;
    let mut data = [0u8; 12];
    data[0] = if enable { 2 } else { 3 };
    if !enable {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| SourceError::Io)?;
        let ticks = (time.as_nanos() / 100) as u64 + 116444736000000000;
        data[4..].copy_from_slice(&ticks.to_le_bytes());
    }
    write_approval(
        scope(machine).0,
        &HSTRING::from(approval_path(group)),
        name,
        &data,
        deadline,
        || {
            let (row, guard) = current(machine, group, name, true)?;
            approval::check(row.change.as_ref(), id, enable, expected)?;
            Ok(guard)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rejected_transaction_preserves_the_committed_value() {
        // Use an isolated key outside Explorer and the startup sources.
        let path = HSTRING::from(format!(
            r"Software\taskmgr-test-{}-{}",
            std::process::id(),
            revision(SystemTime::now())
        ));
        let name = "test";
        let deadline = || Instant::now() + Duration::from_secs(5);
        let read = || read_approval(HKEY_CURRENT_USER, &path, name);
        let mut disabled = [0; 12];
        disabled[0] = 3;
        let mut enabled = [0; 12];
        enabled[0] = 2;
        let first = write_approval(
            HKEY_CURRENT_USER,
            &path,
            name,
            &disabled,
            deadline(),
            || {
                if read()? != (Some(true), [0; 12]) {
                    return Err(SourceError::Changed);
                }
                Ok(())
            },
        );
        first.unwrap();
        let rejected = write_approval(HKEY_CURRENT_USER, &path, name, &enabled, deadline(), || {
            if read()? != (Some(false), disabled) {
                return Err(SourceError::Io);
            }
            Err::<(), _>(SourceError::Changed)
        });
        let after = read();
        // SAFETY: the path identifies this test's unique temporary key.
        unsafe {
            RegDeleteKeyExW(HKEY_CURRENT_USER, &path, KEY_WOW64_64KEY.0, None)
                .ok()
                .unwrap()
        };
        assert_eq!(rejected, Err(SourceError::Changed));
        assert_eq!(after, Ok((Some(false), disabled)));
    }

    #[test]
    fn startup_file_is_protected_until_the_guard_drops() {
        let dir = env::temp_dir().join(format!(
            "taskmgr-startup-{}-{}",
            std::process::id(),
            revision(SystemTime::now())
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("demo.lnk");
        let other = dir.join("other.lnk");
        fs::write(&path, b"test").unwrap();
        fs::write(&other, b"test").unwrap();
        let (stamp, guard) = folder_file(&path, true).unwrap();
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(fs::rename(&other, &path).is_err());
        drop(guard);
        fs::rename(&other, &path).unwrap();
        assert_ne!(folder_file(&path, false).unwrap().0, stamp);
        fs::remove_dir_all(dir).unwrap();
    }
}

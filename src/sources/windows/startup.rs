use super::win_error;
use crate::core::{EntryStatus, StartupInfo};
mod tasks;
use crate::sources::{Change, Entries, Entry, SourceError, io_error, revision};
use std::{
    env, fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{Foundation::*, System::Registry::*},
    core::{HSTRING, Owned, PWSTR},
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
fn approval(group: &str) -> HSTRING {
    HSTRING::from(format!(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{group}"
    ))
}
fn scope(machine: bool) -> (HKEY, &'static str) {
    if machine {
        (HKEY_LOCAL_MACHINE, "HKLM")
    } else {
        (HKEY_CURRENT_USER, "HKCU")
    }
}
fn entry(machine: bool, group: &str, name: String, stamp: u64) -> Result<Entry, SourceError> {
    let (root, scope) = scope(machine);
    let mut data = [0u8; 12];
    let mut size = 12;
    let result = unsafe {
        RegGetValueW(
            root,
            &approval(group),
            &HSTRING::from(&name),
            RRF_RT_REG_BINARY | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    // Only edit the known 12-byte enabled/disabled records. Preserve policy states.
    let enabled = match result {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Some(true),
        ERROR_SUCCESS if size == 12 && data[1..4] == [0; 3] => match data[0] {
            2 => Some(true),
            3 => Some(false),
            _ => None,
        },
        ERROR_SUCCESS | ERROR_MORE_DATA | ERROR_UNSUPPORTED_TYPE => None,
        e => return Err(win_error(e.ok().unwrap_err())),
    };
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
    let path = if once { ONCE } else { RUN };
    let view = if alternate {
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
                e => e.ok().map_err(win_error)?,
            }
            if len == 0 || (kind != REG_SZ.0 && kind != REG_EXPAND_SZ.0) {
                continue;
            }
            let name = String::from_utf16(&name[..len as usize]).map_err(|_| SourceError::Io)?;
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
                rows.push(Entry {
                    detail: format!(r"{}\{path}\{name}", scope(machine).1),
                    name,
                    change: None,
                    status: EntryStatus::Startup(Box::new(StartupInfo {
                        source,
                        scope: if machine { "machine" } else { "user" },
                        state: StartupInfo::state(once.then_some(true)),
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
                let mut row = entry(machine, "Run", name, revision((kind, bytes)))?;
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
fn folder_entries(machine: bool, rows: &mut Vec<Entry>) -> Result<(), SourceError> {
    let path = startup_folder(machine)?;
    let files = match fs::read_dir(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        other => other.map_err(io_error)?,
    };
    for file in files {
        let file = file.map_err(io_error)?;
        let meta = file.metadata().map_err(io_error)?;
        let Ok(name) = file.file_name().into_string() else {
            continue;
        };
        if meta.is_file() && !name.eq_ignore_ascii_case("desktop.ini") {
            rows.push(entry(
                machine,
                "StartupFolder",
                name,
                revision((meta.len(), meta.modified().ok())),
            )?);
        }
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

fn inventory(all: bool) -> Entries {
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
            if (!all && (once || alternate)) || (alternate && (!machine || !has_second_view())) {
                continue;
            }
            if let Err(e) = run_entries(machine, once, alternate, &mut rows) {
                rows.push(Entry::missing(format!("{root} {label}"), e));
            }
        }
        if let Err(e) = folder_entries(machine, &mut rows) {
            rows.push(Entry::missing(format!("{root} StartupFolder"), e));
        }
    }
    if all && let Err(e) = tasks::collect(&mut rows) {
        rows.push(Entry::missing("TaskScheduler".into(), e));
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}
pub fn writable(_id: &str, _deadline: std::time::Instant) -> Entries {
    inventory(false)
}
pub fn startup() -> Entries {
    inventory(true)
}
// Re-read only the selected item and its approval record immediately before writing.
fn current_stamp(machine: bool, group: &str, name: &str) -> Result<u64, SourceError> {
    match group {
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
            Ok(revision((kind.0, &data[..size as usize])))
        },
        "StartupFolder" => {
            let meta =
                fs::symlink_metadata(startup_folder(machine)?.join(name)).map_err(|error| {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        SourceError::Changed
                    } else {
                        io_error(error)
                    }
                })?;
            if !meta.is_file() {
                return Err(SourceError::Changed);
            }
            Ok(revision((meta.len(), meta.modified().ok())))
        }
        _ => Err(SourceError::Changed),
    }
}

pub(in crate::sources) fn set(
    id: &str,
    enable: bool,
    expected: u64,
    _deadline: std::time::Instant,
) -> Result<(), SourceError> {
    let mut parts = id.splitn(3, '\\');
    let machine = match parts.next() {
        Some("HKLM") => true,
        Some("HKCU") => false,
        _ => return Err(SourceError::Changed),
    };
    let root = scope(machine).0;
    let group = parts.next().ok_or(SourceError::Changed)?;
    let name = parts.next().ok_or(SourceError::Changed)?;
    let mut data = [0u8; 12];
    data[0] = if enable { 2 } else { 3 };
    if !enable {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| SourceError::Io)?;
        let ticks = (time.as_nanos() / 100) as u64 + 116444736000000000;
        data[4..].copy_from_slice(&ticks.to_le_bytes());
    }
    let stamp = current_stamp(machine, group, name)?;
    let current = entry(machine, group, name.to_owned(), stamp)?;
    if !matches!(current.change, Some(Change::Startup { enable: next, revision, .. })
        if next == enable && revision == expected)
    {
        return Err(SourceError::Changed);
    }
    unsafe {
        // A WOW64 process must also write the same approval view it read.
        let mut key = HKEY::default();
        RegCreateKeyExW(
            root,
            &approval(group),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_WOW64_64KEY,
            None,
            &mut key,
            None,
        )
        .ok()
        .map_err(win_error)?;
        let key = Owned::new(key);
        RegSetValueExW(*key, &HSTRING::from(name), None, REG_BINARY, Some(&data))
            .ok()
            .map_err(win_error)
    }
}

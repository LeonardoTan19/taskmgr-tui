use super::win_error;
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
            RRF_RT_REG_BINARY,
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
    let detail = format!(r"{scope}\{group}");
    let id = format!(r"{detail}\{name}");
    Ok(Entry {
        name,
        detail,
        status: crate::core::EntryStatus::Startup(enabled),
        change: enabled.map(|on| Change::Startup {
            id,
            enable: !on,
            revision: revision((stamp, data)),
        }),
    })
}

fn open_run(machine: bool) -> Result<Option<Owned<HKEY>>, SourceError> {
    let mut key = HKEY::default();
    unsafe {
        match RegOpenKeyExW(
            scope(machine).0,
            &HSTRING::from(RUN),
            None,
            KEY_QUERY_VALUE,
            &mut key,
        ) {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => return Ok(None),
            e => e.ok().map_err(win_error)?,
        }
        Ok(Some(Owned::new(key)))
    }
}

fn run_entries(machine: bool, rows: &mut Vec<Entry>) -> Result<(), SourceError> {
    let Some(handle) = open_run(machine)? else {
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
            rows.push(entry(
                machine,
                "Run",
                name,
                revision((kind, &data[..size as usize])),
            )?);
        }
    }
    Ok(())
}
fn startup_folder(machine: bool) -> Result<PathBuf, SourceError> {
    let base = env::var_os(if machine { "PROGRAMDATA" } else { "APPDATA" })
        .ok_or(SourceError::Unavailable)?;
    Ok(PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
}
pub fn startup() -> Entries {
    let mut rows = Vec::new();
    for machine in [false, true] {
        run_entries(machine, &mut rows)?;
        let path = startup_folder(machine)?;
        let files = match fs::read_dir(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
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
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}
// Re-read only the selected item and its approval record immediately before writing.
fn current_stamp(machine: bool, group: &str, name: &str) -> Result<u64, SourceError> {
    match group {
        "Run" => unsafe {
            let handle = open_run(machine)?.ok_or(SourceError::Changed)?;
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

pub(in crate::sources) fn set(id: &str, enable: bool, expected: u64) -> Result<(), SourceError> {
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
        RegSetKeyValueW(
            root,
            &approval(group),
            &HSTRING::from(name),
            REG_BINARY.0,
            Some(data.as_ptr().cast()),
            12,
        )
        .ok()
        .map_err(win_error)
    }
}

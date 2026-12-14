use super::{Change, Entries, Entry, SourceError, io_error, revision, win_error};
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
        status: match enabled {
            Some(true) => crate::core::EntryStatus::Enabled,
            Some(false) => crate::core::EntryStatus::Disabled,
            None => crate::core::EntryStatus::Unknown,
        },
        change: enabled.map(|on| Change::Startup {
            id,
            enable: !on,
            revision: revision((stamp, data)),
        }),
    })
}

fn run_entries(machine: bool, rows: &mut Vec<Entry>) -> Result<(), SourceError> {
    let mut key = HKEY::default();
    unsafe {
        match RegOpenKeyExW(
            scope(machine).0,
            &HSTRING::from(RUN),
            None,
            KEY_QUERY_VALUE,
            &mut key,
        ) {
            ERROR_FILE_NOT_FOUND => return Ok(()),
            e => e.ok().map_err(win_error)?,
        }
        let handle = Owned::new(key);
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
                revision(&data[..size as usize]),
            )?);
        }
    }
    Ok(())
}
pub fn startup() -> Entries {
    let mut rows = Vec::new();
    for machine in [false, true] {
        run_entries(machine, &mut rows)?;
        let base = env::var_os(if machine { "PROGRAMDATA" } else { "APPDATA" })
            .ok_or(SourceError::Unavailable)?;
        let path = PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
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
pub(super) fn set(id: &str, enable: bool, _expected: u64) -> Result<(), SourceError> {
    let mut parts = id.splitn(3, '\\');
    let root = scope(parts.next() == Some("HKLM")).0;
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

use crate::core::{Change, Entry, EntryStatus, SourceError, StartupInfo};

pub(super) fn target(id: &str) -> Result<(bool, &str, &str), SourceError> {
    let mut parts = id.splitn(3, '\\');
    let machine = match parts.next() {
        Some("HKLM") => true,
        Some("HKCU") => false,
        _ => return Err(SourceError::Changed),
    };
    let group = parts.next().ok_or(SourceError::Changed)?;
    let name = parts.next().ok_or(SourceError::Changed)?;
    if name.is_empty() || name.contains('\0') {
        return Err(SourceError::Changed);
    }
    match group {
        // Backslashes are legal in registry value names.
        "Run" => {}
        "StartupFolder"
            if !name.contains(['/', '\\', ':'])
                && !name.ends_with(['.', ' '])
                && !name.eq_ignore_ascii_case("desktop.ini") => {}
        _ => return Err(SourceError::Changed),
    }
    Ok((machine, group, name))
}

pub(super) fn enabled(data: &[u8]) -> Option<bool> {
    match data {
        [2, 0, 0, 0, ..] if data.len() == 12 => Some(true),
        [3, 0, 0, 0, ..] if data.len() == 12 => Some(false),
        _ => None,
    }
}

pub(super) fn check(
    change: Option<&Change>,
    id: &str,
    enable: bool,
    expected: u64,
) -> Result<(), SourceError> {
    match change {
        Some(Change::Startup {
            id: current,
            enable: next,
            revision,
        }) if current == id && *next == enable && *revision == expected => Ok(()),
        _ => Err(SourceError::Changed),
    }
}

// Approval records can survive uninstall. Only show unmatched disabled
// records and never offer an action without a verified launch source.
pub(super) fn disabled_record(
    rows: &mut Vec<Entry>,
    scope: &'static str,
    group: &str,
    name: String,
    detail: String,
) {
    if rows.iter().any(|row| {
        row.name.eq_ignore_ascii_case(&name)
            && row
                .startup_info()
                .is_some_and(|info| info.scope == scope && info.source == group)
    }) {
        return;
    }
    rows.push(Entry {
        name,
        detail,
        change: None,
        status: EntryStatus::Startup(Box::new(StartupInfo {
            source: "StartupApproved",
            scope,
            state: StartupInfo::state(Some(false)),
            command: String::new(),
            context: group.to_owned(),
            reason: Some("startup.reason.orphan"),
        })),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmatched_approvals_are_read_only_and_do_not_duplicate_run_entries() {
        let mut rows = vec![];
        disabled_record(&mut rows, "machine", "Run", "Demo".into(), "HKLM".into());
        assert_eq!(rows[0].status.code(), "disabled");
        assert!(rows[0].change.is_none());
        let EntryStatus::Startup(info) = &mut rows[0].status else {
            panic!()
        };
        info.source = "Run";
        disabled_record(&mut rows, "machine", "Run", "DEMO".into(), "HKLM".into());
        assert_eq!(rows.len(), 1);
        disabled_record(&mut rows, "user", "Run", "Demo".into(), "HKCU".into());
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn only_writable_targets_are_accepted() {
        assert_eq!(target(r"HKCU\Run\a\b"), Ok((false, "Run", r"a\b")));
        assert_eq!(
            target(r"HKLM\StartupFolder\a.lnk"),
            Ok((true, "StartupFolder", "a.lnk"))
        );
        for id in [
            r"HKCU\RunOnce\a",
            r"HKLM\Run32\a",
            r"HKCU\Run\",
            r"HKCU\StartupFolder\..\a",
            r"HKCU\StartupFolder\C:a",
            r"HKCU\StartupFolder\Desktop.ini",
            "HKCU\\Run\\a\0b",
        ] {
            assert_eq!(target(id), Err(SourceError::Changed));
        }
    }

    #[test]
    fn policy_values_and_stale_changes_are_rejected() {
        let mut data = [0; 12];
        data[0] = 3;
        assert_eq!(enabled(&data), Some(false));
        assert_eq!(enabled(&data[..11]), None);
        data[0] = 2;
        assert_eq!(enabled(&data), Some(true));
        data[1] = 1;
        assert_eq!(enabled(&data), None);
        data[0] = 6;
        data[1] = 0;
        assert_eq!(enabled(&data), None);
        let id = r"HKCU\Run\demo";
        let change = Change::Startup {
            id: id.into(),
            enable: true,
            revision: 42,
        };
        assert_eq!(check(Some(&change), id, true, 42), Ok(()));
        for result in [
            check(None, id, true, 42),
            check(Some(&change), id, false, 42),
            check(Some(&change), id, true, 43),
            check(Some(&change), r"HKLM\Run\demo", true, 42),
        ] {
            assert_eq!(result, Err(SourceError::Changed));
        }
    }
}

use crate::sources::{Change, Entries, Entry, SourceError, io_error, revision};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{ErrorKind, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

fn dirs() -> Result<Vec<PathBuf>, SourceError> {
    let home = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".config")))
        .ok_or(SourceError::Unavailable)?;
    let system = env::var_os("XDG_CONFIG_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    Ok(std::iter::once(home)
        .chain(env::split_paths(&system).filter(|p| p.is_absolute()))
        .map(|p| p.join("autostart"))
        .collect())
}

fn property(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}
fn desktop(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
}

fn list(dirs: &[PathBuf]) -> Entries {
    let mut rows = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut complete = true;
    for (index, dir) in dirs.iter().enumerate() {
        let files = match fs::read_dir(dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => {
                rows.push(Entry::missing(
                    format!("XDG {}", dir.display()),
                    io_error(e),
                ));
                complete = false;
                continue;
            }
            Ok(files) => files,
        };
        for file in files {
            let file = match file {
                Ok(file) => file,
                Err(e) => {
                    rows.push(Entry::missing(
                        format!("XDG {}", dir.display()),
                        io_error(e),
                    ));
                    complete = false;
                    continue;
                }
            };

            let Ok(id) = file.file_name().into_string() else {
                continue;
            };
            if !id.ends_with(".desktop") || !seen.insert(id.clone()) {
                continue;
            }
            rows.push(entry(dirs, index, id, complete));
        }
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}

fn entry(dirs: &[PathBuf], index: usize, id: String, complete: bool) -> Entry {
    let path = dirs[index].join(&id);
    let read = || {
        let meta = fs::symlink_metadata(&path)?;
        if !(meta.is_file() || meta.is_symlink() && fs::metadata(&path)?.is_file()) {
            return Err(std::io::Error::from(ErrorKind::InvalidData));
        }
        Ok((meta, fs::read_to_string(&path)?))
    };
    let (meta, text) = match read() {
        Ok(pair) => pair,
        Err(e) => return Entry::missing(format!("XDG {}", path.display()), io_error(e)),
    };
    let fields: BTreeMap<_, _> = desktop(&text).filter_map(property).collect();
    let hidden = fields.get("Hidden") == Some(&"true")
        || fields.get("X-GNOME-Autostart-enabled") == Some(&"false");
    let reason = if !complete {
        Some("startup.reason.incomplete")
    } else if index == 0 && (meta.is_symlink() || meta.permissions().readonly()) {
        Some("startup.reason.protected")
    } else if fields.get("Exec").is_none_or(|s| s.is_empty())
        && fields.get("DBusActivatable") != Some(&"true")
    {
        Some("startup.reason.exec")
    } else {
        None
    };
    Entry {
        name: fields.get("Name").copied().unwrap_or(&id).into(),
        status: crate::core::EntryStatus::Startup(Box::new(crate::core::StartupInfo {
            source: "xdg",
            scope: if index == 0 { "user" } else { "system" },
            state: crate::core::StartupInfo::state(complete.then_some(!hidden)),
            command: fields.get("Exec").copied().unwrap_or_default().into(),
            context: ["DBusActivatable", "OnlyShowIn", "NotShowIn", "TryExec"]
                .iter()
                .filter_map(|key| fields.get(key).map(|v| format!("{key}={v}")))
                .collect::<Vec<_>>()
                .join("  "),
            reason,
        })),
        detail: path.display().to_string(),
        change: reason.is_none().then(|| Change::Startup {
            id,
            enable: hidden,
            revision: revision((&dirs[0], &path, &text)),
        }),
    }
}

fn lookup(dirs: &[PathBuf], id: &str) -> Entries {
    if !id.ends_with(".desktop") || id.contains('/') {
        return Err(SourceError::Changed);
    }
    for (index, dir) in dirs.iter().enumerate() {
        // A broken override still masks lower-priority files.
        match fs::symlink_metadata(dir.join(id)) {
            Ok(_) => return Ok(vec![entry(dirs, index, id.into(), true)]),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(io_error(e)),
        }
    }
    Ok(Vec::new())
}

pub fn writable(id: &str, deadline: std::time::Instant) -> Entries {
    if let Some(unit) = id.strip_prefix(super::user_units::PREFIX) {
        return super::user_units::current(unit, deadline);
    }
    lookup(&dirs()?, id)
}

pub fn startup() -> Entries {
    let mut rows = dirs()
        .and_then(|paths| list(&paths))
        .unwrap_or_else(|e| vec![Entry::missing("XDG".into(), e)]);
    super::user_units::collect(&mut rows);
    Ok(rows)
}

fn updated(text: &str, enable: bool) -> String {
    let mut main = false;
    let mut out = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with('[') {
            main = line.trim() == "[Desktop Entry]";
            if main {
                out.push_str(if enable {
                    "[Desktop Entry]\nHidden=false\n"
                } else {
                    "[Desktop Entry]\nHidden=true\n"
                });
                continue;
            }
        }
        if main && let Some((key, _)) = property(line) {
            if key == "Hidden" {
                continue;
            }
            if key == "X-GNOME-Autostart-enabled" && enable {
                out.push_str("X-GNOME-Autostart-enabled=true\n");
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn replace(
    path: &Path,
    text: &str,
    permissions: Option<fs::Permissions>,
) -> Result<(), SourceError> {
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)
        .map_err(io_error)?;
    let result = permissions
        .map_or(Ok(()), |mode| file.set_permissions(mode))
        .and_then(|_| file.write_all(text.as_bytes()))
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(io_error)
}
fn toggle(dirs: &[PathBuf], id: &str, enable: bool, expected: u64) -> Result<(), SourceError> {
    if !id.ends_with(".desktop") || id.contains('/') {
        return Err(SourceError::Changed);
    }
    let path = dirs
        .iter()
        .map(|dir| dir.join(id))
        .find(|p| p.is_file())
        .ok_or(SourceError::Changed)?;
    let text = fs::read_to_string(&path).map_err(io_error)?;
    if revision((&dirs[0], &path, &text)) != expected {
        return Err(SourceError::Changed);
    }
    fs::create_dir_all(&dirs[0]).map_err(io_error)?;
    let target = dirs[0].join(id);
    if path != target {
        match fs::symlink_metadata(&target) {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            _ => return Err(SourceError::Changed),
        }
    }
    let permissions = if path == target {
        let meta = fs::symlink_metadata(&path).map_err(io_error)?;
        if !meta.is_file() {
            return Err(SourceError::Changed);
        }
        if meta.permissions().readonly() {
            return Err(SourceError::Denied);
        }
        Some(meta.permissions())
    } else {
        None
    };
    replace(&target, &updated(&text, enable), permissions)
}
pub(in crate::sources) fn set(
    id: &str,
    enable: bool,
    expected: u64,
    deadline: std::time::Instant,
) -> Result<(), SourceError> {
    if let Some(unit) = id.strip_prefix(super::user_units::PREFIX) {
        return super::user_units::set(unit, enable, deadline);
    }
    toggle(&dirs()?, id, enable, expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broken_override_does_not_expose_lower_priority_item_or_hide_neighbors() {
        let base = env::temp_dir().join(format!(
            "taskmgr-xdg-{}-{}",
            std::process::id(),
            revision(std::time::SystemTime::now())
        ));
        let dirs = [base.join("user"), base.join("system")];
        for dir in &dirs {
            fs::create_dir_all(dir).unwrap();
        }
        let original = include_str!("../../../tests/fixtures/demo.desktop");
        fs::write(dirs[0].join("bad.desktop"), [0xff]).unwrap();
        fs::write(dirs[1].join("bad.desktop"), original).unwrap();
        fs::write(dirs[1].join("good.desktop"), original).unwrap();
        let rows = list(&dirs).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .any(|row| matches!(row.status, crate::core::EntryStatus::Missing(_)))
        );
        assert!(lookup(&dirs, "bad.desktop").unwrap()[0].change.is_none());
        assert!(lookup(&dirs, "missing.desktop").unwrap().is_empty());
        assert!(lookup(&dirs, "../good.desktop").is_err());
        let item = rows.iter().find_map(Entry::startup_info).unwrap();
        assert_eq!(
            (item.source, item.scope, item.command.as_str()),
            ("xdg", "system", "demo")
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn user_override_preserves_system_and_other_groups() {
        let base = env::temp_dir().join(format!(
            "taskmgr-test-{}-{}",
            std::process::id(),
            revision(std::time::SystemTime::now())
        ));
        fs::create_dir(&base).unwrap();
        let dirs = [base.join("user"), base.join("system")];
        fs::create_dir(&dirs[1]).unwrap();
        let id = "demo.desktop";
        let original = include_str!("../../../tests/fixtures/demo.desktop");
        fs::write(dirs[1].join(id), original).unwrap();
        for desired in [false, true] {
            let rows = list(&dirs).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(lookup(&dirs, id).unwrap()[0].change, rows[0].change);
            let Some(Change::Startup {
                enable, revision, ..
            }) = rows[0].change
            else {
                panic!()
            };
            assert_eq!(enable, desired);
            assert_eq!(
                toggle(&dirs, id, enable, !revision),
                Err(SourceError::Changed)
            );
            toggle(&dirs, id, enable, revision).unwrap();
            assert_eq!(fs::read_to_string(dirs[1].join(id)).unwrap(), original);
            assert!(
                fs::read_to_string(dirs[0].join(id))
                    .unwrap()
                    .ends_with("[Other]\nHidden=true\n")
            );
        }
        assert_eq!(list(&dirs).unwrap()[0].status.code(), "enabled");
        fs::remove_dir_all(base).unwrap();
    }
}

use super::{Change, Entries, Entry, SourceError, io_error, revision};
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
    let mut rows = BTreeMap::new();
    for dir in dirs {
        let files = match fs::read_dir(dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            other => other.map_err(io_error)?,
        };
        for file in files {
            let file = file.map_err(io_error)?;
            let path = file.path();
            let Ok(id) = file.file_name().into_string() else {
                continue;
            };
            if !id.ends_with(".desktop") || rows.contains_key(&id) || !path.is_file() {
                continue;
            }
            let text = fs::read_to_string(&path).map_err(io_error)?;
            let fields: BTreeMap<_, _> = desktop(&text).filter_map(property).collect();
            let hidden = fields.get("Hidden") == Some(&"true")
                || fields.get("X-GNOME-Autostart-enabled") == Some(&"false");
            let writable = (!file.file_type().map_err(io_error)?.is_symlink() || dir != &dirs[0])
                && (fields.contains_key("Exec") || fields.get("DBusActivatable") == Some(&"true"));
            rows.insert(
                id.clone(),
                Entry {
                    name: fields.get("Name").copied().unwrap_or(&id).into(),
                    status: if hidden {
                        crate::core::EntryStatus::Disabled
                    } else {
                        crate::core::EntryStatus::Enabled
                    },
                    detail: path.display().to_string(),
                    change: writable.then(|| Change::Startup {
                        id,
                        enable: hidden,
                        revision: revision((&path, &text)),
                    }),
                },
            );
        }
    }
    Ok(rows.into_values().collect())
}

pub fn startup() -> Entries {
    list(&dirs()?)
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
    let path = dirs
        .iter()
        .map(|dir| dir.join(id))
        .find(|p| p.is_file())
        .ok_or(SourceError::Changed)?;
    let text = fs::read_to_string(&path).map_err(io_error)?;
    if revision((&path, &text)) != expected {
        return Err(SourceError::Changed);
    }
    fs::create_dir_all(&dirs[0]).map_err(io_error)?;
    let target = dirs[0].join(id);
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
pub(super) fn set(id: &str, enable: bool, expected: u64) -> Result<(), SourceError> {
    toggle(&dirs()?, id, enable, expected)
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(
            list(&dirs).unwrap()[0].status,
            crate::core::EntryStatus::Enabled
        );
        fs::remove_dir_all(base).unwrap();
    }
}

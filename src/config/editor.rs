use super::{Settings, keys::Chord};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    Replace,
    Append,
}

pub enum CaptureError {
    Conflict(Chord, &'static str),
    Invalid(&'static str),
}

pub struct Editor {
    pub path: PathBuf,
    original: Option<String>,
    document: DocumentMut,
    pub groups: Vec<Group>,
    unknown: Vec<Vec<String>>,
}

pub struct Group {
    path: Vec<String>,
    pub name: String,
    pub fields: Vec<Field>,
}

impl Group {
    pub fn is_keybindings(&self) -> bool {
        self.path.first().is_some_and(|part| part == "keybindings")
    }
}

pub struct Field {
    pub key: String,
    pub text: String,
    kind: Kind,
}

enum Kind {
    Text,
    Choices(&'static [&'static str]),
    Boolean,
    Integer,
    Float,
    Datetime,
    Array,
    Shortcut,
}

impl Field {
    pub fn choices(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Choices(values) => values,
            Kind::Boolean => &["true", "false"],
            _ => &[],
        }
    }

    fn parse(&self, input: &str) -> Option<Value> {
        Some(match self.kind {
            Kind::Choices(values) if !values.contains(&input) => return None,
            Kind::Text | Kind::Choices(_) => Value::from(input),
            Kind::Boolean => Value::from(input.parse::<bool>().ok()?),
            Kind::Integer => Value::from(input.parse::<i64>().ok()?),
            Kind::Float => Value::from(input.parse::<f64>().ok()?),
            Kind::Shortcut if !input.trim_start().starts_with('[') || input == "[" => {
                Value::from(input)
            }
            Kind::Shortcut | Kind::Array => {
                let value = input.parse::<Value>().ok()?;
                value.as_array()?;
                value
            }
            Kind::Datetime => Value::from(input.parse::<toml_edit::Datetime>().ok()?),
        })
    }
}

fn display(value: &Value) -> String {
    match value {
        Value::String(v) => v.value().clone(),
        Value::Integer(v) => v.value().to_string(),
        Value::Boolean(v) => v.value().to_string(),
        Value::Float(v) => v.value().to_string(),
        Value::Datetime(v) => v.value().to_string(),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(display_literal).collect::<Vec<_>>().join(", ")
        ),
        Value::InlineTable(_) => unreachable!("tables are groups"),
    }
}

fn display_literal(value: &Value) -> String {
    let mut value = value.clone();
    value.decor_mut().clear();
    value.to_string()
}

// Follow the default schema so user overrides cannot add display fields or
// change expected types. Keys absent from the schema are collected for cleanup.
fn discover(
    schema: &dyn TableLike,
    user: Option<&dyn TableLike>,
    path: &mut Vec<String>,
    groups: &mut Vec<Group>,
    unknown: &mut Vec<Vec<String>>,
) {
    for (key, item) in schema.iter() {
        let user_item = user.and_then(|table| table.get(key));
        if let Some(child) = item.as_table_like() {
            path.push(key.to_owned());
            let user_child = user_item.and_then(Item::as_table_like);
            discover(child, user_child, path, groups, unknown);
            path.pop();
        } else if let Some(default) = item.as_value() {
            let name = path.join(".");
            let value = user_item.and_then(Item::as_value).unwrap_or(default);
            let kind = match (name.as_str(), key, default) {
                ("ui", "language", _) => Kind::Choices(super::LANGUAGES),
                ("ui", "theme", _) => Kind::Choices(super::THEMES),
                ("ui", "process_view", _) => Kind::Choices(super::PROCESS_VIEWS),
                ("logging", "level", _) => Kind::Choices(super::LEVELS),
                (_, _, _) if name.starts_with("keybindings.") => Kind::Shortcut,
                (_, _, Value::String(_)) => Kind::Text,
                (_, _, Value::Boolean(_)) => Kind::Boolean,
                (_, _, Value::Integer(_)) => Kind::Integer,
                (_, _, Value::Float(_)) => Kind::Float,
                (_, _, Value::Datetime(_)) => Kind::Datetime,
                (_, _, Value::Array(_)) => Kind::Array,
                (_, _, Value::InlineTable(_)) => unreachable!(),
            };
            let i = if let Some(index) = groups.iter().position(|g| g.path == *path) {
                index
            } else {
                groups.push(Group {
                    path: path.clone(),
                    name,
                    fields: Vec::new(),
                });
                groups.len() - 1
            };
            groups[i].fields.push(Field {
                key: key.to_owned(),
                text: display(value),
                kind,
            });
        }
    }
    if let Some(user) = user {
        for (key, _) in user.iter() {
            if schema.get(key).is_none() {
                let mut unknown_path = path.clone();
                unknown_path.push(key.to_owned());
                unknown.push(unknown_path);
            }
        }
    }
}

fn remove_path(table: &mut dyn TableLike, path: &[String]) -> bool {
    let Some((last, parents)) = path.split_last() else {
        return false;
    };
    let mut current = table;
    for part in parents {
        let Some(next) = current.get_mut(part).and_then(Item::as_table_like_mut) else {
            return false;
        };
        current = next;
    }
    current.remove(last).is_some()
}

fn read(path: &Path) -> Result<Option<String>, &'static str> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("config.read"),
    }
}

impl Editor {
    pub fn open(path: Option<&Path>) -> Result<Self, &'static str> {
        let path = path.ok_or("config.path")?;
        Self::from_text(path, read(path)?)
    }

    pub(crate) fn from_text(path: &Path, original: Option<String>) -> Result<Self, &'static str> {
        let document: DocumentMut = original
            .as_deref()
            .unwrap_or_default()
            .parse()
            .map_err(|_| "config.syntax")?;
        let defaults: DocumentMut = include_str!("default.toml").parse().unwrap();
        let mut groups = Vec::new();
        let mut unknown = Vec::new();
        discover(
            defaults.as_table(),
            Some(document.as_table() as &dyn TableLike),
            &mut vec![],
            &mut groups,
            &mut unknown,
        );
        unknown.sort();
        Ok(Self {
            path: path.to_owned(),
            original,
            document,
            groups,
            unknown,
        })
    }

    pub fn unknown_keys(&self) -> Vec<String> {
        self.unknown.iter().map(|path| path.join(".")).collect()
    }

    pub fn delete_unknown(&mut self) -> Result<bool, &'static str> {
        if self.unknown.is_empty() {
            return Ok(false);
        }
        let mut next = self.document.clone();
        for path in &self.unknown {
            remove_path(next.as_table_mut(), path);
        }
        let text = next.to_string();
        if read(&self.path)? != self.original {
            return Err("settings.file_changed");
        }
        replace(&self.path, &text).map_err(|_| "settings.save_failed")?;
        self.document = next;
        self.original = Some(text);
        self.unknown.clear();
        Ok(true)
    }

    pub fn capture(
        &mut self,
        group: usize,
        row: usize,
        chord: Chord,
        mode: CaptureMode,
    ) -> Result<(), CaptureError> {
        let name = chord
            .config_name()
            .ok_or(CaptureError::Invalid("settings.shortcuts.unsupported"))?;
        let section = &self.groups[group];
        let field = &section.fields[row];
        let scope = section
            .name
            .strip_prefix("keybindings.")
            .ok_or(CaptureError::Invalid("settings.invalid_value"))?;
        let settings = Settings::parse(self.original.as_deref().unwrap_or_default());
        if let Some(other) = settings.keys.conflict(scope, &field.key, chord) {
            return Err(CaptureError::Conflict(chord, other));
        }

        let mut aliases = match field.parse(&field.text) {
            Some(Value::Array(array)) => array,
            Some(Value::String(primary)) => {
                let mut array = toml_edit::Array::new();
                array.push(primary.into_value());
                array
            }
            _ => toml_edit::Array::new(),
        };
        let matches = |v: &Value| v.as_str().and_then(Chord::parse) == Some(chord);
        let input = if mode == CaptureMode::Append {
            if aliases.iter().any(matches) {
                return Err(CaptureError::Invalid("settings.shortcuts.duplicate"));
            }
            aliases.push(name);
            aliases.to_string()
        } else if aliases.len() > 1 {
            for index in (1..aliases.len()).rev() {
                if aliases.get(index).is_some_and(matches) {
                    aliases.remove(index);
                }
            }
            aliases.replace(0, name);
            aliases.to_string()
        } else {
            name
        };
        self.save(group, row, &input).map_err(CaptureError::Invalid)
    }

    pub fn reset_shortcut(&mut self, group: usize, row: usize) -> Result<bool, &'static str> {
        let section = &self.groups[group];
        let key = &section.fields[row].key;
        let [root, scope] = section.path.as_slice() else {
            return Err("settings.invalid_value");
        };
        if !section.is_keybindings() {
            return Err("settings.invalid_value");
        }
        let defaults: DocumentMut = include_str!("default.toml").parse().unwrap();
        let default = defaults[root][scope]
            .get(key)
            .and_then(Item::as_value)
            .ok_or("settings.invalid_value")?;
        let mut next = self.document.clone();
        let Some(table) = next
            .get_mut(root)
            .and_then(|item| item.get_mut(scope))
            .and_then(Item::as_table_like_mut)
        else {
            return Ok(false);
        };
        if table.remove(key).is_none() {
            return Ok(false);
        }
        self.commit(group, row, &display(default), next)?;
        Ok(true)
    }

    pub fn save(&mut self, group: usize, row: usize, input: &str) -> Result<(), &'static str> {
        let section = &self.groups[group];
        let field = &section.fields[row];
        let key = field.key.as_str();
        let mut value = field.parse(input).ok_or("settings.invalid_value")?;
        let mut next = self.document.clone();
        let mut table: &mut dyn TableLike = next.as_table_mut();
        for segment in &section.path {
            if !table.contains_key(segment) {
                let mut child = Table::new();
                child.set_implicit(true);
                table.insert(segment, Item::Table(child));
            }
            table = table
                .get_mut(segment)
                .and_then(Item::as_table_like_mut)
                .ok_or("settings.invalid_value")?;
        }
        if table
            .get(key)
            .is_some_and(|item| item.is_table_like() || item.is_array_of_tables())
        {
            return Err("settings.invalid_value");
        }
        // Validate the edited field in isolation so another table's invalid
        // field with the same name cannot block an extension.
        if section.path.len() == 1 && !matches!(field.kind, Kind::Shortcut) {
            let mut single = DocumentMut::new();
            single[&section.name][key] = Item::Value(value.clone());
            let checked = Settings::parse(&single.to_string());
            if !checked.invalid.is_empty() {
                return Err("settings.invalid_value");
            }
        }
        if let Some(old) = table.get(key).and_then(Item::as_value) {
            *value.decor_mut() = old.decor().clone();
        }
        table.insert(key, Item::Value(value));
        self.commit(group, row, input, next)
    }

    fn commit(
        &mut self,
        group: usize,
        row: usize,
        input: &str,
        next: DocumentMut,
    ) -> Result<(), &'static str> {
        let field = &self.groups[group].fields[row];
        let text = next.to_string();
        let parsed = Settings::parse(&text);
        if let Some(reason) = parsed.warning {
            return Err(reason);
        }
        if matches!(field.kind, Kind::Shortcut)
            && parsed
                .invalid
                .iter()
                .any(|s| s.contains('.') || *s == "keybindings")
        {
            return Err("settings.shortcuts.invalid");
        }
        if read(&self.path)? != self.original {
            return Err("settings.file_changed");
        }
        replace(&self.path, &text).map_err(|_| "settings.save_failed")?;
        self.groups[group].fields[row].text = input.to_owned();
        self.document = next;
        self.original = Some(text);
        Ok(())
    }
}

// Keep the original intact if the write fails, including on a full disk.
fn replace(path: &Path, text: &str) -> io::Result<()> {
    let target = if path.is_symlink() {
        path.canonicalize()?
    } else {
        path.to_owned()
    };
    let parent = target.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut name = target
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let temp = parent.join(name);
    let mut file = fs::File::create_new(&temp)?;
    let result = (|| {
        if let Ok(meta) = target.metadata() {
            file.set_permissions(meta.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locate(editor: &Editor, section: &str, key: &str) -> (usize, usize) {
        let group = editor
            .groups
            .iter()
            .position(|g| g.name == section)
            .unwrap();
        let row = editor.groups[group]
            .fields
            .iter()
            .position(|f| f.key == key)
            .unwrap();
        (group, row)
    }
    fn save(
        editor: &mut Editor,
        section: &str,
        key: &str,
        input: &str,
    ) -> Result<(), &'static str> {
        let (g, r) = locate(editor, section, key);
        editor.save(g, r, input)
    }

    #[test]
    fn list_intervals_round_trip_between_periodic_and_on_demand() {
        let path =
            std::env::temp_dir().join(format!("taskmgr-intervals-{}.toml", std::process::id()));
        let mut editor = Editor::open(Some(&path)).unwrap();
        save(&mut editor, "intervals", "gpus", "on_demand:3s").unwrap();
        editor = Editor::open(Some(&path)).unwrap();
        assert_eq!(
            Settings::load(Some(&path), true).intervals.gpus,
            crate::common::Interval::Foreground(std::time::Duration::from_secs(3))
        );
        assert_eq!(
            save(&mut editor, "intervals", "gpus", "on_demand"),
            Err("settings.invalid_value")
        );
        for key in ["services", "sessions", "startup"] {
            for value in ["5s", "on_demand", "on_demand:3s"] {
                save(&mut editor, "intervals", key, value).unwrap();
                editor = Editor::open(Some(&path)).unwrap();
                let (g, r) = locate(&editor, "intervals", key);
                assert_eq!(editor.groups[g].fields[r].text, value);
            }
        }
        assert_eq!(
            save(&mut editor, "intervals", "system", "on_demand"),
            Err("settings.invalid_value")
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn hides_unknown_keys_and_deletes_them_without_touching_known_fields() {
        let path = std::env::temp_dir().join(format!("taskmgr-groups-{}.toml", std::process::id()));
        fs::write(
            &path,
            r#"
[plugin."a.b"]
enabled = true
[ui]
theme = 'violet'
unknown = 'x'
[keybindings.global]
ghost = 'z'
"#,
        )
        .unwrap();
        let mut editor = Editor::open(Some(&path)).unwrap();
        assert!(editor.groups.iter().all(|g| g.name != "plugin"));
        let (g, r) = locate(&editor, "ui", "theme");
        assert_eq!(editor.groups[g].fields[r].text, "violet");
        assert_eq!(editor.groups[g].fields[r].choices(), super::super::THEMES);
        assert_eq!(
            editor.unknown_keys(),
            ["keybindings.global.ghost", "plugin", "ui.unknown"]
        );
        let (g, r) = locate(&editor, "ui", "process_view");
        let field = &editor.groups[g].fields[r];
        assert_eq!(field.choices().contains(&"apps"), cfg!(windows));
        assert_eq!(field.text, "list");
        editor.save(g, r, "tree").unwrap();
        let before = fs::read_to_string(&path).unwrap();
        assert!(before.contains("plugin") && before.contains("unknown = 'x'"));
        assert_eq!(editor.delete_unknown(), Ok(true));
        let saved = fs::read_to_string(&path).unwrap();
        let file = saved.parse::<toml::Table>().unwrap();
        assert!(file.get("plugin").is_none());
        assert!(file["ui"].get("unknown").is_none());
        assert!(file["keybindings"]["global"].get("ghost").is_none());
        assert_eq!(file["ui"]["theme"].as_str(), Some("violet"));
        assert_eq!(file["ui"]["process_view"].as_str(), Some("tree"));
        assert!(Settings::parse(&saved).warning.is_none());
        assert!(editor.unknown_keys().is_empty());
        assert_eq!(editor.delete_unknown(), Ok(false));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn deleting_unknown_safety_key_restores_valid_safety_configuration() {
        let path = std::env::temp_dir().join(format!("taskmgr-safety-{}.toml", std::process::id()));
        fs::write(&path, "[safety]\nreadonly = true\nextra = false\n").unwrap();
        let mut editor = Editor::open(Some(&path)).unwrap();
        assert_eq!(editor.unknown_keys(), ["safety.extra"]);
        assert!(
            Settings::parse(&fs::read_to_string(&path).unwrap())
                .warning
                .is_some()
        );
        assert_eq!(editor.delete_unknown(), Ok(true));
        let saved = Settings::parse(&fs::read_to_string(&path).unwrap());
        assert!(saved.warning.is_none() && saved.readonly);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn unknown_deletion_requires_an_unchanged_configuration_file() {
        let path = std::env::temp_dir().join(format!("taskmgr-stale-{}.toml", std::process::id()));
        fs::write(&path, "[extra]\na = 1\n").unwrap();
        let mut editor = Editor::open(Some(&path)).unwrap();
        assert_eq!(editor.unknown_keys(), ["extra"]);
        fs::write(&path, "# external change").unwrap();
        assert_eq!(editor.delete_unknown(), Err("settings.file_changed"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "# external change");
        assert_eq!(editor.unknown_keys(), ["extra"]);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn edits_preserve_comments_overrides_and_external_changes() {
        let path = std::env::temp_dir().join(format!("taskmgr-edit-{}.toml", std::process::id()));
        let original = "[history]\npoints = 10 # keep\n[keybindings.global]\nquit = 'z'\n";
        fs::write(&path, original).unwrap();
        let mut editor = Editor::open(Some(&path)).unwrap();
        let (g, r) = locate(&editor, "history", "points");
        assert_eq!(editor.groups[g].fields[r].text, "10");
        assert_eq!(
            save(&mut editor, "intervals", "system", "249ms"),
            Err("settings.invalid_value")
        );
        assert_eq!(
            save(&mut editor, "history", "points", "0"),
            Err("settings.invalid_value")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        save(&mut editor, "history", "points", "25").unwrap();
        save(&mut editor, "safety", "readonly", "true").unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("points = 25 # keep"));
        assert!(saved.contains("quit = 'z'"));
        assert!(Settings::parse(&saved).readonly);
        fs::write(&path, original).unwrap();
        assert_eq!(
            save(&mut editor, "ui", "theme", "amber"),
            Err("settings.file_changed")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        fs::remove_file(path).unwrap();
    }
}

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

// Visit defaults first so user overrides cannot change the expected field type.
fn discover(table: &dyn TableLike, path: &mut Vec<String>, groups: &mut Vec<Group>, user: bool) {
    for (key, item) in table.iter() {
        if let Some(child) = item.as_table_like() {
            path.push(key.to_owned());
            discover(child, path, groups, user);
            path.pop();
            continue;
        }
        let Some(value) = item.as_value() else {
            continue;
        };
        let name = path.join(".");
        let index = groups.iter().position(|g| g.path == *path);
        if let Some(field) = index.and_then(|i| groups[i].fields.iter_mut().find(|f| f.key == key))
        {
            field.text = display(value);
            continue;
        }
        // Both namespaces reject unregistered keys at runtime.
        if user
            && matches!(
                path.first().map(String::as_str),
                Some("safety" | "keybindings")
            )
        {
            continue;
        }
        let kind = match (name.as_str(), key, value) {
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
        let i = index.unwrap_or_else(|| {
            groups.push(Group {
                path: path.clone(),
                name,
                fields: Vec::new(),
            });
            groups.len() - 1
        });
        groups[i].fields.push(Field {
            key: key.to_owned(),
            text: display(value),
            kind,
        });
    }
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
        let original = read(path)?;
        let document: DocumentMut = original
            .as_deref()
            .unwrap_or_default()
            .parse()
            .map_err(|_| "config.syntax")?;
        let defaults: DocumentMut = include_str!("default.toml").parse().unwrap();
        let mut groups = Vec::new();
        discover(defaults.as_table(), &mut vec![], &mut groups, false);
        discover(document.as_table(), &mut vec![], &mut groups, true);
        Ok(Self {
            path: path.to_owned(),
            original,
            document,
            groups,
        })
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
    fn discovers_and_round_trips_new_tables_and_types() {
        let path = std::env::temp_dir().join(format!("taskmgr-groups-{}.toml", std::process::id()));
        fs::write(
            &path,
            r#"
[plugin."a.b"]
enabled = true
weight = 1.25
ids = [1, 2]
date = 2026-01-01
extra = { count = 2 }
[ui]
theme = 'violet'
"#,
        )
        .unwrap();
        let mut editor = Editor::open(Some(&path)).unwrap();
        let (g, r) = locate(&editor, "ui", "theme");
        assert_eq!(editor.groups[g].fields[r].text, "violet");
        assert_eq!(editor.groups[g].fields[r].choices(), super::super::THEMES);
        let (g, r) = locate(&editor, "ui", "process_view");
        let field = &editor.groups[g].fields[r];
        assert_eq!(field.choices().contains(&"apps"), cfg!(windows));
        assert_eq!(field.text, "list");
        editor.save(g, r, "tree").unwrap();
        assert_eq!(
            Settings::load(Some(&path), true).process_view,
            super::super::ProcessMode::Tree
        );
        assert_eq!(
            save(&mut editor, "plugin.a.b", "ids", "bad"),
            Err("settings.invalid_value")
        );
        for (key, input) in [
            ("enabled", "false"),
            ("weight", "2.5"),
            ("ids", "[3, 4]"),
            ("date", "2026-12-01"),
        ] {
            save(&mut editor, "plugin.a.b", key, input).unwrap();
        }
        save(&mut editor, "plugin.a.b.extra", "count", "6").unwrap();
        let file = fs::read_to_string(&path)
            .unwrap()
            .parse::<toml::Table>()
            .unwrap();
        let data = &file["plugin"]["a.b"];
        assert_eq!(data["enabled"].as_bool(), Some(false));
        assert_eq!(data["weight"].as_float(), Some(2.5));
        assert_eq!(data["ids"][1].as_integer(), Some(4));
        assert_eq!(
            data["date"].as_datetime().unwrap().to_string(),
            "2026-12-01"
        );
        assert_eq!(data["extra"]["count"].as_integer(), Some(6));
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

//! One registry for keyboard routing, conflict detection and UI labels.
mod chord;
pub use chord::Chord;
use std::{cell::RefCell, collections::HashMap, sync::LazyLock};
use toml::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Focus {
    Processes = 1,
    Header = 2,
    Performance = 4,
    Services = 8,
    Startup = 16,
    Sessions = 32,
}

const ROWS: u8 = Focus::Processes as u8;
const HEADER: u8 = Focus::Header as u8;
const PERF: u8 = Focus::Performance as u8;
const ALL: u8 =
    ROWS | HEADER | PERF | Focus::Services as u8 | Focus::Startup as u8 | Focus::Sessions as u8;

// Each action is active in one or more mutually exclusive UI contexts.
// Legacy flat settings replace one slot of the default list, if specified.
macro_rules! registry {
    ($($id:ident => $name:literal, $mask:expr $(, legacy = $slot:literal)?;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Binding { $($id),+ }
        const REGISTRY: &[(Binding, &str, u8)] = &[$((Binding::$id, $name, $mask)),+];
        impl Binding {
            fn legacy_slot(self) -> Option<usize> {
                match self {
                    $($(Self::$id => Some($slot),)?)+
                    _ => None,
                }
            }
        }
    }
}
registry! {
    Quit => "global.quit", ALL, legacy = 0;
    Refresh => "global.refresh", ALL, legacy = 0;
    Reload => "global.reload", ALL, legacy = 0;
    Language => "global.language", ALL, legacy = 0;
    Record => "global.record", ALL;
    RecordProcess => "processes.record", ROWS;
    NextTab => "global.next_tab", ALL;
    PrevTab => "global.prev_tab", ALL;
    Up => "list.up", ALL & !HEADER, legacy = 1;
    Down => "list.down", ALL, legacy = 1;
    PageUp => "list.page_up", ALL & !HEADER;
    PageDown => "list.page_down", ALL & !HEADER;
    Home => "list.home", ALL;
    End => "list.end", ALL;
    Filter => "list.filter", ALL & !PERF, legacy = 0;
    Clear => "list.clear", ALL & !PERF;
    Tree => "processes.tree", ROWS, legacy = 0;
    Header => "processes.header", ROWS | HEADER, legacy = 0;
    Descendants => "processes.descendants", ROWS, legacy = 0;
    Kill => "processes.kill", ROWS, legacy = 0;
    KillTree => "processes.kill_tree", ROWS, legacy = 0;
    Detail => "processes.detail", ROWS;
    Fold => "processes.fold", ROWS;
    ColumnLeft => "processes.left", HEADER;
    ColumnRight => "processes.right", HEADER;
    Sort => "processes.sort", HEADER;
    Left => "performance.left", PERF;
    Right => "performance.right", PERF;
    Toggle => "performance.toggle", PERF;
    Service => "services.toggle", Focus::Services as u8;
    Startup => "startup.toggle", Focus::Startup as u8;
}

#[derive(Clone, Debug)]
pub struct Keys(HashMap<Binding, Vec<Chord>>);
static DEFAULTS: LazyLock<Keys> = LazyLock::new(|| {
    let config = include_str!("default.toml").parse::<toml::Table>().unwrap();
    let defaults = &config["keybindings"];
    Keys(
        REGISTRY
            .iter()
            .map(|&(id, path, _)| {
                let (group, name) = path.split_once('.').unwrap();
                (
                    id,
                    parse_value(&defaults[group][name]).expect("invalid default shortcut"),
                )
            })
            .collect(),
    )
});
thread_local! {static ACTIVE:RefCell<Keys>=RefCell::new(DEFAULTS.clone());}

fn parse_value(value: &Value) -> Option<Vec<Chord>> {
    if let Some(s) = value.as_str() {
        return Some(vec![Chord::parse(s)?]);
    }
    let mut result = Vec::new();
    for item in value.as_array()? {
        let key = Chord::parse(item.as_str()?)?;
        if !result.contains(&key) {
            result.push(key)
        }
    }
    (!result.is_empty()).then_some(result)
}

impl Keys {
    pub fn parse(input: Option<&Value>, invalid: &mut Vec<&'static str>) -> Self {
        let mut keys = DEFAULTS.clone();
        let Some(input) = input else { return keys };
        let Some(table) = input.as_table() else {
            invalid.push("keybindings");
            return keys;
        };
        // Flat options from 0.1 retain their implicit navigation, F5 and Delete aliases.
        for (name, value) in table {
            if value.is_table() {
                continue;
            }
            let Some((id, path, index)) = REGISTRY.iter().find_map(|&(id, path, _)| {
                let index = id.legacy_slot()?;
                (path.split_once('.')?.1 == name).then_some((id, path, index))
            }) else {
                invalid.push("keybindings");
                continue;
            };
            let Some(key) = value
                .as_str()
                .filter(|s| s.len() == 1)
                .and_then(Chord::parse)
            else {
                invalid.push(path);
                continue;
            };
            let aliases = keys.0.get_mut(&id).unwrap();
            aliases[index] = key;
        }
        for (group, value) in table {
            let Some(fields) = value.as_table() else {
                continue;
            };
            if !REGISTRY
                .iter()
                .any(|(_, path, _)| path.split_once('.').unwrap().0 == group)
            {
                invalid.push("keybindings");
                continue;
            }
            for (name, value) in fields {
                let Some(&(id, path, _)) = REGISTRY
                    .iter()
                    .find(|(_, path, _)| path.split_once('.') == Some((group, name)))
                else {
                    invalid.push("keybindings");
                    continue;
                };
                if let Some(chords) = parse_value(value) {
                    keys.0.insert(id, chords);
                } else {
                    invalid.push(path);
                    keys.0.insert(id, DEFAULTS.0[&id].clone());
                }
            }
        }
        // Resolve the complete map, so swaps work. Restored defaults can
        // introduce further collisions; each pass removes at least one override.
        loop {
            let mut reset = Vec::new();
            for (i, &(id, path, mask)) in REGISTRY.iter().enumerate() {
                for &(other, other_path, other_mask) in &REGISTRY[..i] {
                    if mask & other_mask != 0
                        && keys.0[&id].iter().any(|k| keys.0[&other].contains(k))
                    {
                        for (action, field) in [(id, path), (other, other_path)] {
                            if keys.0[&action] != DEFAULTS.0[&action]
                                && !reset.contains(&(action, field))
                            {
                                reset.push((action, field));
                            }
                        }
                    }
                }
            }
            if reset.is_empty() {
                break;
            }
            for (id, path) in reset {
                invalid.push(path);
                keys.0.insert(id, DEFAULTS.0[&id].clone());
            }
        }
        keys
    }

    pub fn install(&self) {
        ACTIVE.with(|keys| keys.replace(self.clone()));
    }
}

pub fn resolve(key: Chord, focus: Focus) -> Option<Binding> {
    ACTIVE.with_borrow(|keys| {
        REGISTRY.iter().find_map(|&(id, _, mask)| {
            (mask & focus as u8 != 0 && keys.0[&id].contains(&key)).then_some(id)
        })
    })
}
impl Binding {
    pub fn label(self) -> String {
        ACTIVE.with_borrow(|keys| keys.0[&self][0].label())
    }
    pub fn pair(self, other: Self) -> String {
        let (a, b) = (self.label(), other.label());
        match (a.as_str(), b.as_str()) {
            ("↑", "↓") | ("←", "→") => format!("{a}{b}"),
            ("PgUp", "PgDn") => "PgUp/Dn".into(),
            _ => format!("{a}/{b}"),
        }
    }
}

#[cfg(test)]
mod tests;

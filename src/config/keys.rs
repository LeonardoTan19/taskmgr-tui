//! One registry for keyboard routing, conflict detection and UI labels.
mod chord;
pub use chord::Chord;
use std::{cell::RefCell, collections::HashMap, sync::LazyLock};
use toml::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum Focus {
    Processes = 1,
    Header = 2,
    Performance = 4,
    Services = 8,
    Startup = 16,
    Settings = 32,
    SettingsOption = 64,
    Network = 128,
    Inspector = 256,
    System = 512,
    History = 1024,
}

const INSPECT: u16 = Focus::Inspector as u16;
const ROWS: u16 = Focus::Processes as u16;
const HEADER: u16 = Focus::Header as u16;
const PERF: u16 = Focus::Performance as u16;
const SETTINGS: u16 = Focus::Settings as u16;
const OPTION: u16 = Focus::SettingsOption as u16;
const TABLES: u16 =
    ROWS | HEADER | Focus::Services as u16 | Focus::Startup as u16 | Focus::Network as u16;
const HISTORY: u16 = Focus::History as u16;
const ALL: u16 = INSPECT | SETTINGS | PERF | TABLES | Focus::System as u16 | HISTORY;

const GLOBAL: u16 = ALL | OPTION;

// Each action is active in one or more mutually exclusive UI contexts.
macro_rules! registry {
    ($($id:ident => $name:literal, $mask:expr $(=> $other:ident)? $(, $repeat:ident)?;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Binding { $($id),+ }
        const REGISTRY: &[(Binding, &str, u16)] = &[$((Binding::$id, $name, $mask)),+];
        impl Binding {
            pub fn description(self) -> &'static str {
                match self {
                    $(Self::$id => crate::i18n::tr(concat!("settings.fields.keybindings.", $name)),)+
                }
            }

            pub fn paired(self) -> Option<Self> {
                match self {
                    $($(Self::$id => Some(Self::$other),)?)+
                    _ => None,
                }
            }

            pub fn repeatable(self) -> bool {
                match self {
                    $($(Self::$id => registry!(@flag $repeat),)?)+
                    _ => false,
                }
            }
        }
    };
    (@flag repeat) => { true };
}
registry! {
    Help => "global.help", GLOBAL;
    Quit => "global.quit", GLOBAL;
    Refresh => "global.refresh", GLOBAL;
    Reload => "global.reload", GLOBAL;
    Settings => "global.settings", GLOBAL;
    NextTab => "global.next_tab", GLOBAL;
    PrevTab => "global.prev_tab", GLOBAL;
    HistoryBack => "global.history_back", ALL & !SETTINGS;
    HistoryForward => "global.history_forward", ALL & !SETTINGS;
    Up => "list.up", ALL & !HEADER => Down, repeat;
    Down => "list.down", ALL, repeat;
    PageUp => "list.page_up", ALL & !(HEADER | SETTINGS) => PageDown, repeat;
    PageDown => "list.page_down", ALL & !(HEADER | SETTINGS), repeat;
    Home => "list.home", ALL, repeat;
    End => "list.end", ALL, repeat;
    Filter => "list.filter", TABLES | HISTORY;
    Clear => "list.clear", ALL & !(PERF | SETTINGS | Focus::System as u16);
    Tree => "processes.tree", ROWS;
    Header => "header.toggle", TABLES;
    Descendants => "processes.descendants", ROWS;
    Kill => "processes.kill", ROWS | INSPECT;
    KillTree => "processes.kill_tree", ROWS;
    Inspect => "processes.inspect", ROWS;
    Reveal => "inspector.reveal", INSPECT;
    CopyField => "inspector.copy", INSPECT;
    SectionPrevious => "inspector.previous", INSPECT => SectionNext;
    SectionNext => "inspector.next", INSPECT;
    ShowNetwork => "processes.network", ROWS;
    SystemCopy => "system.copy", Focus::System as u16;
    SystemToggle => "system.toggle", Focus::System as u16;
    ShowChart => "system.chart", Focus::System as u16;
    ToggleUnknownConnections => "network.hide_unknown_connections", Focus::Network as u16;
    ShowOwner => "network.detail", Focus::Network as u16;
    HistoryLeft => "history.left", HISTORY => HistoryRight, repeat;
    HistoryRight => "history.right", HISTORY, repeat;
    HistoryPageLeft => "history.page_left", HISTORY => HistoryPageRight, repeat;
    HistoryPageRight => "history.page_right", HISTORY, repeat;
    HistoryZoomIn => "history.zoom_in", HISTORY => HistoryZoomOut;
    HistoryZoomOut => "history.zoom_out", HISTORY;
    HistoryZoomSelection => "history.zoom_selection", HISTORY;
    HistoryRangeStart => "history.range_start", HISTORY => HistoryRangeEnd;
    HistoryRangeEnd => "history.range_end", HISTORY;
    HistoryMetric => "history.metric", HISTORY => HistoryPrevMetric;
    HistoryPrevMetric => "history.prev_metric", HISTORY;
    HistoryLatest => "history.latest", HISTORY;
    HistoryInspect => "history.inspect", HISTORY;
    HistoryGroup => "history.group", HISTORY;
    HistoryOverlay => "history.overlay", HISTORY;
    Fold => "processes.fold", ROWS;
    FoldAll => "processes.fold_all", ROWS;
    ColumnLeft => "header.left", HEADER => ColumnRight;
    ColumnRight => "header.right", HEADER;
    Sort => "header.sort", HEADER;
    Left => "performance.left", PERF => Right;
    Right => "performance.right", PERF;
    Toggle => "performance.toggle", PERF;
    ToggleSystem => "performance.info", PERF | Focus::System as u16;
    CpuGrid => "performance.grid", PERF;
    Service => "services.toggle", Focus::Services as u16;
    Startup => "startup.toggle", Focus::Startup as u16;
    StartupDetail => "startup.detail", Focus::Startup as u16;
    PrevCategory => "settings.prev_category", SETTINGS => NextCategory;
    NextCategory => "settings.next_category", SETTINGS;
    EditSetting => "settings.edit", SETTINGS;
    BackSetting => "settings.back", SETTINGS;
    PrevOption => "settings.prev_option", OPTION => NextOption;
    NextOption => "settings.next_option", OPTION;
    AddShortcut => "settings.add", SETTINGS;
    ResetShortcut => "settings.reset", SETTINGS;
    ClearHistory => "settings.clear_history", SETTINGS;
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
        for (group, value) in table {
            let Some(fields) = value.as_table() else {
                invalid.push("keybindings");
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
                let Some(&(id, path, mask)) = REGISTRY
                    .iter()
                    .find(|(_, path, _)| path.split_once('.') == Some((group, name)))
                else {
                    invalid.push("keybindings");
                    continue;
                };
                if let Some(chords) = parse_value(value)
                    && !(mask == OPTION && chords.iter().any(|c| c.reserved_in_option()))
                {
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

    // Settings navigation and option editing intentionally reuse shortcuts.
    // Other groups retain the same-group capture check.
    pub fn conflict(&self, group: &str, name: &str, chord: Chord) -> Option<&'static str> {
        let &(id, _, mask) = REGISTRY
            .iter()
            .find(|(_, path, _)| path.split_once('.') == Some((group, name)))?;
        REGISTRY.iter().find_map(|&(other, path, other_mask)| {
            let same_group = group != "settings" && path.split_once('.')?.0 == group;
            (other != id
                && (same_group || mask & other_mask != 0)
                && self.0[&other].contains(&chord))
            .then_some(path)
        })
    }

    pub fn install(&self) {
        ACTIVE.with(|keys| keys.replace(self.clone()));
    }
}

pub fn resolve(key: Chord, focus: Focus) -> Option<Binding> {
    ACTIVE.with_borrow(|keys| {
        REGISTRY.iter().find_map(|&(id, _, mask)| {
            (mask & focus as u16 != 0 && keys.0[&id].contains(&key)).then_some(id)
        })
    })
}
impl Binding {
    pub fn labels(self) -> String {
        ACTIVE.with_borrow(|keys| {
            keys.0[&self]
                .iter()
                .map(|key| key.label())
                .collect::<Vec<_>>()
                .join("/")
        })
    }
    pub fn label(self) -> String {
        ACTIVE.with_borrow(|keys| keys.0[&self][0].label())
    }
    pub fn hint_label(self) -> String {
        self.paired()
            .map_or_else(|| self.label(), |other| self.pair(other))
    }
    fn pair(self, other: Self) -> String {
        let (a, b) = (self.label(), other.label());
        match (a.as_str(), b.as_str()) {
            ("↑", "↓") | ("←", "→") => format!("{a}{b}"),
            ("Shift+←", "Shift+→") => "Shift+←→".into(),
            ("PgUp", "PgDn") => "PgUp/Dn".into(),
            ("Tab", "Shift+Tab") => "Tab".into(),
            _ => format!("{a}/{b}"),
        }
    }
}

#[cfg(test)]
mod tests;

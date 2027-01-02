use crate::common::{Interval, Intervals, LANGUAGE_CHOICES};
pub mod editor;
pub mod keys;
use std::{fs, io, path::Path, time::Duration};
use toml::{Table, Value};

const LANGUAGES: &[&str] = LANGUAGE_CHOICES;
pub const THEMES: &[&str] = &["default", "amber", "violet"];
const PROCESS_VIEWS: &[&str] = if cfg!(windows) {
    &["list", "tree", "apps"]
} else {
    &["list", "tree"]
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProcessMode {
    #[default]
    List,
    Tree,
    Apps,
}

const LEVELS: &[&str] = &["off", "error", "warn", "info", "debug", "trace"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistorySettings {
    pub enabled: bool,
    pub interval_secs: u64,
    pub recent_minutes: u64,
    pub retention_days: u64,
    pub max_size_mb: u64,
    pub downsample_after_days: u64,
    pub process_limit: usize,
    pub record_processes: bool,
    pub record_disk: bool,
    pub record_network: bool,
    pub record_gpu: bool,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_secs: 5,
            recent_minutes: 10,
            retention_days: 30,
            max_size_mb: 2048,
            downsample_after_days: 7,
            process_limit: 20,
            record_processes: true,
            record_disk: true,
            record_network: true,
            record_gpu: true,
        }
    }
}

#[derive(Debug)]
pub struct Settings {
    pub readonly: bool,
    pub confirm: bool,
    explicit_writable: bool,
    pub history_window: Duration,
    pub history_points: usize,
    pub history: HistorySettings,
    pub intervals: Intervals,
    pub background_multiplier: u32,
    pub language: String,
    pub process_view: ProcessMode,
    pub theme: String,
    pub heatmap: bool,
    pub hide_unknown_connections: bool,
    pub keys: keys::Keys,
    pub level: String,
    pub log_dir: String,
    pub retain_days: usize,
    pub warning: Option<&'static str>,
    pub invalid: Vec<&'static str>,
}

impl Settings {
    pub fn load(path: Option<&Path>, explicit: bool) -> Self {
        let Some(path) = path else {
            return Self::fallback("config.path");
        };
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if !explicit && e.kind() == io::ErrorKind::NotFound => Self::parse(""),
            Err(_) => Self::fallback("config.read"),
        }
    }
    pub fn reload(&self, path: Option<&Path>) -> Result<Self, &'static str> {
        let mut next = Self::load(path, true);
        if let Some(reason) = next.warning {
            return Err(reason);
        }
        next.readonly |= self.readonly && !next.explicit_writable;
        Ok(next)
    }
    fn fallback(reason: &'static str) -> Self {
        Self {
            readonly: true,
            warning: Some(reason),
            ..Self::parse("")
        }
    }
    fn parse(text: &str) -> Self {
        let Ok(config) = text.parse::<Table>() else {
            return Self::fallback("config.syntax");
        };
        let defaults = include_str!("default.toml")
            .parse::<Table>()
            .expect("valid defaults");
        let mut invalid = Vec::new();
        let mut get = |section: &'static str, key: &'static str, valid: fn(&Value) -> bool| {
            if let Some(table) = config.get(section) {
                if let Some(value) = table.get(key) {
                    if valid(value) {
                        return value.clone();
                    }
                    invalid.push(key);
                } else if !table.is_table() && !invalid.contains(&section) {
                    invalid.push(section)
                }
            }
            defaults[section][key].clone()
        };
        let positive = |v: &Value| {
            v.as_integer()
                .is_some_and(|n| n > 0 && usize::try_from(n).is_ok())
        };
        let mut clamped = 0;
        let mut clamp = |value: Duration| {
            let min = Duration::from_millis(250);
            clamped += usize::from(value < min);
            value.max(min)
        };
        let mut schedule = |key, valid| {
            let value = get("intervals", key, valid);
            match parse_interval(&value).unwrap() {
                Interval::Periodic(d) => Interval::Periodic(clamp(d)),
                Interval::Foreground(d) => Interval::Foreground(clamp(d)),
                Interval::OnDemand => Interval::OnDemand,
            }
        };
        let list = |v: &Value| parse_interval(v).is_some();
        let services = schedule("services", list);
        let startup = schedule("startup", list);
        let gpus = schedule("gpus", |v| {
            matches!(
                parse_interval(v),
                Some(Interval::Periodic(_) | Interval::Foreground(_))
            )
        });
        let mut periodic =
            |key| clamp(duration(&get("intervals", key, |v| duration(v).is_some())).unwrap());
        let intervals = Intervals {
            system: periodic("system"),
            processes: periodic("processes"),
            disks: periodic("disks"),
            networks: periodic("networks"),
            gpus,
            services,
            startup,
        };
        let background_multiplier = get("intervals", "background_multiplier", |v| {
            v.as_integer()
                .is_some_and(|n| n > 0 && u32::try_from(n).is_ok())
        })
        .as_integer()
        .unwrap() as u32;
        let history_window = duration(&get("history", "window", |v| {
            duration(v).is_some_and(|d| !d.is_zero())
        }))
        .unwrap();
        let history_points = get("history", "points", positive).as_integer().unwrap() as usize;
        let history = HistorySettings {
            enabled: get("history", "enabled", Value::is_bool).as_bool().unwrap(),
            interval_secs: get("history", "interval_secs", |v| {
                v.as_integer().is_some_and(|n| (1..=3600).contains(&n))
            })
            .as_integer()
            .unwrap() as u64,
            recent_minutes: get("history", "recent_minutes", |v| {
                v.as_integer().is_some_and(|n| (1..=1440).contains(&n))
            })
            .as_integer()
            .unwrap() as u64,
            retention_days: get("history", "retention_days", |v| {
                v.as_integer().is_some_and(|n| (1..=3650).contains(&n))
            })
            .as_integer()
            .unwrap() as u64,
            max_size_mb: get("history", "max_size_mb", |v| {
                v.as_integer().is_some_and(|n| (1..=1_048_576).contains(&n))
            })
            .as_integer()
            .unwrap() as u64,
            downsample_after_days: get("history", "downsample_after_days", |v| {
                v.as_integer().is_some_and(|n| (1..=3650).contains(&n))
            })
            .as_integer()
            .unwrap() as u64,
            process_limit: get("history", "process_limit", |v| {
                v.as_integer().is_some_and(|n| (1..=500).contains(&n))
            })
            .as_integer()
            .unwrap() as usize,
            record_processes: get("history", "record_processes", Value::is_bool)
                .as_bool()
                .unwrap(),
            record_disk: get("history", "record_disk", Value::is_bool)
                .as_bool()
                .unwrap(),
            record_network: get("history", "record_network", Value::is_bool)
                .as_bool()
                .unwrap(),
            record_gpu: get("history", "record_gpu", Value::is_bool)
                .as_bool()
                .unwrap(),
        };
        let retain_days = get("logging", "retain_days", positive)
            .as_integer()
            .unwrap() as usize;
        let log_dir = get("logging", "dir", Value::is_str)
            .as_str()
            .unwrap()
            .to_owned();
        let level = get("logging", "level", |v| {
            v.as_str().is_some_and(|s| LEVELS.contains(&s))
        })
        .as_str()
        .unwrap()
        .to_owned();
        let process_view = match get("ui", "process_view", |v| {
            v.as_str().is_some_and(|s| PROCESS_VIEWS.contains(&s))
        })
        .as_str()
        {
            Some("tree") => ProcessMode::Tree,
            Some("apps") => ProcessMode::Apps,
            _ => ProcessMode::List,
        };
        let hide_unknown_connections = get("ui", "hide_unknown_connections", Value::is_bool)
            .as_bool()
            .unwrap();
        let heatmap = get("ui", "heatmap", Value::is_bool).as_bool().unwrap();
        let theme = get("ui", "theme", |v| {
            v.as_str().is_some_and(|s| THEMES.contains(&s))
        })
        .as_str()
        .unwrap()
        .to_owned();
        let language = get("ui", "language", |v| {
            v.as_str().is_some_and(|s| LANGUAGES.contains(&s))
        })
        .as_str()
        .unwrap()
        .to_owned();
        invalid.extend(std::iter::repeat_n("intervals", clamped));
        let keys = keys::Keys::parse(config.get("keybindings"), &mut invalid);
        let safety = config.get("safety");
        let unsafe_config = safety.is_some_and(|s| {
            !s.as_table().is_some_and(|t| {
                t.iter().all(|(k, v)| {
                    matches!(k.as_str(), "readonly" | "confirm_dangerous") && v.is_bool()
                })
            })
        });
        let flag = |key: &str| safety?.get(key)?.as_bool();
        let readonly = flag("readonly");
        Self {
            readonly: unsafe_config || readonly.unwrap_or(false),
            explicit_writable: readonly == Some(false) && !unsafe_config,
            confirm: unsafe_config || flag("confirm_dangerous").unwrap_or(true),
            warning: unsafe_config.then_some("config.safety"),
            intervals,
            background_multiplier,
            history_points,
            history_window,
            history,
            language,
            theme,
            heatmap,
            hide_unknown_connections,
            process_view,
            level,
            log_dir,
            retain_days,
            keys,
            invalid,
        }
    }
}

fn parse_interval(value: &Value) -> Option<Interval> {
    let text = value.as_str()?.trim();
    if text == "on_demand" {
        Some(Interval::OnDemand)
    } else if let Some(period) = text.strip_prefix("on_demand:") {
        parse_duration(period).map(Interval::Foreground)
    } else {
        parse_duration(text).map(Interval::Periodic)
    }
}

fn duration(value: &Value) -> Option<Duration> {
    parse_duration(value.as_str()?)
}
pub fn parse_duration(text: &str) -> Option<Duration> {
    let text = text.trim();
    let (number, factor) = if let Some(n) = text.strip_suffix("ms") {
        (n, 1)
    } else if let Some(n) = text.strip_suffix('s') {
        (n, 1000)
    } else {
        (text.strip_suffix('m')?, 60_000)
    };
    number
        .parse::<u64>()
        .ok()?
        .checked_mul(factor)
        .map(Duration::from_millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_view_is_platform_aware() {
        let parse = |mode: &str| Settings::parse(&format!("[ui]\nprocess_view='{mode}'"));
        assert_eq!(Settings::parse("").process_view, ProcessMode::List);
        assert_eq!(parse("tree").process_view, ProcessMode::Tree);
        assert_eq!(
            parse("apps").process_view,
            if cfg!(windows) {
                ProcessMode::Apps
            } else {
                ProcessMode::List
            }
        );
        assert_eq!(parse("apps").invalid.is_empty(), cfg!(windows));
        assert_eq!(parse("invalid").invalid, ["process_view"]);
    }

    #[test]
    fn on_demand_is_limited_to_lists_and_explicit_periods_are_preserved() {
        let settings = Settings::parse("[intervals]\nservices='10s'\nstartup='60s'");
        assert!(settings.invalid.is_empty());
        assert_eq!(
            settings.intervals.services,
            Interval::Periodic(Duration::from_secs(10))
        );
        assert_eq!(
            settings.intervals.startup,
            Interval::Periodic(Duration::from_secs(60))
        );
        let settings =
            Settings::parse("[intervals]\nservices='on_demand'\nsystem='on_demand'\nstartup='0s'");
        assert_eq!(settings.invalid, ["system", "intervals"]);
        assert_eq!(settings.intervals.services, Interval::OnDemand);
        let custom =
            Settings::parse("[intervals]\nservices='on_demand:7s'\nstartup='on_demand:2m'");
        assert!(custom.invalid.is_empty());
        assert_eq!(
            custom.intervals.services,
            Interval::Foreground(Duration::from_secs(7))
        );
        assert_eq!(
            custom.intervals.startup,
            Interval::Foreground(Duration::from_secs(120))
        );
        assert_eq!(
            settings.intervals.startup,
            Interval::Periodic(Duration::from_millis(250))
        );
    }

    #[test]
    fn clamp_and_default_per_domain() {
        let settings = Settings::parse(
            "[intervals]\nsystem='10ms'\nprocesses='500ms'\ndisks='bad'\nnetworks='1m'\n[history]\npoints=12\n[safety]\nreadonly=true",
        );
        assert_eq!(
            settings.intervals,
            Intervals {
                system: Duration::from_millis(250),
                processes: Duration::from_millis(500),
                disks: Duration::from_secs(2),
                networks: Duration::from_secs(60),
                gpus: Interval::Periodic(Duration::from_secs(1)),
                services: Interval::Foreground(Duration::from_secs(10)),
                startup: Interval::OnDemand,
            }
        );
        assert_eq!(settings.history_points, 12);
        assert!(settings.readonly && !settings.invalid.is_empty());

        let defaults = Settings::parse("");
        assert_eq!(defaults.background_multiplier, 2);
        assert!(defaults.invalid.is_empty());
        for value in ["1", "3", "10"] {
            let settings = Settings::parse(&format!("[intervals]\nbackground_multiplier={value}"));
            assert_eq!(
                settings.background_multiplier,
                value.parse::<u32>().unwrap()
            );
            assert!(settings.invalid.is_empty());
        }
        for value in ["0", "-2", "'2'"] {
            let settings = Settings::parse(&format!("[intervals]\nbackground_multiplier={value}"));
            assert_eq!(settings.background_multiplier, 2);
            assert_eq!(settings.invalid, ["background_multiplier"]);
        }

        let window = Settings::parse("[history]\nwindow='2m'");
        assert_eq!(window.history_window, Duration::from_secs(120));
        assert_eq!(window.history_points, 300);
        assert!(window.warning.is_none());
        for value in ["0s", "bad"] {
            let window = Settings::parse(&format!("[history]\nwindow='{value}'"));
            assert_eq!(window.history_window, Duration::from_secs(60));
            assert!(!window.invalid.is_empty());
        }
    }

    #[test]
    fn malformed_configuration_is_readonly_and_reload_fails_closed() {
        assert!(!Settings::parse("").readonly);
        for text in [
            "[broken",
            "[safety]\nreadonly=2",
            "[safety]\nread_only=false",
        ] {
            let settings = Settings::parse(text);
            assert!(settings.readonly && settings.confirm && settings.warning.is_some());
        }
        use clap::Parser;
        let path = std::env::temp_dir().join(format!("taskmgr-reload-{}.toml", std::process::id()));
        let path = path.as_path();
        fs::File::create_new(path).unwrap();
        let current = Settings::parse("[safety]\nreadonly=true");
        for input in ["[bad", "[safety]\nreadonly=0", "[safety]\nread_only=false"] {
            fs::write(path, input).unwrap();
            assert!(current.reload(Some(path)).is_err());
        }
        fs::write(path, "[ui]\ntheme='amber'\nheatmap=false").unwrap();
        let next = current.reload(Some(path)).unwrap();
        assert!(next.readonly);
        assert_eq!(next.theme, "amber");
        assert!(!next.heatmap);
        fs::write(path, "[safety]\nreadonly=false\nconfirm_dangerous=false").unwrap();
        let mut writable = next.reload(Some(path)).unwrap();
        assert!(!writable.readonly && !writable.confirm);
        writable.apply_cli(&crate::cli::Cli::parse_from([
            "test",
            "--readonly",
            "--lang",
            "zh-CN",
            "--log-level",
            "warn",
        ]));
        assert!(writable.readonly);
        assert_eq!(writable.language, "zh-CN");
        assert_eq!(writable.level, "warn");
        fs::remove_file(path).unwrap();
        assert!(current.reload(Some(path)).is_err());
    }
    #[test]
    fn bad_fields_and_conflicting_keys_fall_back_independently() {
        let settings = Settings::parse(
            "[ui]\ntheme=123\nlanguage='en-US'\n[logging]\nretain_days=0\n[keybindings.list]\nfilter='g'\n[keybindings.processes]\nkill='f'\n[keybindings.global]\nquit='p'\nrefresh=['p','F5']",
        );
        assert_eq!(settings.theme, "default");
        assert!(Settings::parse("[ui]\nheatmap=123").heatmap);
        assert_eq!(settings.language, "en-US");
        assert_eq!(settings.retain_days, 7);
        use keys::Binding;
        assert!(settings.invalid.contains(&"global.quit"));
        settings.keys.install();
        assert_eq!(Binding::Filter.label(), "g");
        assert_eq!(Binding::Quit.label(), "q");
        assert_eq!(Binding::Refresh.label(), "r");
        assert_eq!(Binding::Kill.label(), "f");
        Settings::parse("").keys.install();
    }
}

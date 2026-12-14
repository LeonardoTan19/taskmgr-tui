//! Startup settings for the live process and performance views.
use std::{fs, io, path::Path, time::Duration};
use toml::{Table, Value};

#[derive(Debug)]
pub struct Settings {
    pub readonly: bool,
    pub history_points: usize,
    pub intervals: [Duration; 5],
    pub warning: Option<String>,
}

impl Settings {
    pub fn load(path: Option<&Path>, explicit: bool) -> Self {
        let Some(path) = path else {
            return Self::fallback("无法定位配置文件");
        };
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if !explicit && e.kind() == io::ErrorKind::NotFound => Self::parse(""),
            Err(_) => Self::fallback("无法读取配置文件"),
        }
    }

    fn fallback(reason: &str) -> Self {
        Self {
            readonly: true,
            warning: Some(format!("{reason}，已使用默认配置并强制只读")),
            ..Self::parse("")
        }
    }

    fn parse(text: &str) -> Self {
        let Ok(config) = text.parse::<Table>() else {
            return Self::fallback("配置文件格式错误");
        };
        let defaults = include_str!("default.toml")
            .parse::<Table>()
            .expect("valid defaults");
        let mut warning = None;
        let intervals = ["system", "processes", "disks", "networks", "gpus"].map(|key| {
            let default = duration(&defaults["intervals"][key]).expect("valid interval");
            let Some(table) = config.get("intervals") else {
                return default;
            };
            let Some(table) = table.as_table() else {
                warning = Some("intervals 配置无效，使用默认采样周期".into());
                return default;
            };
            let Some(value) = table.get(key) else {
                return default;
            };
            match duration(value) {
                Some(d) if d >= Duration::from_millis(250) => d,
                Some(_) => {
                    warning = Some(format!("{key} 采样周期已调整到 250ms"));
                    Duration::from_millis(250)
                }
                None => {
                    warning = Some(format!("{key} 采样周期无效，使用默认值"));
                    default
                }
            }
        });
        let history_points = config
            .get("history")
            .unwrap_or(&defaults["history"])
            .get("points")
            .and_then(Value::as_integer)
            .filter(|n| *n > 0)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or_else(|| {
                warning = Some("历史点数无效，使用默认值".into());
                defaults["history"]["points"].as_integer().unwrap() as usize
            });
        let safety = config
            .get("safety")
            .unwrap_or(&defaults["safety"])
            .as_table();
        let readonly = match safety {
            Some(t)
                if t.iter().all(|(k, v)| {
                    matches!(k.as_str(), "readonly" | "confirm_dangerous") && v.is_bool()
                }) =>
            {
                t.get("readonly").and_then(Value::as_bool).unwrap_or(false)
            }
            _ => {
                warning = Some("安全配置无效，已强制只读".into());
                true
            }
        };
        Self {
            readonly,
            history_points,
            intervals,
            warning,
        }
    }
}

fn duration(value: &Value) -> Option<Duration> {
    let text = value.as_str()?.trim();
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
    fn clamp_and_default_per_domain() {
        let settings = Settings::parse(
            "[intervals]\nsystem='10ms'\nprocesses='500ms'\ndisks='bad'\nnetworks='1m'\n[history]\npoints=12\n[safety]\nreadonly=true",
        );
        assert_eq!(
            settings.intervals.map(|d| d.as_millis()),
            [250, 500, 2000, 60_000, 1000]
        );
        assert_eq!(settings.history_points, 12);
        assert!(settings.readonly && settings.warning.is_some());
    }

    #[test]
    fn malformed_configuration_is_readonly() {
        assert!(!Settings::parse("").readonly);
        for text in [
            "[broken",
            "[safety]\nreadonly=2",
            "[safety]\nread_only=false",
        ] {
            let settings = Settings::parse(text);
            assert!(settings.readonly && settings.warning.is_some());
        }
    }
}

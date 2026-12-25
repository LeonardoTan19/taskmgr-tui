use crate::config::Settings;
use std::path::{Path, PathBuf};
use std::{
    fs::{self, File},
    io::{self, Write},
};
use time::{Date, OffsetDateTime, macros::format_description};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{
    EnvFilter, Registry, layer::SubscriberExt, reload, util::SubscriberInitExt,
};

pub struct Log {
    filter: reload::Handle<EnvFilter, Registry>,
    _guard: WorkerGuard,
}
fn directory() -> Option<PathBuf> {
    #[cfg(windows)]
    let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    #[cfg(target_os = "linux")]
    let root = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/state")))?;
    Some(root.join("taskmgr-tui/logs"))
}
impl Log {
    pub fn start(settings: &Settings) -> Option<Self> {
        let dir = if settings.log_dir.is_empty() {
            directory()?
        } else {
            PathBuf::from(&settings.log_dir)
        };
        let file =
            DailyLog::open(dir, settings.retain_days, OffsetDateTime::now_utc().date()).ok()?;
        let (writer, guard) = tracing_appender::non_blocking(file);
        let (layer, filter) = reload::Layer::new(EnvFilter::try_new(&settings.level).ok()?);
        tracing_subscriber::registry()
            .with(layer)
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(writer),
            )
            .try_init()
            .ok()?;
        Some(Self {
            filter,
            _guard: guard,
        })
    }
    pub fn apply(&self, settings: &Settings, path: Option<&Path>) {
        if let Ok(filter) = EnvFilter::try_new(&settings.level) {
            let _ = self.filter.reload(filter);
        }
        tracing::info!(
            version=env!("CARGO_PKG_VERSION"), ?path,
            readonly=settings.readonly, confirm=settings.confirm,
            language=crate::i18n::locale(), theme=settings.theme,
            intervals=?settings.intervals,
            background_multiplier=settings.background_multiplier,
            history_points=settings.history_points,
            window=?settings.history_window, "configuration applied"
        );
        if let Some(reason) = settings.warning {
            tracing::warn!(reason, "configuration rejected")
        }
        for field in &settings.invalid {
            tracing::warn!(field, "invalid setting or key conflict; using fallback")
        }
    }
}

// Run rotation on the appender worker. A file-count limit would also prune
// today's log on restart and could delete unrelated files in a shared dir.
struct DailyLog {
    dir: PathBuf,
    keep: usize,
    day: Date,
    file: File,
}

impl DailyLog {
    fn open(dir: PathBuf, keep: usize, day: Date) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let file = File::options()
            .create(true)
            .append(true)
            .open(dir.join(format!("taskmgr-tui.{day}.log")))?;
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let filename = entry.file_name();
                let Some(date) = filename
                    .to_str()
                    .and_then(|s| s.strip_prefix("taskmgr-tui."))
                    .and_then(|s| s.strip_suffix(".log"))
                else {
                    continue;
                };
                let Ok(date) = Date::parse(date, format_description!("[year]-[month]-[day]"))
                else {
                    continue;
                };
                if (day - date).whole_days() >= keep as i64
                    && entry.file_type().is_ok_and(|t| t.is_file())
                {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(Self {
            dir,
            keep,
            day,
            file,
        })
    }
}
impl Write for DailyLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let today = OffsetDateTime::now_utc().date();
        if self.day != today {
            *self = Self::open(self.dir.clone(), self.keep, today)?;
        }
        self.file.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[test]
fn rotation_keeps_today_and_ignores_unrelated_files() {
    let dir = std::env::temp_dir().join(format!("taskmgr-logs-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let day = OffsetDateTime::now_utc().date();
    let yesterday = day.previous_day().unwrap();
    drop(DailyLog::open(dir.clone(), 1, yesterday).unwrap());
    let other = dir.join("taskmgr-tui.other.log");
    fs::write(&other, "unrelated").unwrap();
    for _ in 0..2 {
        let mut log = DailyLog::open(dir.clone(), 1, day).unwrap();
        writeln!(log, "message").unwrap();
    }
    assert!(!dir.join(format!("taskmgr-tui.{yesterday}.log")).exists());
    assert_eq!(fs::read_to_string(other).unwrap(), "unrelated");
    assert_eq!(
        fs::read_to_string(dir.join(format!("taskmgr-tui.{day}.log"))).unwrap(),
        "message\nmessage\n"
    );
    fs::remove_dir_all(dir).unwrap();
}

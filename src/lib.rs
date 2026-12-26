#[macro_use]
mod i18n;
rust_i18n::i18n!("src/locales", fallback = "en-US");
mod app;
mod cli;
mod collect;
mod commands;
mod common;
mod config;
mod core;
mod events;
mod logging;
#[cfg(not(feature = "query"))]
mod query;
#[cfg(feature = "query")]
pub mod query;
#[cfg(feature = "query")]
pub use crate::{
    collect::{DomainView, Snapshot},
    core::{
        Endpoint, EndpointRow, Entry, EntryStatus, Owner, ProcessField, ProcessKey, ProcessRow,
        Protocol, ServiceState, SessionState,
    },
    sources::endpoints::sample as sample_endpoints,
};
mod record;
mod replay;
mod sources;
mod terminal;
mod ui;

#[doc(hidden)]
pub use ui::preview;

use color_eyre::eyre::{Result, eyre};

/// Unstable adapters for this repository's Criterion targets.
#[cfg(feature = "bench")]
pub mod bench {
    pub use crate::collect::{DomainView, SampleState, Snapshot, Store, history::Project};
    pub use crate::config::ProcessMode;
    pub use crate::core::{Domain, ProcessKey, ProcessRow, SystemInfo};
    pub use crate::ui::{
        PageAction, PageCtx, Pages, PerformanceAction, ProcessSort, ProcessView, chart_points,
    };
}

pub fn run() -> Result<()> {
    color_eyre::install()?;
    let cli = cli::Cli::parse();
    let explicit = cli.config.is_some();
    let path = cli.config.clone().or_else(sources::config_path);
    let mut settings = config::Settings::load(path.as_deref(), explicit);
    settings.apply_cli(&cli);
    i18n::select(&settings.language);
    let log = logging::Log::start(&settings);
    if let Some(log) = &log {
        log.apply(&settings, path.as_deref())
    }

    if let Some(cli::Command::Record(options)) = cli.command {
        return Ok(record::headless::run(
            &settings,
            options,
            sources::interrupt()?,
        )?);
    }

    let mut playback = match &cli.command {
        Some(cli::Command::Replay(options)) => {
            let mut playback = replay::Playback::open(options)?;
            if options.summary || options.csv.is_some() {
                return Ok(playback.report(options.csv.as_deref())?);
            }
            Some(playback)
        }
        _ => None,
    };

    // Worker panics are isolated locally. Printing a panic report while the
    // alternate screen is active would corrupt it, even for a caught panic.
    let previous = std::panic::take_hook();
    let ui = std::thread::current().id();
    static TRACE: std::sync::OnceLock<std::backtrace::Backtrace> = std::sync::OnceLock::new();
    std::panic::set_hook(Box::new(move |_| {
        if std::thread::current().id() == ui {
            let _ = TRACE.set(std::backtrace::Backtrace::force_capture());
        }
    }));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut session = terminal::init(playback.is_none())?;
        if let Some(playback) = &mut playback {
            return playback.run(&mut session);
        }
        app::run(&mut session, settings, &cli, path.as_deref(), log.as_ref())
    }));
    std::panic::set_hook(previous);
    match result {
        Ok(status) => Ok(status?),
        Err(payload) => {
            if let Some(trace) = TRACE.get() {
                tracing::error!(%trace,"fatal UI panic")
            }
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("未知错误");
            Err(eyre!("界面异常退出：{message}"))
        }
    }
}

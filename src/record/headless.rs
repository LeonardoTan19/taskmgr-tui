use super::{Recorder, Target};
use crate::{
    collect::{Sampler, SamplingConfig},
    config::{Settings, parse_duration},
    core::ProcessRow,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

#[derive(clap::Args)]
pub struct Options {
    #[arg(long, value_parser = positive)]
    interval: Option<Duration>,
    #[arg(long)]
    output: Option<PathBuf>,
    #[arg(long, value_parser = positive)]
    duration: Option<Duration>,
    #[arg(long, conflicts_with = "process_name")]
    process: Option<u32>,
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    process_name: Option<String>,
}
fn positive(s: &str) -> Result<Duration, String> {
    parse_duration(s)
        .filter(|d| !d.is_zero())
        .ok_or_else(|| "expected a positive duration (ms, s, m)".to_owned())
}

impl Options {
    fn select(&self, rows: &[ProcessRow]) -> io::Result<Target> {
        let row = rows
            .iter()
            .filter(|r| {
                !r.exited
                    && (self.process == Some(r.key.pid)
                        || self.process_name.as_ref().is_some_and(|n| {
                            &r.name == n
                                || r.metrics
                                    .as_ref()
                                    .and_then(|m| m.exe.as_ref())
                                    .and_then(|p| Path::new(p).file_name())
                                    .is_some_and(|f| f == n.as_str())
                        }))
            })
            .max_by_key(|r| (r.key.start_time, r.instance))
            .ok_or_else(|| io::Error::other("Process not found"))?;
        Target::bind(row).ok_or_else(|| io::Error::other("Cannot verify process instance"))
    }
}
pub fn run(
    settings: &Settings,
    options: Options,
    interrupted: impl Fn() -> bool,
) -> io::Result<()> {
    if let Some(reason) = settings.warning {
        eprintln!(
            "{} · {}",
            crate::i18n::tr(reason),
            crate::i18n::tr("config.readonly_enforced")
        );
    }
    if !settings.invalid.is_empty() {
        eprintln!(
            "{} · {}",
            crate::i18n::tr("config.invalid"),
            settings.invalid.join(", ")
        );
    }
    let mut intervals = settings.intervals;
    if let Some(interval) = options.interval {
        intervals = crate::common::Intervals {
            system: interval,
            processes: interval,
            disks: interval,
            networks: interval,
            gpus: crate::common::Interval::Periodic(interval),
            ..intervals
        };
    }
    let process = options.process.is_some() || options.process_name.is_some();
    let (tx, rx) = mpsc::sync_channel(1);
    let sampler = Sampler::headless(
        SamplingConfig {
            intervals,
            background_multiplier: settings.background_multiplier,
        },
        process.then_some(tx),
        options.process,
    )?;
    let result = (|| {
        let target = if process {
            let view = loop {
                if interrupted() {
                    return Ok(());
                }
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(view) => break view.processes,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => return Err(io::Error::other("Process sampler stopped")),
                }
            };
            let rows = view.data.ok_or_else(|| {
                io::Error::other(format!("Process sampling failed: {:?}", view.state))
            })?;
            Some(options.select(&rows)?)
        } else {
            None
        };
        let mut rec = Recorder::start(
            &sampler,
            settings,
            target,
            options.output,
            options.interval.unwrap_or(settings.record_interval),
            options.duration,
        )?;
        eprintln!(
            "{} · {}",
            crate::i18n::tr("recording.active"),
            crate::common::clean_name(&rec.path.to_string_lossy())
        );
        while !rec.finished() && !interrupted() {
            thread::sleep(Duration::from_millis(25));
        }
        rec.stop()?;
        eprintln!("{}", msg!("recording.samples_saved", count = rec.samples()));
        Ok(())
    })();
    sampler.stop();
    result
}

#[test]
fn newest_exact_match_by_executable_or_name_must_be_verifiable() {
    use crate::core::{ProcessKey, ProcessMetrics};
    let options = Options {
        interval: None,
        duration: None,
        output: None,
        process: None,
        process_name: Some("game".into()),
    };
    let row = |pid, name: &str, exe: &str| ProcessRow {
        key: ProcessKey {
            pid,
            start_time: pid.into(),
        },
        user: None,
        parent: None,
        can_terminate: false,
        exited: false,
        name: name.into(),
        cpu_percent: None,
        memory_bytes: 0,
        instance: Some(pid.into()),
        metrics: Some(Box::new(ProcessMetrics {
            exe: Some(exe.into()),
            ..Default::default()
        })),
    };
    let mut rows = [
        row(1, "game", "other"),
        row(2, "short", "/opt/game"),
        row(3, "gameplay", "/opt/game-helper"),
    ];
    let target = options.select(&rows).unwrap();
    let session = super::format::Session::new(&Default::default(), Some(target));
    assert_eq!(session.header(Duration::from_secs(1))["target"]["pid"], 2);
    rows[1].instance = None;
    assert!(options.select(&rows).is_err());
}

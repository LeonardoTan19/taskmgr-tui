use crate::core::{Entry, EntryStatus, SourceError, StartupInfo};
#[cfg(windows)]
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Record {
    Missing {
        missing: String,
    },
    Scheduled {
        enabled: bool,
        #[serde(flatten)]
        task: Task,
    },
    Packaged {
        state: Option<i32>,
        #[serde(flatten)]
        task: Task,
    },
}

#[derive(serde::Deserialize)]
struct Task {
    name: String,
    path: String,
    command: String,
    context: String,
}

#[cfg(all(test, windows))]
static LAUNCHES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(windows)]
pub(super) fn collect(rows: &mut Vec<Entry>) -> Result<(), SourceError> {
    let root = std::env::var_os("SystemRoot").ok_or(SourceError::Unavailable)?;
    let exe =
        std::path::PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut child = Command::new(exe)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("tasks.ps1"),
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(crate::sources::io_error)?;
    #[cfg(test)]
    LAUNCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pipe = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let read = pipe.take(8 * 1024 * 1024).read_to_end(&mut out);
        let _ = tx.send(read.map(|_| out));
    });
    let deadline = Instant::now() + Duration::from_secs(8);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(if result.is_err() {
                    SourceError::Io
                } else {
                    SourceError::Timeout
                });
            }
        }
    };
    let output = rx
        .recv_timeout(Duration::from_secs(1))
        .map_err(|_| SourceError::Timeout)?
        .map_err(crate::sources::io_error)?;
    // A slow package query must not discard completed scheduled tasks.
    let parsed = parse(&String::from_utf8_lossy(&output), rows);
    let status = status?;
    parsed?;
    if status.success() && output.len() < 8 * 1024 * 1024 {
        Ok(())
    } else {
        Err(SourceError::Unavailable)
    }
}

fn parse(output: &str, rows: &mut Vec<Entry>) -> Result<(), SourceError> {
    let mut result = Ok(());
    for line in output.lines() {
        let Ok(record) = serde_json::from_str::<Record>(line.trim_start_matches('\u{feff}')) else {
            result = Err(SourceError::Io);
            continue;
        };
        let (task, source, scope, enabled, reason) = match record {
            Record::Missing { missing } => {
                rows.push(Entry::missing(missing, SourceError::Unavailable));
                continue;
            }
            Record::Scheduled { enabled, task } => (
                task,
                "TaskScheduler",
                "machine",
                Some(enabled),
                "startup.reason.task",
            ),
            Record::Packaged { state, task } => {
                // StartupTaskState includes user and policy overrides.
                let enabled = match state {
                    Some(0 | 1 | 3) => Some(false),
                    Some(2 | 4) => Some(true),
                    _ => None,
                };
                (
                    task,
                    "StartupTask",
                    "user",
                    enabled,
                    "startup.reason.package",
                )
            }
        };
        rows.push(Entry {
            name: task.name,
            detail: task.path,
            change: None,
            status: EntryStatus::Startup(Box::new(StartupInfo {
                source,
                scope,
                state: StartupInfo::state(enabled),
                command: task.command,
                context: task.context,
                reason: Some(reason),
            })),
        });
    }
    result
}

#[cfg(windows)]
#[test]
#[ignore = "run alone on Windows with real process sampling and PowerShell"]
fn default_process_page_skips_startup_powershell() {
    use crate::{
        collect::{Sampler, SamplingConfig, Snapshot},
        config::Settings,
        core::Domain,
    };
    use std::sync::atomic::Ordering;

    let settings = Settings::load(None, false);
    let sampling = SamplingConfig {
        intervals: settings.intervals,
        background_multiplier: settings.background_multiplier,
    };
    let points = settings.history_points;
    let sampler = Sampler::start(sampling, points).unwrap();
    let store = sampler.store();
    let switch = |page| sampler.configure(sampling, points, page, false, true, (None, false));
    let idle = || {
        let before = store.view().processes.sampled_at;
        std::thread::sleep(Duration::from_secs(5));
        assert_ne!(store.view().processes.sampled_at, before);
        assert!(sampler.stopped().next().is_none());
    };

    idle();
    assert_eq!(LAUNCHES.load(Ordering::Relaxed), 0);
    switch(Domain::Startup);
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut frame = Snapshot::default();
    loop {
        store.update_frame(&mut frame, Domain::Startup, Duration::ZERO);
        if frame.startup.sampled_at.is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "startup sample timed out");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(LAUNCHES.load(Ordering::Relaxed), 1);
    switch(Domain::Processes);
    idle();
    sampler.stop();
    assert_eq!(LAUNCHES.load(Ordering::Relaxed), 1);
}

#[test]
fn tasks_are_read_only_and_keep_account_and_triggers() {
    let mut rows = Vec::new();
    parse(r#"{"name":"测试","path":"\\A\\测试","enabled":false,"command":"cmd /c test","context":"Account=demo State=Disabled Triggers=Logon, Calendar"}"#,&mut rows).unwrap();
    let task = rows[0].startup_info().unwrap();
    assert_eq!(task.state, "disabled");
    assert!(task.context.contains("Logon, Calendar"));
    assert!(rows[0].change.is_none());
    assert_eq!(rows[0].detail, r"\A\测试");
}

#[test]
fn missing_scheduler_does_not_hide_user_disabled_package_tasks() {
    let mut rows = Vec::new();
    parse(
        r#"{"missing":"TaskScheduler"}
{"name":"Demo","path":"Example.App/Login","state":1,"command":"demo.exe","context":"TaskId=Login"}"#,
        &mut rows,
    ).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(matches!(rows[0].status, EntryStatus::Missing(_)));
    assert_eq!(rows[1].startup_info().unwrap().source, "StartupTask");
    assert_eq!(rows[1].status.code(), "disabled");
    assert!(rows[1].change.is_none());
}

#[test]
fn command_search_is_independent_of_the_display_name() {
    use crate::query::Query;
    let mut rows = Vec::new();
    parse(
        r#"{"name":"Backup","path":"Login","enabled":false,"command":"worker.exe --quiet","context":"Logon"}"#,
        &mut rows,
    ).unwrap();
    let row = &rows[0];
    assert_eq!(row.startup_info().unwrap().source, "TaskScheduler");
    assert!(row.change.is_none());
    for query in [
        "status=disabled",
        "WORKER",
        "command:worker.exe",
        "context:logon",
    ] {
        assert!(Query::new(query).matches(row), "{query}");
    }
    assert!(!Query::new("name:worker").matches(row));
    assert!(!Query::new("command:backup").matches(row));
}

#[test]
fn unknown_package_state_is_not_assumed_enabled() {
    for (state, status) in [
        ("null", "unknown"),
        ("9", "unknown"),
        ("0", "disabled"),
        ("2", "enabled"),
        ("3", "disabled"),
        ("4", "enabled"),
    ] {
        let mut rows = Vec::new();
        let line = format!(
            r#"{{"name":"App","path":"App/Task","state":{state},"command":"","context":""}}"#
        );
        parse(&line, &mut rows).unwrap();
        assert_eq!(rows[0].status.code(), status);
    }
}

#[test]
fn invalid_task_does_not_hide_later_entries() {
    let mut rows = Vec::new();
    let result = parse(
        r#"broken
{"name":"App","path":"App/Task","state":1,"command":"","context":""}"#,
        &mut rows,
    );
    assert_eq!(result, Err(SourceError::Io));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status.code(), "disabled");
}

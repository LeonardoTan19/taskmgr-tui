use crate::core::{Entry, EntryStatus, SourceError, StartupInfo};
#[cfg(windows)]
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(serde::Deserialize)]
struct Task {
    name: String,
    path: String,
    enabled: bool,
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
        let mut out = String::new();
        let _ = tx.send(
            pipe.take(8 * 1024 * 1024)
                .read_to_string(&mut out)
                .map(|_| out),
        );
    });
    let deadline = Instant::now() + Duration::from_secs(8);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if result.is_err() {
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
    parse(&output, rows)?;
    match status.code() {
        Some(0) if output.len() < 8 * 1024 * 1024 => Ok(()),
        Some(2) => Err(SourceError::Denied),
        _ => Err(SourceError::Unavailable),
    }
}

fn parse(output: &str, rows: &mut Vec<Entry>) -> Result<(), SourceError> {
    for line in output.lines() {
        let task: Task = serde_json::from_str(line.trim_start_matches('\u{feff}'))
            .map_err(|_| SourceError::Io)?;
        rows.push(Entry {
            name: task.name,
            detail: task.path,
            change: None,
            status: EntryStatus::Startup(Box::new(StartupInfo {
                source: "TaskScheduler",
                scope: "machine",
                state: StartupInfo::state(Some(task.enabled)),
                command: task.command,
                context: task.context,
                reason: Some("startup.reason.task"),
            })),
        });
    }
    Ok(())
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

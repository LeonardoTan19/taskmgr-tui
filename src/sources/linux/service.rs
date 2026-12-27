use crate::sources::{Change, Entries, Entry, SourceError, io_error, remaining_ms};
use std::{
    io::{ErrorKind, Read},
    os::fd::AsRawFd,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) fn systemctl(args: &[&str], deadline: Instant) -> Result<String, SourceError> {
    remaining_ms(deadline)?;
    let child = Command::new("systemctl")
        .env("LC_ALL", "C")
        .args(["--no-pager", "--no-legend", "--plain", "--no-ask-password"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io_error)?;
    capture(child, deadline)
}

// Drain both pipes fairly. There is only one reader, so a single read
// after POLLIN or POLLHUP cannot block waiting for another chunk.
fn capture(mut child: std::process::Child, deadline: Instant) -> Result<String, SourceError> {
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let mut pipes = [stdout.as_raw_fd(), stderr.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut buf = [0u8; 16384];
    let result = (|| loop {
        let timeout = remaining_ms(deadline)?;
        if pipes.iter().all(|p| p.fd < 0) {
            if let Some(status) = child.try_wait().map_err(io_error)? {
                return if status.success() {
                    Ok(String::from_utf8(out)
                        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
                } else {
                    Err(classify(&String::from_utf8_lossy(&err)))
                };
            }
            // A child may close both streams before it exits.
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        // SAFETY: both pollfd entries remain writable for this call.
        if unsafe { libc::poll(pipes.as_mut_ptr(), pipes.len() as _, timeout as i32) } < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err(io_error(e));
        }
        for (index, pipe) in pipes.iter_mut().enumerate() {
            if pipe.revents == 0 {
                continue;
            }
            if pipe.revents & (libc::POLLERR | libc::POLLNVAL) != 0 {
                return Err(SourceError::Io);
            }
            let (read, data) = if index == 0 {
                (stdout.read(&mut buf), &mut out)
            } else {
                (stderr.read(&mut buf), &mut err)
            };
            match read {
                Ok(0) => pipe.fd = -1,
                Ok(n) => data.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_error(e)),
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn classify(message: &str) -> SourceError {
    let message = message.to_ascii_lowercase();
    if [
        "denied",
        "authentication",
        "not authorized",
        "not permitted",
    ]
    .iter()
    .any(|s| message.contains(s))
    {
        SourceError::Denied
    } else if message.contains("bus") || message.contains("not been booted") {
        SourceError::Unavailable
    } else {
        SourceError::Io
    }
}

fn service_status(active: &str, sub: &str) -> crate::core::EntryStatus {
    use crate::core::{EntryStatus, ServiceState::*};
    let native = format!("{active}/{sub}");
    let state = match (active, sub) {
        ("active", "running") => Running,
        ("active", _) => Active,
        ("inactive", _) => Stopped,
        ("failed", _) => Failed,
        ("activating", _) => Starting,
        ("deactivating", _) => Stopping,
        ("reloading" | "refreshing", _) => Transition,
        _ => return EntryStatus::Native(native),
    };
    EntryStatus::Service {
        state,
        native: Some(native),
    }
}

fn parse(text: &str) -> Entries {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next().ok_or(SourceError::Io)?;
            let loaded = fields.next() == Some("loaded");
            let status = fields.next().ok_or(SourceError::Io)?;
            let sub = fields.next().ok_or(SourceError::Io)?;
            let change =
                (loaded && matches!(status, "active" | "inactive" | "failed")).then(|| {
                    Change::Service {
                        name: name.into(),
                        start: status != "active",
                    }
                });
            Ok(Entry {
                name: name.into(),
                status: service_status(status, sub),
                detail: fields.collect::<Vec<_>>().join(" "),
                change,
            })
        })
        .collect()
}
pub fn services() -> Entries {
    parse(&systemctl(
        &["list-units", "--type=service", "--all", "--full"],
        Instant::now() + Duration::from_secs(5),
    )?)
}
pub(in crate::sources) fn set(
    name: &str,
    start: bool,
    deadline: Instant,
) -> Result<(), SourceError> {
    let state = || {
        systemctl(
            &["show", "--property=ActiveState", "--value", "--", name],
            deadline,
        )
    };
    if !matches!(
        (start, state()?.trim()),
        (true, "inactive" | "failed") | (false, "active")
    ) {
        return Err(SourceError::Changed);
    }
    systemctl(
        &[if start { "start" } else { "stop" }, "--", name],
        deadline,
    )?;
    match (start, state()?.trim()) {
        (true, "active") | (false, "inactive") => Ok(()),
        _ => Err(SourceError::Io),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_drains_large_pipes_and_observes_deadlines() {
        let run = |script: &str, limit| {
            let child = Command::new("sh")
                .args(["-c", script])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            capture(child, Instant::now() + limit)
        };
        let limit = Duration::from_secs(5);
        let out = run(
            "head -c 200000 /dev/zero >&2; head -c 200000 /dev/zero",
            limit,
        )
        .unwrap();
        assert_eq!(out.len(), 200000);
        assert_eq!(
            run("echo denied >&2; exit 1", limit),
            Err(SourceError::Denied)
        );
        assert_eq!(
            run("exec sleep 5", Duration::from_millis(20)),
            Err(SourceError::Timeout)
        );
    }

    #[test]
    fn service_states_preserve_native_text_and_action_eligibility() {
        use crate::core::{EntryStatus, ServiceState::*};
        for (active, sub, state, start) in [
            ("active", "running", Running, Some(false)),
            ("active", "exited", Active, Some(false)),
            ("inactive", "dead", Stopped, Some(true)),
            ("failed", "failed", Failed, Some(true)),
            ("activating", "start", Starting, None),
            ("deactivating", "stop", Stopping, None),
            ("reloading", "reload", Transition, None),
        ] {
            let row = parse(&format!("demo.service loaded {active} {sub} Demo"))
                .unwrap()
                .remove(0);
            assert_eq!(
                row.status,
                EntryStatus::Service {
                    state,
                    native: Some(format!("{active}/{sub}"))
                }
            );
            assert_eq!(
                row.change,
                start.map(|start| Change::Service {
                    name: "demo.service".into(),
                    start
                })
            );
        }
        let row = parse("demo.service loaded future new Demo")
            .unwrap()
            .remove(0);
        assert_eq!(row.status, EntryStatus::Native("future/new".into()));
        assert!(row.change.is_none());
    }

    #[test]
    fn parse_states_and_permissions() {
        let rows = parse(include_str!("../../../tests/fixtures/systemctl.txt")).unwrap();
        assert_eq!(rows[0].detail, "Accounts Service");
        assert!(rows[3].change.is_none());
        assert!(parse("malformed").is_err());
        assert!(parse("").unwrap().is_empty());
        assert!(matches!(
            rows[0].change,
            Some(Change::Service { start: false, .. })
        ));
        assert!(rows[1].change.is_none());
        assert!(matches!(
            rows[2].change,
            Some(Change::Service { start: true, .. })
        ));
        assert_eq!(
            classify("Interactive authentication required."),
            SourceError::Denied
        );
        assert_eq!(
            classify("Failed to connect to bus"),
            SourceError::Unavailable
        );
    }
}

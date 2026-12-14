use super::{Change, Entries, Entry, SourceError, io_error, remaining_ms};
use std::{
    io::{ErrorKind, Read},
    os::fd::AsRawFd,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn drain(pipe: &mut (impl Read + AsRawFd), data: &mut Vec<u8>) -> Result<(), SourceError> {
    // Both output streams must drain even when list-units exceeds the pipe capacity.
    if unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
        return Err(SourceError::Io);
    }
    match pipe.take(1024 * 1024).read_to_end(data) {
        Err(e) if e.kind() != ErrorKind::WouldBlock => Err(io_error(e)),
        _ => Ok(()),
    }
}
fn systemctl(args: &[&str], deadline: Instant) -> Result<String, SourceError> {
    remaining_ms(deadline)?;
    let mut child = Command::new("systemctl")
        .env("LC_ALL", "C")
        .args(["--no-pager", "--no-legend", "--plain", "--no-ask-password"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io_error)?;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = (|| loop {
        let status = child.try_wait().map_err(io_error)?;
        drain(child.stdout.as_mut().unwrap(), &mut out)?;
        drain(child.stderr.as_mut().unwrap(), &mut err)?;
        if let Some(status) = status {
            if !status.success() {
                return Err(classify(&String::from_utf8_lossy(&err)));
            }
            return Ok(String::from_utf8_lossy(&out).into_owned());
        }
        remaining_ms(deadline)?;
        std::thread::sleep(Duration::from_millis(15));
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
                status: crate::core::EntryStatus::Native(format!("{status}/{sub}")),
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
pub(super) fn set(name: &str, start: bool, deadline: Instant) -> Result<(), SourceError> {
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

use crate::core::{EndpointRow, SourceError};

pub(super) fn sample() -> Result<Vec<EndpointRow>, SourceError> {
    let sockets = crate::sources::endpoints::sample().map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => SourceError::Denied,
        std::io::ErrorKind::Unsupported => SourceError::Unsupported,
        _ => SourceError::Io,
    })?;
    Ok(sockets
        .into_iter()
        .flat_map(crate::core::Endpoint::into_rows)
        .collect())
}

pub(super) fn sample_with_inspection(
    inspection: &std::sync::Mutex<super::store::Inspection>,
) -> Result<Vec<EndpointRow>, SourceError> {
    let (target, generation) = {
        let request = inspection.lock().unwrap();
        (
            request.target.filter(|_| request.connections),
            request.generation,
        )
    };
    let Some(target) = target else {
        return sample();
    };
    // Owners expose only a PID. Bracket enumeration with native identity checks.
    // Keep the full result for the network tab even if the inspected process exits.
    let before = crate::sources::verified(target);
    let result = sample();
    let filtered = match &result {
        Ok(rows) if before && crate::sources::verified(target) => Ok(std::sync::Arc::new(
            rows.iter()
                .filter(|row| row.owner.as_ref().is_some_and(|o| o.pid == target.key.pid))
                .cloned()
                .collect(),
        )),
        Ok(_) => Err(SourceError::Changed),
        Err(error) => Err(*error),
    };
    let mut request = inspection.lock().unwrap();
    if request.generation == generation && request.target == Some(target) && request.connections {
        let view = &mut request.endpoints;
        match filtered {
            Ok(rows) => {
                view.data = Some(rows);
                view.sampled_instant = Some(std::time::Instant::now());
                view.state = super::SampleState::Ready;
            }
            Err(error) => view.state = super::SampleState::Failed(error),
        }
    }
    result
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use crate::core::Protocol;
    use std::{
        net::UdpSocket,
        os::fd::OwnedFd,
        process::{Command, Stdio},
    };

    #[test]
    fn shared_socket_loses_only_the_exited_owner() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let local = socket.local_addr().unwrap();
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::from(OwnedFd::from(socket.try_clone().unwrap())))
            .spawn()
            .unwrap();
        let child_pid = child.id();
        let before = crate::sources::endpoints::sample().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        let shared = before
            .iter()
            .find(|r| r.protocol == Protocol::Udp && r.local == local)
            .unwrap();
        assert!(shared.owners.iter().any(|o| o.pid == child_pid));
        assert!(shared.owners.iter().any(|o| o.pid == std::process::id()));
        assert_eq!(shared.clone().into_rows().count(), shared.owners.len());
        let after = crate::sources::endpoints::sample().unwrap();
        let remaining = after
            .iter()
            .find(|r| r.protocol == Protocol::Udp && r.local == local)
            .unwrap();
        assert!(remaining.owners.iter().all(|o| o.pid != child_pid));
        assert!(remaining.owners.iter().any(|o| o.pid == std::process::id()));
    }
}

use crate::core::{EndpointRow, SourceError};

pub(super) fn sample() -> Result<Vec<EndpointRow>, SourceError> {
    let sockets = crate::sources::endpoints::sample().map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => SourceError::Denied,
        std::io::ErrorKind::Unsupported => SourceError::Unsupported,
        _ => SourceError::Io,
    })?;
    let mut rows = Vec::with_capacity(sockets.len());
    for socket in sockets {
        let mut push = |owner| {
            rows.push(EndpointRow {
                protocol: socket.protocol,
                local: socket.local,
                remote: socket.remote,
                tcp_state: socket.tcp_state,
                owner,
            })
        };
        if socket.owners.is_empty() {
            push(None);
        }
        for owner in socket.owners {
            push(Some(owner));
        }
    }
    Ok(rows)
}

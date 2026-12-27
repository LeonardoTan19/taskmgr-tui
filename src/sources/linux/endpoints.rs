use crate::core::{Endpoint, Owner, Protocol};
use std::{
    collections::{BTreeSet, HashMap},
    fs, io,
    net::SocketAddr,
    path::Path,
};

/// Read sockets in the current network namespace. Missing protocol tables
/// (e.g. disabled IPv6) are optional, other table errors are returned.
pub fn sample() -> io::Result<Vec<Endpoint>> {
    read_tables(Path::new("/proc"))
}

fn read_tables(root: &Path) -> io::Result<Vec<Endpoint>> {
    let mut rows = Vec::new();
    let mut indices = HashMap::<u64, Vec<usize>>::new();
    let mut available = false;
    for (file, protocol) in [
        ("tcp", Protocol::Tcp),
        ("tcp6", Protocol::Tcp),
        ("udp", Protocol::Udp),
        ("udp6", Protocol::Udp),
    ] {
        let table = match fs::read_to_string(root.join("net").join(file)) {
            Ok(table) => table,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        available = true;
        for line in table.lines().skip(1) {
            let (inode, row) = parse(line, protocol).ok_or(io::ErrorKind::InvalidData)?;
            if inode != 0 {
                indices.entry(inode).or_default().push(rows.len());
            }
            rows.push(row);
        }
    }
    if !available {
        return Err(io::ErrorKind::NotFound.into());
    }
    if !indices.is_empty() {
        attach_owners(root, &indices, &mut rows);
    }
    Ok(rows)
}

fn attach_owners(root: &Path, indices: &HashMap<u64, Vec<usize>>, rows: &mut [Endpoint]) {
    let Ok(processes) = fs::read_dir(root) else {
        return;
    };
    for process in processes.flatten() {
        let Ok(pid) = process.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(fds) = fs::read_dir(process.path().join("fd")) else {
            continue;
        };
        // dup() can expose the same socket through several descriptors.
        let mut owned = BTreeSet::new();
        for fd in fds.flatten() {
            let Ok(link) = fs::read_link(fd.path()) else {
                continue;
            };
            let inode = link
                .to_str()
                .and_then(|s| s.strip_prefix("socket:["))
                .and_then(|s| s.strip_suffix(']'))
                .and_then(|s| s.parse::<u64>().ok());
            if let Some(ids) = inode.and_then(|i| indices.get(&i)) {
                owned.extend(ids.iter().copied());
            }
        }
        if owned.is_empty() {
            continue;
        }
        let name = fs::read_to_string(process.path().join("comm"))
            .ok()
            .map(|s| s.trim_end_matches('\n').to_owned());
        for index in owned {
            rows[index].owners.push(Owner {
                pid,
                name: name.clone(),
            });
        }
    }
    for row in rows {
        row.owners.sort_unstable_by_key(|o| o.pid);
    }
}

fn parse(line: &str, protocol: Protocol) -> Option<(u64, Endpoint)> {
    let mut fields = line.split_ascii_whitespace();
    let local = address(fields.nth(1)?)?;
    let remote = address(fields.next()?)?;
    let state = fields.next()?;
    let inode = fields.nth(5)?.parse().ok()?;
    let tcp_state = (protocol == Protocol::Tcp).then_some(match state {
        "01" => "ESTABLISHED",
        "02" => "SYN_SENT",
        "03" => "SYN_RECV",
        "04" => "FIN_WAIT1",
        "05" => "FIN_WAIT2",
        "06" => "TIME_WAIT",
        "07" => "CLOSE",
        "08" => "CLOSE_WAIT",
        "09" => "LAST_ACK",
        "0A" => "LISTEN",
        "0B" => "CLOSING",
        "0C" => "NEW_SYN_RECV",
        "0D" => "BOUND_INACTIVE",
        _ => "UNKNOWN",
    });
    Some((
        inode,
        Endpoint {
            protocol,
            local,
            remote: (!remote.ip().is_unspecified() || remote.port() != 0).then_some(remote),
            tcp_state,
            owners: Vec::new(),
        },
    ))
}

fn address(field: &str) -> Option<SocketAddr> {
    let (ip, port) = field.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    // procfs prints each 32-bit word in host byte order, including IPv6.
    let word = |s: &str| u32::from_str_radix(s, 16).ok().map(u32::to_ne_bytes);
    match ip.len() {
        8 => Some(SocketAddr::new(word(ip)?.into(), port)),
        32 if ip.is_ascii() => {
            let mut bytes = [0; 16];
            for i in (0..32).step_by(8) {
                bytes[i / 2..i / 2 + 4].copy_from_slice(&word(&ip[i..i + 8])?);
            }
            Some(SocketAddr::new(bytes.into(), port))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv6_listener_without_visible_owner() {
        let last = u32::from_ne_bytes([0, 0, 0, 1]);
        let line = format!(
            "0: {:024X}{last:08X}:1F90 {:032X}:0000 0A 0:0 0:0 0 1000 0 42",
            0, 0
        );
        let (inode, row) = parse(&line, Protocol::Tcp).unwrap();
        assert_eq!(inode, 42);
        assert_eq!(row.local, "[::1]:8080".parse().unwrap());
        assert_eq!(row.remote, None);
        assert!(row.owners.is_empty());
        let mut visible = row.into_rows();
        let endpoint = visible.next().unwrap();
        assert_eq!(endpoint.local, "[::1]:8080".parse().unwrap());
        assert!(endpoint.owner.is_none() && visible.next().is_none());
        assert!(parse("0: incomplete", Protocol::Tcp).is_none());
    }
}

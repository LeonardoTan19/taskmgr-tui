//! TCP payload counters in the current network namespace. Join socket
//! inodes to one SOCK_DIAG dump for the requested processes.
use crate::{core::SourceError, sources::TcpCounters};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::{Duration, Instant},
};

pub(crate) type SocketId = u64;

fn sockets(pid: u32) -> Result<HashSet<u64>, SourceError> {
    let mut ids = HashSet::new();
    for fd in fs::read_dir(format!("/proc/{pid}/fd")).map_err(crate::sources::io_error)? {
        let path = fd.map_err(crate::sources::io_error)?.path();
        let link = match fs::read_link(path) {
            Ok(link) => link,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(crate::sources::io_error(e)),
        };
        if let Some(id) = link
            .to_str()
            .and_then(|s| s.strip_prefix("socket:["))
            .and_then(|s| s.strip_suffix(']'))
            .and_then(|s| s.parse::<u64>().ok())
        {
            ids.insert(id);
        }
    }
    Ok(ids)
}

pub(crate) fn sample(pid: u32) -> Result<TcpCounters, SourceError> {
    let mut out = sample_many([pid])?;
    out.remove(&pid).ok_or(SourceError::Unavailable)?
}

pub(crate) fn sample_many(
    pids: impl IntoIterator<Item = u32>,
) -> Result<HashMap<u32, Result<TcpCounters, SourceError>>, SourceError> {
    let ns = fs::read_link("/proc/self/ns/net").map_err(crate::sources::io_error)?;
    let mut owned = HashMap::<u64, Vec<u32>>::new();
    let mut out = HashMap::new();
    for pid in pids {
        let read = || {
            if ns
                != fs::read_link(format!("/proc/{pid}/ns/net")).map_err(crate::sources::io_error)?
            {
                return Err(SourceError::Unsupported);
            }
            sockets(pid)
        };
        out.insert(
            pid,
            read().map(|ids| {
                for id in ids {
                    owned.entry(id).or_default().push(pid);
                }
                TcpCounters::default()
            }),
        );
    }
    if owned.is_empty() {
        return Ok(out);
    }
    // SAFETY: socket returns a new descriptor, transferred once to OwnedFd.
    let raw = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_SOCK_DIAG,
        )
    };
    if raw < 0 {
        return Err(crate::sources::io_error(io::Error::last_os_error()));
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut buf = vec![0u8; 65536];
    for family in [libc::AF_INET, libc::AF_INET6] {
        // Linux UAPI: nlmsghdr + inet_diag_req_v2 with INET_DIAG_INFO.
        let mut req = [0u8; 72];
        req[..4].copy_from_slice(&72u32.to_ne_bytes());
        req[4..6].copy_from_slice(&20u16.to_ne_bytes()); // SOCK_DIAG_BY_FAMILY
        req[6..8].copy_from_slice(&((libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16).to_ne_bytes());
        req[8..12].copy_from_slice(&family.to_ne_bytes());
        req[16..19].copy_from_slice(&[family as u8, libc::IPPROTO_TCP as u8, 2]);
        // TIME_WAIT, CLOSE and LISTEN have no live payload to sample. In
        // particular a closing socket may already have lost its TCP_INFO.
        let states = !((1u32 << 6) | (1 << 7) | (1 << 10));
        req[20..24].copy_from_slice(&states.to_ne_bytes());
        // SAFETY: both buffers remain valid for the duration of the calls.
        if unsafe { libc::send(fd.as_raw_fd(), req.as_ptr().cast(), req.len(), 0) }
            != req.len() as isize
        {
            return Err(crate::sources::io_error(io::Error::last_os_error()));
        }
        loop {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as i32;
            let mut watch = libc::pollfd {
                fd: fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: poll receives one writable pollfd. recv writes at most buf.len().
            if remaining == 0 || unsafe { libc::poll(&mut watch, 1, remaining) } == 0 {
                return Err(SourceError::Timeout);
            }
            let n = unsafe {
                libc::recv(
                    fd.as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    libc::MSG_TRUNC | libc::MSG_DONTWAIT,
                )
            };
            if n <= 0 || n as usize > buf.len() {
                return Err(SourceError::Io);
            }
            if parse(&buf[..n as usize], family, &owned, &mut out)? {
                break;
            }
        }
    }
    Ok(out)
}

fn read<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N], SourceError> {
    data.get(offset..offset + N)
        .and_then(|v| v.try_into().ok())
        .ok_or(SourceError::Io)
}

fn parse(
    mut data: &[u8],
    seq: i32,
    owned: &HashMap<u64, Vec<u32>>,
    out: &mut HashMap<u32, Result<TcpCounters, SourceError>>,
) -> Result<bool, SourceError> {
    while !data.is_empty() {
        let len = u32::from_ne_bytes(read(data, 0)?) as usize;
        let kind = u16::from_ne_bytes(read(data, 4)?) as i32;
        let flags = u16::from_ne_bytes(read(data, 6)?) as i32;
        if i32::from_ne_bytes(read(data, 8)?) != seq || flags & libc::NLM_F_DUMP_INTR != 0 {
            return Err(SourceError::Io);
        }
        let msg = data.get(16..len).ok_or(SourceError::Io)?;
        data = data.get(len.next_multiple_of(4)..).ok_or(SourceError::Io)?;
        match kind {
            libc::NLMSG_DONE => {
                return if msg.is_empty() || i32::from_ne_bytes(read(msg, 0)?) == 0 {
                    Ok(true)
                } else {
                    Err(SourceError::Io)
                };
            }
            libc::NLMSG_ERROR => {
                return Err(crate::sources::io_error(io::Error::from_raw_os_error(
                    i32::from_ne_bytes(read(msg, 0)?).saturating_neg(),
                )));
            }
            20 => {}
            _ => continue,
        }
        // inet_diag_msg ends with idiag_inode, followed by aligned attributes.
        let inode = u32::from_ne_bytes(read(msg, 68)?) as u64;
        let Some(owners) = owned.get(&inode) else {
            continue;
        };
        // The socket can change state while the kernel is building the dump.
        if matches!(msg[1], 6 | 7 | 10) {
            continue;
        }
        let cookie = u64::from_ne_bytes(read(msg, 44)?);
        let mut attrs = &msg[72..];
        let mut counters = None;
        while !attrs.is_empty() {
            let size = u16::from_ne_bytes(read(attrs, 0)?) as usize;
            let kind = u16::from_ne_bytes(read(attrs, 2)?);
            let payload = attrs.get(4..size).ok_or(SourceError::Io)?;
            if kind == 2 {
                let value = |offset| read(payload, offset).map(u64::from_ne_bytes);
                counters = value(std::mem::offset_of!(libc::tcp_info, tcpi_bytes_received))
                    .ok()
                    .zip(value(std::mem::offset_of!(libc::tcp_info, tcpi_bytes_sent)).ok())
                    .map(|(rx, tx)| [rx, tx]);
                break;
            }
            attrs = attrs
                .get(size.next_multiple_of(4)..)
                .ok_or(SourceError::Io)?;
        }
        for pid in owners {
            let Some(result) = out.get_mut(pid) else {
                continue;
            };
            if let Some(bytes) = counters {
                if let Ok(rows) = result {
                    rows.shared |= owners.len() > 1;
                    rows.sockets.insert(cookie, bytes);
                }
            } else {
                *result = Err(SourceError::Unsupported);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
    };

    #[test]
    fn tcp_payload_deltas_match_loopback_without_counting_duplicate_fds() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        let _duplicate = client.try_clone().unwrap();
        let before = sample(std::process::id()).unwrap();
        client.write_all(&[5; 4096]).unwrap();
        server.read_exact(&mut [0; 4096]).unwrap();
        server.write_all(&[8; 123]).unwrap();
        client.read_exact(&mut [0; 123]).unwrap();
        let after = sample(std::process::id()).unwrap();
        let deltas: Vec<_> = after
            .sockets
            .iter()
            .filter_map(|(cookie, now)| {
                let old = before.sockets.get(cookie)?;
                Some([now[0].checked_sub(old[0])?, now[1].checked_sub(old[1])?])
            })
            .collect();
        assert!(deltas.contains(&[4096, 123]), "{deltas:?}");
        assert!(deltas.contains(&[123, 4096]), "{deltas:?}");
    }
    #[test]
    fn inherited_tcp_socket_marks_both_processes_without_splitting_bytes() {
        use std::process::{Command, Stdio};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        let mut child = Command::new("sleep")
            .arg("15")
            .stdin(Stdio::from(OwnedFd::from(client.try_clone().unwrap())))
            .spawn()
            .unwrap();
        let pid = std::process::id();
        let child_pid = child.id();
        let before = sample_many([pid, child_pid]);
        client.write_all(&[1; 1024]).unwrap();
        server.read_exact(&mut [0; 1024]).unwrap();
        let after = sample_many([pid, child_pid]);
        child.kill().unwrap();
        child.wait().unwrap();
        let before = before.unwrap();
        let after = after.unwrap();
        let child = after[&child_pid].as_ref().unwrap();
        let parent = after[&pid].as_ref().unwrap();
        assert!(parent.shared && child.shared);
        assert_eq!(child.sockets.len(), 1);
        let (cookie, bytes) = child.sockets.iter().next().unwrap();
        assert_eq!(parent.sockets[cookie], *bytes);
        assert_eq!(
            bytes[1] - before[&child_pid].as_ref().unwrap().sockets[cookie][1],
            1024
        );
        assert!(sample(pid).unwrap().sockets.contains_key(cookie));
    }

    #[test]
    fn closed_sockets_and_missing_tcp_info_do_not_invalidate_other_processes() {
        let mut frame = [0u8; 88];
        frame[..4].copy_from_slice(&88u32.to_ne_bytes());
        frame[4..6].copy_from_slice(&20u16.to_ne_bytes());
        frame[84..].copy_from_slice(&42u32.to_ne_bytes());
        let owners = HashMap::from([(42, vec![1])]);
        let mut out = HashMap::from([
            (1, Ok(TcpCounters::default())),
            (2, Ok(TcpCounters::default())),
        ]);
        frame[17] = 7;
        parse(&frame, 0, &owners, &mut out).unwrap();
        assert!(out[&1].is_ok());
        frame[17] = 1;
        parse(&frame, 0, &owners, &mut out).unwrap();
        assert_eq!(out[&1], Err(SourceError::Unsupported));
        assert!(out[&2].is_ok());
    }

    #[test]
    fn invalid_dump_is_not_zero_traffic() {
        for frame in [vec![0; 15], vec![0; 72]] {
            assert!(parse(&frame, 0, &HashMap::new(), &mut HashMap::new()).is_err());
        }
    }
}

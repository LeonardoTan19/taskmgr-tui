use crate::core::{Endpoint, Owner, Protocol};
use std::{
    io,
    net::{SocketAddr, SocketAddrV6},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_NOT_SUPPORTED},
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{AF_INET, AF_INET6},
};

fn table(protocol: Protocol, family: u16) -> io::Result<Vec<u32>> {
    let mut words = Vec::<u32>::new();
    for _ in 0..5 {
        let mut bytes = (words.len() * 4) as u32;
        let ptr = if words.is_empty() {
            std::ptr::null_mut()
        } else {
            words.as_mut_ptr().cast()
        };
        // SAFETY: null for the size query, otherwise a writable DWORD-aligned
        // buffer of at least bytes bytes. Neither API retains the pointer.
        let result = unsafe {
            match protocol {
                Protocol::Tcp => GetExtendedTcpTable(
                    ptr,
                    &mut bytes,
                    1,
                    family.into(),
                    TCP_TABLE_OWNER_PID_ALL,
                    0,
                ),
                Protocol::Udp => {
                    GetExtendedUdpTable(ptr, &mut bytes, 1, family.into(), UDP_TABLE_OWNER_PID, 0)
                }
            }
        };
        match result {
            0 => return Ok(words),
            ERROR_NOT_SUPPORTED if family == AF_INET6 => return Ok(vec![0]),
            ERROR_INSUFFICIENT_BUFFER => words.resize((bytes as usize).div_ceil(4), 0),
            code => return Err(io::Error::from_raw_os_error(code as i32)),
        }
    }
    Err(io::ErrorKind::WouldBlock.into())
}

pub(super) fn v4(ip: u32, port: u32) -> SocketAddr {
    SocketAddr::new(ip.to_ne_bytes().into(), u16::from_be(port as u16))
}
pub(super) fn v6(ip: [u8; 16], scope: u32, port: u32) -> SocketAddr {
    SocketAddrV6::new(ip.into(), u16::from_be(port as u16), 0, u32::from_be(scope)).into()
}

pub fn sample() -> io::Result<Vec<Endpoint>> {
    let mut rows = Vec::new();
    // All four OWNER_PID tables have a DWORD count followed by DWORD-aligned rows.
    macro_rules! read_rows {
        ($proto:ident, $family:ident, $ty:ty, $row:ident, $body:expr) => {{
            const {
                assert!(align_of::<$ty>() == 4);
            }
            let words = table(Protocol::$proto, $family)?;
            let Some((&count, data)) = words.split_first() else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            if count as usize > size_of_val(data) / size_of::<$ty>() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            // SAFETY: count was checked above, and these four C structs
            // contain only integers and byte arrays with no invalid patterns.
            for $row in
                unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<$ty>(), count as usize) }
            {
                let (local, remote, state): (_, Option<SocketAddr>, Option<u32>) = $body;
                let tcp_state = state.map(|s| match s {
                    1 => "CLOSE",
                    2 => "LISTEN",
                    3 => "SYN_SENT",
                    4 => "SYN_RECV",
                    5 => "ESTABLISHED",
                    6 => "FIN_WAIT1",
                    7 => "FIN_WAIT2",
                    8 => "CLOSE_WAIT",
                    9 => "CLOSING",
                    10 => "LAST_ACK",
                    11 => "TIME_WAIT",
                    12 => "DELETE_TCB",
                    _ => "UNKNOWN",
                });
                let pid = $row.dwOwningPid;
                rows.push(Endpoint {
                    protocol: Protocol::$proto,
                    local,
                    remote: remote.filter(|_| state != Some(2)),
                    tcp_state,
                    owners: if pid == 0 {
                        vec![]
                    } else {
                        vec![Owner { pid, name: None }]
                    },
                });
            }
        }};
    }
    read_rows!(
        Tcp,
        AF_INET,
        MIB_TCPROW_OWNER_PID,
        r,
        (
            v4(r.dwLocalAddr, r.dwLocalPort),
            Some(v4(r.dwRemoteAddr, r.dwRemotePort)),
            Some(r.dwState)
        )
    );
    read_rows!(
        Tcp,
        AF_INET6,
        MIB_TCP6ROW_OWNER_PID,
        r,
        (
            v6(r.ucLocalAddr, r.dwLocalScopeId, r.dwLocalPort),
            Some(v6(r.ucRemoteAddr, r.dwRemoteScopeId, r.dwRemotePort)),
            Some(r.dwState)
        )
    );
    read_rows!(
        Udp,
        AF_INET,
        MIB_UDPROW_OWNER_PID,
        r,
        (v4(r.dwLocalAddr, r.dwLocalPort), None, None)
    );
    read_rows!(
        Udp,
        AF_INET6,
        MIB_UDP6ROW_OWNER_PID,
        r,
        (
            v6(r.ucLocalAddr, r.dwLocalScopeId, r.dwLocalPort),
            None,
            None
        )
    );
    let Ok(mut system) = System::new() else {
        return Ok(rows);
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    for owner in rows.iter_mut().flat_map(|row| &mut row.owners) {
        owner.name = system
            .process(Pid::from_u32(owner.pid))
            .map(|p| p.name().to_string_lossy().into_owned());
    }
    Ok(rows)
}

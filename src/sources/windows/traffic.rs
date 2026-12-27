//! Query existing per-connection TCP statistics without enabling collection.
use crate::{core::SourceError, sources::TcpCounters};
use std::{collections::HashMap, mem::offset_of, net::SocketAddr};
use windows_sys::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_NOT_SUPPORTED},
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{AF_INET, AF_INET6, IN6_ADDR, IN6_ADDR_0},
};

pub(crate) type SocketId = (SocketAddr, SocketAddr, i64);

fn error(code: u32) -> SourceError {
    match code {
        ERROR_ACCESS_DENIED => SourceError::Denied,
        ERROR_NOT_SUPPORTED => SourceError::Unsupported,
        _ => SourceError::Unavailable,
    }
}

fn table(family: u16) -> Result<Vec<u64>, SourceError> {
    let mut buf = Vec::<u64>::new();
    for _ in 0..5 {
        let mut bytes = (buf.len() * 8) as u32;
        let ptr = if buf.is_empty() {
            std::ptr::null_mut()
        } else {
            buf.as_mut_ptr().cast()
        };
        // SAFETY: null for the size query, otherwise a writable, aligned buffer.
        match unsafe {
            GetExtendedTcpTable(
                ptr,
                &mut bytes,
                0,
                family.into(),
                TCP_TABLE_OWNER_MODULE_CONNECTIONS,
                0,
            )
        } {
            0 => return Ok(buf),
            ERROR_INSUFFICIENT_BUFFER => buf.resize((bytes as usize).div_ceil(8), 0),
            ERROR_NOT_SUPPORTED if family == AF_INET6 => return Ok(vec![0]),
            code => return Err(error(code)),
        }
    }
    Err(SourceError::Unavailable)
}

pub(crate) fn sample(pid: u32) -> Result<TcpCounters, SourceError> {
    let mut out = sample_many([pid])?;
    out.remove(&pid).ok_or(SourceError::Unavailable)?
}

pub(crate) fn sample_many(
    pids: impl IntoIterator<Item = u32>,
) -> Result<HashMap<u32, Result<TcpCounters, SourceError>>, SourceError> {
    use super::endpoints::{v4, v6};
    let mut out: HashMap<_, _> = pids
        .into_iter()
        .map(|pid| (pid, Ok(TcpCounters::default())))
        .collect();
    macro_rules! collect {
        ($family:ident,$table:ty,$ty:ty,$get:ident,$r:ident,$convert:expr) => {{
            let words = table($family)?;
            let count = *words.first().ok_or(SourceError::Io)? as u32 as usize;
            let offset = offset_of!($table, table);
            if count > (words.len() * 8).saturating_sub(offset) / size_of::<$ty>() {
                return Err(SourceError::Io);
            }
            // SAFETY: the table is u64-aligned. Count and layout were checked
            // above and the owner-module rows contain only integer fields.
            let rows = unsafe {
                std::slice::from_raw_parts(
                    words.as_ptr().cast::<u8>().add(offset).cast::<$ty>(),
                    count,
                )
            };
            for $r in rows {
                let Some(result) = out.get_mut(&$r.dwOwningPid) else {
                    continue;
                };
                let Ok(counters) = result else { continue };
                let (row, local, remote) = $convert;
                let mut rw = TCP_ESTATS_DATA_RW_v0::default();
                let mut rod = TCP_ESTATS_DATA_ROD_v0::default();
                // SAFETY: version-zero data buffers have their declared sizes.
                // No static (ROS) buffer is requested.
                let code = unsafe {
                    $get(
                        &row,
                        TcpConnectionEstatsData,
                        (&raw mut rw).cast(),
                        0,
                        size_of_val(&rw) as u32,
                        std::ptr::null_mut(),
                        0,
                        0,
                        (&raw mut rod).cast(),
                        0,
                        size_of_val(&rod) as u32,
                    )
                };
                if code != 0 {
                    *result = Err(error(code));
                    continue;
                }
                if !rw.EnableCollection || $r.liCreateTimestamp == 0 {
                    *result = Err(SourceError::Unavailable);
                    continue;
                }
                counters.sockets.insert(
                    (local, remote, $r.liCreateTimestamp),
                    [rod.DataBytesIn, rod.DataBytesOut],
                );
            }
        }};
    }
    collect!(
        AF_INET,
        MIB_TCPTABLE_OWNER_MODULE,
        MIB_TCPROW_OWNER_MODULE,
        GetPerTcpConnectionEStats,
        r,
        (
            MIB_TCPROW_LH {
                Anonymous: MIB_TCPROW_LH_0 { dwState: r.dwState },
                dwLocalAddr: r.dwLocalAddr,
                dwLocalPort: r.dwLocalPort,
                dwRemoteAddr: r.dwRemoteAddr,
                dwRemotePort: r.dwRemotePort
            },
            v4(r.dwLocalAddr, r.dwLocalPort),
            v4(r.dwRemoteAddr, r.dwRemotePort)
        )
    );
    let addr = |bytes| IN6_ADDR {
        u: IN6_ADDR_0 { Byte: bytes },
    };
    collect!(
        AF_INET6,
        MIB_TCP6TABLE_OWNER_MODULE,
        MIB_TCP6ROW_OWNER_MODULE,
        GetPerTcp6ConnectionEStats,
        r,
        (
            MIB_TCP6ROW {
                State: r.dwState as i32,
                LocalAddr: addr(r.ucLocalAddr),
                dwLocalScopeId: r.dwLocalScopeId,
                dwLocalPort: r.dwLocalPort,
                RemoteAddr: addr(r.ucRemoteAddr),
                dwRemoteScopeId: r.dwRemoteScopeId,
                dwRemotePort: r.dwRemotePort
            },
            v6(r.ucLocalAddr, r.dwLocalScopeId, r.dwLocalPort),
            v6(r.ucRemoteAddr, r.dwRemoteScopeId, r.dwRemotePort)
        )
    );
    Ok(out)
}

#[test]
fn loopback_reports_existing_estats_or_explicit_unavailability() {
    use std::net::{TcpListener, TcpStream};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (_server, _) = listener.accept().unwrap();
    let result = sample(std::process::id());
    match result {
        Ok(rows) => assert!(
            rows.sockets
                .keys()
                .any(|(local, remote, _)| *local == client.local_addr().unwrap()
                    && *remote == client.peer_addr().unwrap())
        ),
        Err(
            reason @ (SourceError::Unavailable | SourceError::Denied | SourceError::Unsupported),
        ) => {
            eprintln!("TCP EStats: {reason:?}");
        }
        Err(other) => panic!("unexpected EStats result: {other:?}"),
    }
}

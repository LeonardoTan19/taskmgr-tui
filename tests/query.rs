use taskmgr_tui::query::{Field, Filter, ProcessKey, ProcessRow, Snapshot, Unit};

#[test]
fn compound_query_preserves_missing_cpu_and_uses_bytes() {
    let mut snapshot = Snapshot::default();
    let rows = [
        (None, 1024),     // neither branch of Any
        (Some(0.), 1024), // CPU only, exactly at both thresholds
        (None, 1025),     // memory only
        (Some(5.), 1024), // above the CPU threshold
        (Some(5.), 1023), // fails the outer memory threshold
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (cpu_percent, memory_bytes))| ProcessRow {
        key: ProcessKey {
            pid: i as u32 + 1,
            start_time: 1,
        },
        instance: None,
        parent: None,
        exited: false,
        can_terminate: false,
        metrics: None,
        user: None,
        name: "Worker".into(),
        memory_bytes,
        cpu_percent,
    })
    .collect::<Vec<_>>();
    snapshot.processes.data = Some(rows.into());
    let filter = Filter::All(vec![
        Filter::search("WORK"),
        Filter::MemoryAtLeast(1024),
        Filter::Any(vec![Filter::CpuAtLeast(0.), Filter::MemoryAtLeast(1025)]),
    ]);
    assert_eq!(
        snapshot
            .query_processes(&filter)
            .map(|r| r.key.pid)
            .collect::<Vec<_>>(),
        [2, 3, 4]
    );
    assert_eq!(Field::Memory.unit(), Unit::Bytes);
    assert_eq!(Field::Cpu.unit(), Unit::Percent);
}

#[test]
fn local_sockets_are_queryable() {
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use taskmgr_tui::query::endpoints::{EndpointFilter, Protocol, sample};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let local = listener.local_addr().unwrap();
    let stream = TcpStream::connect(local).unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let _duplicate = udp.try_clone().unwrap();
    let rows = sample().unwrap();
    let filter = EndpointFilter {
        port: Some(local.port()),
        pid: Some(std::process::id()),
        tcp_state: Some("listen"),
        ..Default::default()
    };
    assert!(
        rows.iter()
            .any(|r| filter.matches(r) && r.local == local && r.remote.is_none())
    );
    assert!(rows.iter().any(|r| r.local == stream.local_addr().unwrap()
        && r.remote == Some(local)
        && r.tcp_state == Some("ESTABLISHED")));
    assert!(rows.iter().any(|r| r.protocol == Protocol::Udp
        && r.local == udp.local_addr().unwrap()
        && r.remote.is_none()
        && r.tcp_state.is_none()
        && r.owners.len() == 1));
}

#[cfg(target_os = "linux")]
#[test]
fn shared_socket_loses_only_the_exited_owner() {
    use std::{
        net::UdpSocket,
        os::fd::OwnedFd,
        process::{Command, Stdio},
    };
    use taskmgr_tui::query::endpoints::{EndpointFilter, Protocol, sample};
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let local = socket.local_addr().unwrap();
    let mut child = Command::new("sleep")
        .arg("30")
        .stdin(Stdio::from(OwnedFd::from(socket.try_clone().unwrap())))
        .spawn()
        .unwrap();
    let child_pid = child.id();
    let before = sample();
    child.kill().unwrap();
    child.wait().unwrap();
    let before = before.unwrap();
    let shared = before
        .iter()
        .find(|r| r.protocol == Protocol::Udp && r.local == local)
        .unwrap();
    let filter = EndpointFilter {
        pid: Some(child_pid),
        name: Some("SLEEP"),
        ..Default::default()
    };
    assert!(filter.matches(shared));
    assert!(shared.owners.iter().any(|o| o.pid == std::process::id()));
    let after = sample().unwrap();
    let remaining = after
        .iter()
        .find(|r| r.protocol == Protocol::Udp && r.local == local)
        .unwrap();
    assert!(!filter.matches(remaining));
    assert!(remaining.owners.iter().any(|o| o.pid == std::process::id()));
}

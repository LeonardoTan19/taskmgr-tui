use taskmgr_tui::{ProcessKey, ProcessRow, Snapshot, query::Query};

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
        parent: (i == 1).then_some(42),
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
    for (expr, expected) in [
        (
            "work && memory>=1KiB && (cpu>=0% || memory>=1025)",
            vec![2, 3, 4],
        ),
        ("cpu!=0", vec![4, 5]),
        ("NOT cpu=0", vec![1, 3, 4, 5]),
        ("pid=1 OR pid=2 AND cpu>0", vec![1]),
        ("(pid=1 OR pid=2) AND cpu>0", vec![]),
    ] {
        let query = Query::new(expr);
        assert_eq!(
            snapshot
                .processes
                .query(&query)
                .map(|r| r.key.pid)
                .collect::<Vec<_>>(),
            expected,
            "{expr}"
        );
    }
    let filter = Query::all(vec![
        Query::new("WORK"),
        Query::new("memory>=1KiB"),
        Query::any(vec![Query::new("cpu>=0%"), Query::new("memory>=1025")]),
    ]);
    assert_eq!(
        snapshot
            .processes
            .query(&filter)
            .map(|r| r.key.pid)
            .collect::<Vec<_>>(),
        [2, 3, 4]
    );
    assert_eq!(
        snapshot
            .processes
            .query(&Query::new("pid:2"))
            .map(|r| r.key.pid)
            .collect::<Vec<_>>(),
        [2]
    );
    assert_eq!(
        snapshot
            .processes
            .query(&Query::new("ppid:42"))
            .map(|r| r.key.pid)
            .collect::<Vec<_>>(),
        [2]
    );
}

#[test]
fn local_sockets_are_queryable() {
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use taskmgr_tui::{Protocol, sample_endpoints};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let local = listener.local_addr().unwrap();
    let stream = TcpStream::connect(local).unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let _duplicate = udp.try_clone().unwrap();
    let rows = sample_endpoints().unwrap();
    let filter = Query::all(vec![
        Query::new(&format!("port:{}", local.port())),
        Query::new(&format!("pid:{}", std::process::id())),
        Query::new("state=listen"),
    ]);
    assert!(
        rows.iter()
            .find(|r| r.local == local && r.remote.is_none())
            .unwrap()
            .clone()
            .into_rows()
            .any(|r| filter.matches(&r))
    );
    assert!(
        rows.iter()
            .find(|r| r.remote == Some(local))
            .unwrap()
            .clone()
            .into_rows()
            .any(|r| Query::new(&format!("remote:{}", local.port())).matches(&r))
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

#[test]
fn registering_a_field_enables_queries_without_process_specific_code() {
    use taskmgr_tui::query::field::{Accessor, Field, Searchable};

    struct Sample {
        disk_read: Option<u64>,
        label: String,
    }
    impl Searchable for Sample {
        const FIELDS: &'static [Field<Self>] = &[
            Field::<Self>::new("disk_read", Accessor::Bytes(|s| s.disk_read)).aliases(&["read"]),
            Field::<Self>::new("label", Accessor::Text(|s| Some(s.label.as_str().into()))),
        ];
    }
    let mut sample = Sample {
        disk_read: Some(2048),
        label: "Café:worker".into(),
    };
    for expr in [
        "disk_read>=2KiB",
        "READ>=2KiB",
        "disk_read > 2047 B",
        "disk_read=2048",
        "disk_read<1MiB",
        "label:CAFÉ",
        "label=café:worker",
        "Café:worker",
    ] {
        assert!(Query::new(expr).matches(&sample), "{expr}");
    }
    for expr in [
        "disk_read>2KiB",
        "disk_read<2KiB",
        "disk_read<16EiB",
        "label=café",
    ] {
        assert!(!Query::new(expr).matches(&sample), "{expr}");
    }
    let query = Query::all(vec![
        Query::new("disk_read>=2KiB"),
        Query::any(vec![Query::new("label:worker"), Query::new("label:guest")]),
    ]);
    assert!(query.matches(&sample));
    sample.disk_read = None;
    assert!(!query.matches(&sample));
    assert!(!Query::new("disk_read<=1GiB").matches(&sample));
}

#[test]
fn entry_queries_use_codes_and_native_status_without_a_ui() {
    use taskmgr_tui::{Entry, EntryStatus, ServiceState};
    let row = Entry {
        name: "demo".into(),
        status: EntryStatus::Service {
            state: ServiceState::Running,
            native: Some("active/running".into()),
        },
        detail: String::new(),
        change: None,
    };
    for expr in ["status=running", "status=ACTIVE/RUNNING", "active/"] {
        assert!(Query::new(expr).matches(&row), "{expr}");
    }
    assert!(!Query::new("status=运行中").matches(&row));
    assert!(
        Query::with_text_alias("status=运行中", Entry::STATUS, |_| Some("运行中".into()))
            .matches(&row)
    );
    assert!(
        !Query::with_text_alias("name=运行中", Entry::STATUS, |_| Some("运行中".into()))
            .matches(&row)
    );
}

#[test]
fn network_metadata_and_comparisons_share_both_endpoints() {
    use taskmgr_tui::{
        EndpointRow, Protocol,
        query::field::{Searchable, Unit},
    };
    let row = EndpointRow {
        protocol: Protocol::Tcp,
        local: "127.0.0.1:5000".parse().unwrap(),
        remote: Some("192.0.2.1:443".parse().unwrap()),
        tcp_state: Some("ESTABLISHED"),
        owner: None,
    };
    let protocol = EndpointRow::field("PROTO").unwrap();
    assert_eq!(protocol.name, "protocol");
    assert_eq!(protocol.unit(), Unit::Text);
    assert!(protocol.operators().contains(&"contains"));
    assert!(protocol.candidates.contains(&"TCP"));
    assert!(Query::new("proto=TCP AND port=443 AND port=5000").matches(&row));
    assert!(!Query::new("port!=443").matches(&row));
    assert!(!Query::new("port!=5000").matches(&row));
    assert!(Query::new("port!=80").matches(&row));
}

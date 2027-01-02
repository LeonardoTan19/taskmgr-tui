use std::{
    fs,
    path::PathBuf,
    sync::{Arc, RwLock},
    time::Duration,
};

use super::{
    HistoryService,
    aggregate::WindowAssembler,
    collector::Collector,
    model::{
        Coverage, DeviceFrame, DeviceKind, GapMarker, GapReason, Granularity, HistoryConfig,
        MetricKind, ProcessFrame, RawEvent, RawPayload, RawProcessSample, RawSource,
        RawSystemSample, Stat, SystemFrame, WriterMode,
    },
    query::{self, QueryRequest},
    recent::RecentBuffer,
    retention, storage,
};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "taskmgr-history-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn sys_event(wall_ms: i64, mono_ms: u64, cpu: Option<f64>, mem: u64) -> RawEvent {
    RawEvent {
        source: RawSource::System,
        wall_ms,
        mono_ms,
        interval_ms: 1000,
        payload: RawPayload::System(RawSystemSample {
            cpu_percent: cpu,
            memory_used: mem,
            memory_total: 16_000,
            swap_used: 0,
            swap_total: 0,
        }),
    }
}

fn proc_event(wall_ms: i64, mono_ms: u64, rows: Vec<RawProcessSample>) -> RawEvent {
    RawEvent {
        source: RawSource::Processes,
        wall_ms,
        mono_ms,
        interval_ms: 1000,
        payload: RawPayload::Processes(rows),
    }
}

#[allow(clippy::too_many_arguments)]
fn proc_row(
    key: &str,
    pid: u32,
    start_time: u64,
    name: &str,
    cpu: Option<f64>,
    mem: u64,
    disk: Option<u64>,
    net: Option<u64>,
    exited: bool,
) -> RawProcessSample {
    RawProcessSample {
        instance_key: key.into(),
        pid,
        start_time,
        name: name.into(),
        identity_verified: true,
        cpu_percent: cpu,
        memory_bytes: mem,
        disk_bps: disk,
        network_bps: net,
        network_partial: false,
        gpu_percent: None,
        exited,
    }
}

fn empty_frame(
    session_id: &str,
    granularity: Granularity,
    start: i64,
    end: i64,
    cpu: f64,
) -> SystemFrame {
    SystemFrame {
        session_id: session_id.into(),
        segment_id: 0,
        granularity,
        window_start_ms: start,
        window_end_ms: end,
        coverage: Coverage {
            recorded_ms: (end - start) as u64,
            expected_ms: (end - start) as u64,
            partial: false,
            dropped: 0,
        },
        cpu: Stat::single(cpu, start).unwrap(),
        memory_used: Stat::default(),
        memory_total: 0,
        swap_used: Stat::default(),
        swap_total: 0,
        disk_read: Stat::default(),
        disk_write: Stat::default(),
        disk_total: Stat::default(),
        network_rx: Stat::default(),
        network_tx: Stat::default(),
        network_total: Stat::default(),
        gpu: Stat::default(),
        gpu_mem_used: Stat::default(),
        gpu_mem_total: 0,
        devices: vec![],
        processes: vec![],
    }
}

#[test]
fn core_scenario_short_lived_spike_survives_restart_and_gap_stays_empty() {
    let dir = temp_dir("core-scenario");
    let db = dir.join("history.sqlite");
    let cfg = HistoryConfig {
        enabled: true,
        interval_secs: 5,
        ..HistoryConfig::default()
    };

    // Session 1: short-lived CPU spike process runs for 2s then exits.
    {
        let mut conn = storage::open_rw(&db).unwrap();
        let mut col = Collector::new("session-1".into());
        let mut asm = WindowAssembler::new("session-1".into(), 5_000, 20);
        let base = 1_700_000_000_000i64;
        for (dt, cpu, rows) in [
            (
                1000i64,
                Some(12.0),
                vec![proc_row(
                    "inst:a",
                    100,
                    1,
                    "idle",
                    Some(2.0),
                    500,
                    None,
                    None,
                    false,
                )],
            ),
            (
                2000,
                Some(98.0),
                vec![
                    proc_row("inst:a", 100, 1, "idle", Some(2.0), 500, None, None, false),
                    proc_row(
                        "inst:spike",
                        200,
                        2,
                        "burst",
                        Some(96.0),
                        900,
                        Some(1000),
                        None,
                        false,
                    ),
                ],
            ),
            (
                3000,
                Some(95.0),
                vec![
                    proc_row("inst:a", 100, 1, "idle", Some(2.0), 500, None, None, false),
                    proc_row(
                        "inst:spike",
                        200,
                        2,
                        "burst",
                        Some(93.0),
                        900,
                        Some(2000),
                        None,
                        true,
                    ),
                ],
            ),
        ] {
            if let Some(acc) = col.accept(sys_event(base + dt, dt as u64, cpu, 4000)) {
                for f in asm.ingest(&acc) {
                    storage::write_frame(&mut conn, &f).unwrap();
                }
            }
            if let Some(acc) = col.accept(proc_event(base + dt, dt as u64, rows)) {
                for f in asm.ingest(&acc) {
                    storage::write_frame(&mut conn, &f).unwrap();
                }
            }
        }
        // Flush incomplete window on shutdown.
        let flushed = asm.flush_partial();
        assert_eq!(flushed.len(), 1);
        assert!(flushed[0].coverage.partial);
        storage::write_frame(&mut conn, &flushed[0]).unwrap();
    }

    // Session 2: reopen read-only and query peak, interval, and empty gap.
    {
        let conn = storage::open_ro(&db).unwrap();
        let recent = Arc::new(RwLock::new(RecentBuffer::new("session-2".into(), 600_000)));
        let base = 1_700_000_000_000i64;
        let resp = query::execute_with_conn(
            Some(&conn),
            &recent,
            &QueryRequest {
                seq: 1,
                metric: MetricKind::Cpu,
                start_ms: base - 60_000,
                end_ms: base + 60_000,
                buckets: 60,
                cursor_ms: Some(base + 1_500),
                range: Some((base - 30_000, base + 30_000)),
                overlay: None,
            },
        );
        let snap = resp.snapshot.expect("snapshot should hit spike frame");
        assert!(snap.cpu_avg.unwrap() > 60.0);
        let spike = snap
            .processes
            .iter()
            .find(|p| p.name == "burst")
            .expect("short-lived exited process must be preserved");
        assert!(spike.exited);
        assert_eq!(spike.cpu_peak, Some(96.0));
        assert_eq!(spike.disk_bytes_est, 3000);

        let interval = resp.interval.expect("interval stats");
        assert!(interval.partial);
        assert!(interval.cpu_peak.unwrap() >= 98.0);
        assert!(
            interval
                .processes
                .iter()
                .any(|p| p.name == "burst" && p.exited)
        );

        // Cursor in empty gap must return None (never snap to other periods).
        let gap = query::execute_with_conn(
            Some(&conn),
            &recent,
            &QueryRequest {
                seq: 2,
                metric: MetricKind::Cpu,
                start_ms: base - 60_000,
                end_ms: base + 60_000,
                buckets: 60,
                cursor_ms: Some(base + 45_000),
                range: None,
                overlay: None,
            },
        );
        assert!(gap.snapshot.is_none());
    }

    assert!(cfg.enabled);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cross_session_unverified_pids_never_merge_in_interval_query() {
    let dir = temp_dir("cross-session-unv");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_000_000i64;

    let mut f1 = empty_frame("session-1", Granularity::Short, base, base + 5_000, 20.0);
    f1.processes.push(ProcessFrame {
        instance_key: "unv:555:10:1".into(),
        pid: 555,
        start_time: 10,
        name: "app-old".into(),
        identity_verified: false,
        cpu: Stat::single(20.0, base + 1000).unwrap(),
        memory: Stat::single(100.0, base + 1000).unwrap(),
        disk_bps: Stat::default(),
        disk_bytes_est: 0,
        network_bps: Stat::default(),
        network_bytes_est: 0,
        network_partial: false,
        gpu: Stat::default(),
        recorded_ms: 5000,
        partial: false,
        exited: false,
    });
    let mut f2 = empty_frame(
        "session-2",
        Granularity::Short,
        base + 10_000,
        base + 15_000,
        80.0,
    );
    f2.processes.push(ProcessFrame {
        instance_key: "unv:555:10:1".into(), // Same local seq in a new session!
        pid: 555,
        start_time: 10,
        name: "app-new".into(),
        identity_verified: false,
        cpu: Stat::single(80.0, base + 11_000).unwrap(),
        memory: Stat::single(900.0, base + 11_000).unwrap(),
        disk_bps: Stat::default(),
        disk_bytes_est: 0,
        network_bps: Stat::default(),
        network_bytes_est: 0,
        network_partial: false,
        gpu: Stat::default(),
        recorded_ms: 5000,
        partial: false,
        exited: false,
    });
    storage::write_frame(&mut conn, &f1).unwrap();
    storage::write_frame(&mut conn, &f2).unwrap();

    let recent = Arc::new(RwLock::new(RecentBuffer::new("session-3".into(), 600_000)));
    let resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 20_000,
            buckets: 20,
            cursor_ms: None,
            range: Some((base, base + 20_000)),
            overlay: None,
        },
    );
    let iv = resp.interval.unwrap();
    assert_eq!(iv.processes.len(), 2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn raw_interval_includes_disk_and_network_without_processes_and_hands_off_cleanly() {
    let dir = temp_dir("raw-handoff");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_000_000i64;

    // Persisted Short frame [base, base + 5000) with CPU 20%.
    storage::write_frame(
        &mut conn,
        &empty_frame("s1", Granularity::Short, base, base + 5_000, 20.0),
    )
    .unwrap();

    // RecentBuffer starts mid-way at base + 3000 and runs to base + 9000,
    // with NO process events (record_processes = false) but WITH disk & network.
    let mut buf = RecentBuffer::new("s1".into(), 600_000);
    let mut col = Collector::new("s1".into());
    for dt in [4000i64, 6000, 8000] {
        if let Some(acc) = col.accept(sys_event(base + dt, dt as u64, Some(60.0), 4096)) {
            buf.push(acc);
        }
        if let Some(acc) = col.accept(RawEvent {
            source: RawSource::Disks,
            wall_ms: base + dt,
            mono_ms: dt as u64,
            interval_ms: 2000,
            payload: RawPayload::Disks {
                total_read_bps: Some(1_000_000),
                total_write_bps: Some(2_000_000),
                devices: vec![],
            },
        }) {
            buf.push(acc);
        }
        if let Some(acc) = col.accept(RawEvent {
            source: RawSource::Networks,
            wall_ms: base + dt,
            mono_ms: dt as u64,
            interval_ms: 2000,
            payload: RawPayload::Networks {
                total_rx_bps: Some(500_000),
                total_tx_bps: Some(250_000),
                devices: vec![],
            },
        }) {
            buf.push(acc);
        }
    }

    let recent = Arc::new(RwLock::new(buf));
    let resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Disk,
            start_ms: base,
            end_ms: base + 10_000,
            buckets: 10,
            cursor_ms: Some(base + 6000),
            range: Some((base, base + 8_000)),
            overlay: None,
        },
    );
    let iv = resp.interval.unwrap();
    // Short [0..5000) + Raw [5000..8000) = seamless 8000ms coverage (no boundary gap!).
    assert_eq!(iv.covered_ms, 8_000);
    assert_eq!(iv.disk_read_avg, Some(1_000_000.0));
    assert_eq!(iv.disk_write_avg, Some(2_000_000.0));
    assert_eq!(iv.disk_peak, Some(3_000_000.0));
    assert_eq!(iv.network_rx_avg, Some(500_000.0));
    assert_eq!(iv.network_tx_avg, Some(250_000.0));
    assert_eq!(iv.network_peak, Some(750_000.0));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn pid_reuse_with_distinct_instances_is_never_merged() {
    let dir = temp_dir("pid-reuse");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let mut frame = empty_frame("s", Granularity::Short, 1_000_000, 1_005_000, 50.0);
    frame.processes = vec![
        ProcessFrame {
            instance_key: "inst:old".into(),
            pid: 4242,
            start_time: 100,
            name: "old-proc".into(),
            identity_verified: true,
            cpu: Stat::single(20.0, 1_001_000).unwrap(),
            memory: Stat::single(100.0, 1_001_000).unwrap(),
            disk_bps: Stat::default(),
            disk_bytes_est: 0,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 2000,
            partial: false,
            exited: true,
        },
        ProcessFrame {
            instance_key: "inst:new".into(),
            pid: 4242,
            start_time: 200,
            name: "new-proc".into(),
            identity_verified: true,
            cpu: Stat::single(80.0, 1_003_000).unwrap(),
            memory: Stat::single(500.0, 1_003_000).unwrap(),
            disk_bps: Stat::default(),
            disk_bytes_est: 0,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 3000,
            partial: false,
            exited: false,
        },
    ];
    storage::write_frame(&mut conn, &frame).unwrap();
    let loaded = storage::load_frames(&conn, Granularity::Short, 0, 2_000_000, true).unwrap();
    assert_eq!(loaded[0].processes.len(), 2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn downsampling_is_stat_equivalent_minute_atomic_and_idempotent() {
    let dir = temp_dir("downsample");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_040_000i64; // aligned to 60s
    let make_frame =
        |offset_ms: i64, cpu_sum: f64, cpu_count: u32, cpu_max: f64, max_at: i64, bytes: u64| {
            let mut f = empty_frame(
                "s",
                Granularity::Short,
                base + offset_ms,
                base + offset_ms + 5000,
                0.0,
            );
            f.cpu = Stat {
                sum: cpu_sum,
                count: cpu_count,
                max: cpu_max,
                max_at_ms: max_at,
            };
            f.memory_used = Stat::single(2048.0, base + offset_ms).unwrap();
            f.memory_total = 8192;
            f.disk_read = Stat::single(1000.0, base + offset_ms).unwrap();
            f.disk_write = Stat::single(500.0, base + offset_ms).unwrap();
            f.disk_total = Stat::single(1500.0, base + offset_ms).unwrap();
            f.devices = vec![DeviceFrame {
                kind: DeviceKind::Disk,
                device_id: "sda".into(),
                name: "sda".into(),
                primary: Stat::single(1000.0, base + offset_ms).unwrap(),
                secondary: Stat::single(500.0, base + offset_ms).unwrap(),
                tertiary: Stat::single(10.0, base + offset_ms).unwrap(),
            }];
            f.processes = vec![ProcessFrame {
                instance_key: "inst:p1".into(),
                pid: 10,
                start_time: 1,
                name: "worker".into(),
                identity_verified: true,
                cpu: Stat {
                    sum: cpu_sum,
                    count: cpu_count,
                    max: cpu_max,
                    max_at_ms: max_at,
                },
                memory: Stat::single(512.0, base + offset_ms).unwrap(),
                disk_bps: Stat::single(bytes as f64 / 5.0, base + offset_ms).unwrap(),
                disk_bytes_est: bytes,
                network_bps: Stat::default(),
                network_bytes_est: 0,
                network_partial: false,
                gpu: Stat::default(),
                recorded_ms: 5000,
                partial: false,
                exited: false,
            }];
            f
        };
    storage::write_frame(
        &mut conn,
        &make_frame(0, 100.0, 1, 100.0, base + 1000, 1000),
    )
    .unwrap();
    storage::write_frame(
        &mut conn,
        &make_frame(5000, 30.0, 3, 100.0, base + 6000, 2000),
    )
    .unwrap();

    let cfg = HistoryConfig {
        downsample_after_days: 7,
        ..HistoryConfig::default()
    };
    let now = base + 8 * 86_400_000;
    let st1 = retention::downsample_expired(&mut conn, now, cfg, 10).unwrap();
    assert_eq!(st1.consumed_short, 2);
    assert_eq!(st1.written_long, 1);

    // Repeating downsample is a no-op (idempotent).
    let st2 = retention::downsample_expired(&mut conn, now, cfg, 10).unwrap();
    assert_eq!(st2.consumed_short, 0);
    assert_eq!(st2.written_long, 0);

    let short_left = storage::load_frames(&conn, Granularity::Short, 0, i64::MAX, false).unwrap();
    assert!(short_left.is_empty());
    let long = storage::load_frames(&conn, Granularity::Long, 0, i64::MAX, true).unwrap();
    assert_eq!(long.len(), 1);
    let m = &long[0];
    assert!((m.cpu.avg().unwrap() - 32.5).abs() < 1e-6);
    assert_eq!(m.cpu.peak(), Some((100.0, base + 1000)));
    assert_eq!(m.processes[0].disk_bytes_est, 3000);
    assert_eq!(m.processes[0].recorded_ms, 10_000);
    assert_eq!(m.devices.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn overlap_between_tiers_never_double_counts() {
    let dir = temp_dir("overlap");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_040_000i64;
    storage::write_frame(
        &mut conn,
        &empty_frame("s", Granularity::Long, base, base + 60_000, 99.0),
    )
    .unwrap();
    storage::write_frame(
        &mut conn,
        &empty_frame("s", Granularity::Short, base, base + 5_000, 25.0),
    )
    .unwrap();

    let recent = Arc::new(RwLock::new(RecentBuffer::new("s".into(), 600_000)));
    let resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 60_000,
            buckets: 12,
            cursor_ms: Some(base + 1_000),
            range: Some((base, base + 60_000)),
            overlay: None,
        },
    );
    assert_eq!(resp.snapshot.unwrap().cpu_avg, Some(25.0));
    let iv = resp.interval.unwrap();
    assert_eq!(iv.cpu_avg, Some(25.0));
    assert_eq!(iv.covered_ms, 5_000);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn single_writer_lock_releases_on_disable_and_corrupt_db_stays_untouched() {
    let wait_for = |svc: &HistoryService, pred: &dyn Fn(&super::model::HistoryStatus) -> bool| {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let status = svc.status();
            if pred(&status) {
                return status;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for history status, last={status:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    let pid = std::process::id();
    let dir = temp_dir("lock");
    let db = dir.join("history.sqlite");
    let cfg = HistoryConfig::default();
    let svc1 = HistoryService::start_at(Some(db.clone()), cfg);
    wait_for(&svc1, &|s| {
        s.mode == WriterMode::Writing && s.owner_pid == Some(pid)
    });

    let svc2 = HistoryService::start_at(Some(db.clone()), cfg);
    let svc2_status = wait_for(&svc2, &|s| s.mode == WriterMode::ReadOnlyOtherWriter);
    assert_eq!(svc2_status.owner_pid, Some(pid));

    // Disabling history on svc1 releases the writer lock so svc3 can take over.
    svc1.reconfigure(HistoryConfig {
        enabled: false,
        ..cfg
    });
    wait_for(&svc1, &|s| s.mode == WriterMode::Disabled);

    let svc3 = HistoryService::start_at(Some(db.clone()), cfg);
    wait_for(&svc3, &|s| {
        s.mode == WriterMode::Writing && s.owner_pid == Some(pid)
    });

    svc3.shutdown();
    svc2.shutdown();
    svc1.shutdown();
    let _ = fs::remove_dir_all(&dir);

    // Corrupt DB must NOT be overwritten.
    let dir = temp_dir("corrupt");
    let db = dir.join("history.sqlite");
    let garbage = b"not a valid sqlite database file at all!!!";
    fs::write(&db, garbage).unwrap();
    let svc = HistoryService::start_at(Some(db.clone()), cfg);
    wait_for(&svc, &|s| s.mode == WriterMode::ReadOnlyError);
    assert_eq!(fs::read(&db).unwrap(), garbage);
    svc.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn clear_prevents_stale_writeback_and_readonly_blocks_clear() {
    let dir = temp_dir("clear");
    let db = dir.join("history.sqlite");
    let cfg = HistoryConfig {
        enabled: true,
        interval_secs: 5,
        ..HistoryConfig::default()
    };
    let svc = HistoryService::start_at(Some(db.clone()), cfg);
    std::thread::sleep(Duration::from_millis(80));

    let base = 1_700_000_000_000i64;
    let ingest = svc.ingest_handle();
    ingest.push_event(sys_event(base + 1000, 1000, Some(42.0), 1024));
    ingest.push_event(sys_event(base + 8000, 8000, Some(55.0), 2048));
    std::thread::sleep(Duration::from_millis(120));

    // Readonly mode blocks manual clear.
    assert!(svc.clear(true).is_err());
    // Writable clear wipes DB, memory cache, and assembler state.
    assert!(svc.clear(false).is_ok());
    std::thread::sleep(Duration::from_millis(80));
    let conn = storage::open_ro(&db).unwrap();
    assert!(storage::db_range(&conn).unwrap().is_none());
    svc.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn retention_deletes_expired_frames_and_orphans() {
    let dir = temp_dir("retention");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_000_000i64;
    let make = |start_ms, proc_key: &str| {
        let mut f = empty_frame(
            if start_ms == base { "old" } else { "new" },
            Granularity::Short,
            start_ms,
            start_ms + 5_000,
            15.0,
        );
        f.processes.push(ProcessFrame {
            instance_key: proc_key.into(),
            pid: 1,
            start_time: 1,
            name: "p".into(),
            identity_verified: true,
            cpu: Stat::single(10.0, start_ms).unwrap(),
            memory: Stat::default(),
            disk_bps: Stat::default(),
            disk_bytes_est: 0,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 5000,
            partial: false,
            exited: false,
        });
        f
    };
    let old_ts = base;
    let new_ts = base + 31 * 86_400_000;
    storage::write_frame(&mut conn, &make(old_ts, "inst:old")).unwrap();
    storage::write_frame(&mut conn, &make(new_ts, "inst:new")).unwrap();

    let cfg = HistoryConfig {
        retention_days: 30,
        max_size_mb: 100,
        ..HistoryConfig::default()
    };
    let stats = retention::enforce_retention(&conn, &db, new_ts + 10_000, cfg).unwrap();
    assert_eq!(stats.deleted_frames, 1);
    assert!(!stats.over_limit);
    let inst_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM process_instances", [], |r| r.get(0))
        .unwrap();
    assert_eq!(inst_count, 1);
    let sess_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sess_count, 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn query_handles_disk_only_busy_process_and_no_gpu_environment() {
    let dir = temp_dir("disk-only");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_000_000i64;
    let mut col = Collector::new("s".into());
    let mut asm = WindowAssembler::new("s".into(), 5_000, 20);
    let acc = col
        .accept(proc_event(
            base + 1000,
            1000,
            vec![proc_row(
                "inst:io",
                999,
                10,
                "dd",
                Some(0.0),
                1024,
                Some(80_000_000),
                None,
                false,
            )],
        ))
        .unwrap();
    asm.ingest(&acc);
    let flushed = asm.flush_partial();
    assert_eq!(flushed.len(), 1);
    assert_eq!(flushed[0].gpu.count, 0);
    storage::write_frame(&mut conn, &flushed[0]).unwrap();

    let recent = Arc::new(RwLock::new(RecentBuffer::new("s".into(), 600_000)));
    let resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Disk,
            start_ms: base - 5000,
            end_ms: base + 10_000,
            buckets: 10,
            cursor_ms: Some(base + 500),
            range: None,
            overlay: None,
        },
    );
    let snap = resp.snapshot.unwrap();
    assert!(snap.gpu_avg.is_none());
    assert_eq!(snap.processes[0].name, "dd");
    assert_eq!(snap.processes[0].disk_bps, Some(80_000_000.0));
    assert!(snap.processes[0].network_bps.is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn zoom_changes_real_window_and_bucket_duration_and_dominant_tier() {
    let dir = temp_dir("zoom-duration");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_040_000i64; // aligned to 60s

    // Persist 20 minutes of Short (5s) frames (240 frames) with a steady daemon
    // and a 5-second CPU spike at minute 8 (+480s..+485s).
    let mut col = Collector::new("s".into());
    let mut asm = WindowAssembler::new("s".into(), 5_000, 20);
    for sec in 1..=1_200i64 {
        let wall = base + sec * 1_000;
        let mono = sec as u64 * 1_000;
        let spike = (481..=485).contains(&sec);
        let cpu = if spike { 98.0 } else { 10.0 };
        if let Some(a) = col.accept(sys_event(wall, mono, Some(cpu), 4_000_000)) {
            for f in asm.ingest(&a) {
                storage::write_frame(&mut conn, &f).unwrap();
            }
        }
        let mut procs = vec![proc_row(
            "inst:daemon",
            100,
            1,
            "daemon",
            Some(5.0),
            1_000_000,
            None,
            None,
            false,
        )];
        if spike {
            procs.push(proc_row(
                "inst:spike",
                777,
                480,
                "spike-job",
                Some(95.0),
                2_000_000,
                None,
                None,
                sec == 485,
            ));
        }
        if let Some(a) = col.accept(proc_event(wall, mono, procs)) {
            for f in asm.ingest(&a) {
                storage::write_frame(&mut conn, &f).unwrap();
            }
        }
    }
    for f in asm.flush_partial() {
        storage::write_frame(&mut conn, &f).unwrap();
    }

    // Recent buffer holds only the last 30 seconds of raw samples.
    let recent = Arc::new(RwLock::new(RecentBuffer::new("s".into(), 60_000)));
    {
        let mut buf = recent.write().unwrap();
        let mut rcol = Collector::new("s".into());
        for sec in 1_171..=1_200i64 {
            let wall = base + sec * 1_000;
            let mono = sec as u64 * 1_000;
            if let Some(a) = rcol.accept(sys_event(wall, mono, Some(10.0), 4_000_000)) {
                buf.push(a);
            }
            if let Some(a) = rcol.accept(proc_event(
                wall,
                mono,
                vec![proc_row(
                    "inst:daemon",
                    100,
                    1,
                    "daemon",
                    Some(5.0),
                    1_000_000,
                    None,
                    None,
                    false,
                )],
            )) {
                buf.push(a);
            }
        }
    }

    let end = base + 1_200_000;

    // 1. Follow mode (cursor_ms: None) at 5m zoom vs 15m zoom shows true window
    //    coverage and process duration scaling with zoom!
    let r5m = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Cpu,
            start_ms: end - 300_000,
            end_ms: end,
            buckets: 60,
            cursor_ms: None,
            range: None,
            overlay: None,
        },
    );
    assert_eq!(r5m.detail_scope, query::DetailScope::Window);
    let iv5 = r5m.interval.expect("5m window interval");
    assert!(
        (295_000..=305_000).contains(&iv5.covered_ms),
        "5m covered={}",
        iv5.covered_ms
    );
    let d5 = iv5.processes.iter().find(|p| p.name == "daemon").unwrap();
    assert!(
        (295_000..=305_000).contains(&d5.recorded_ms),
        "5m daemon={}",
        d5.recorded_ms
    );
    // Dominant tier across 5m (4m30s Short + 30s Raw) is Short, NOT Raw!
    assert_eq!(r5m.tier_label, Some(Granularity::Short));

    let r15m = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 2,
            metric: MetricKind::Cpu,
            start_ms: end - 900_000,
            end_ms: end,
            buckets: 60,
            cursor_ms: None,
            range: None,
            overlay: None,
        },
    );
    let iv15 = r15m.interval.expect("15m window interval");
    assert!(
        (895_000..=905_000).contains(&iv15.covered_ms),
        "15m covered={}",
        iv15.covered_ms
    );
    let d15 = iv15.processes.iter().find(|p| p.name == "daemon").unwrap();
    assert!(
        (895_000..=905_000).contains(&d15.recorded_ms),
        "15m daemon={}",
        d15.recorded_ms
    );
    assert!(d15.recorded_ms > d5.recorded_ms * 2);

    // 2. Paused cursor on a 1h zoomed chart (60 buckets => 60s/bucket):
    //    Cursor lands at +465s (15s BEFORE the 5s spike at +480..485s), still in
    //    the same 60s chart column [450s..510s) => bucket aggregation catches the
    //    spike process AND reports ~60s bucket duration (not a 1s/5s instant)!
    let r1h_cursor = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 3,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 3_600_000,
            buckets: 60,
            cursor_ms: Some(base + 480_000 + 20_000), // inside [480s, 540s) bucket
            range: None,
            overlay: None,
        },
    );
    assert!(matches!(
        r1h_cursor.detail_scope,
        query::DetailScope::Bucket { start_ms, end_ms } if end_ms - start_ms == 60_000
    ));
    let iv_bucket = r1h_cursor.interval.expect("bucket interval");
    assert!(
        (55_000..=65_000).contains(&iv_bucket.covered_ms),
        "bucket covered={}",
        iv_bucket.covered_ms
    );
    assert!(
        iv_bucket.processes.iter().any(|p| p.name == "spike-job"),
        "wide chart bucket must capture short spike process inside that column"
    );
    let daemon_bucket = iv_bucket
        .processes
        .iter()
        .find(|p| p.name == "daemon")
        .unwrap();
    assert!(
        (55_000..=65_000).contains(&daemon_bucket.recorded_ms),
        "bucket daemon duration={}",
        daemon_bucket.recorded_ms
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn interval_partial_only_triggers_for_incomplete_dropped_or_boundary_split_frames() {
    let dir = temp_dir("partial-semantics");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_000_000i64;

    // Two complete 5s frames inside a much wider 60s window (leaves a 50s gap).
    storage::write_frame(
        &mut conn,
        &empty_frame("s", Granularity::Short, base + 10_000, base + 15_000, 20.0),
    )
    .unwrap();
    storage::write_frame(
        &mut conn,
        &empty_frame("s", Granularity::Short, base + 15_000, base + 20_000, 40.0),
    )
    .unwrap();

    let recent = Arc::new(RwLock::new(RecentBuffer::new("s".into(), 60_000)));

    // 1. Plain gap / shorter recorded span than the window must NOT mark partial.
    let gap_resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 60_000,
            buckets: 60,
            cursor_ms: None,
            range: None,
            overlay: None,
        },
    );
    let gap_iv = gap_resp.interval.expect("gap window interval");
    assert_eq!(gap_iv.covered_ms, 10_000);
    assert!(
        !gap_iv.partial,
        "missing time / gap alone must not set partial"
    );

    // 2. Query range slicing through the middle of a coarse frame MUST mark partial.
    let split_resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 2,
            metric: MetricKind::Cpu,
            start_ms: base + 12_000,
            end_ms: base + 20_000,
            buckets: 10,
            cursor_ms: None,
            range: Some((base + 12_000, base + 20_000)),
            overlay: None,
        },
    );
    assert!(
        split_resp.interval.expect("split interval").partial,
        "slicing across a coarse frame boundary must set partial"
    );

    // 3. Incomplete underlying frame (`coverage.partial`) MUST mark partial.
    let mut incomplete = empty_frame("s", Granularity::Short, base + 30_000, base + 35_000, 50.0);
    incomplete.coverage.recorded_ms = 2_000;
    incomplete.coverage.partial = true;
    storage::write_frame(&mut conn, &incomplete).unwrap();

    let inc_resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 3,
            metric: MetricKind::Cpu,
            start_ms: base + 30_000,
            end_ms: base + 35_000,
            buckets: 10,
            cursor_ms: None,
            range: None,
            overlay: None,
        },
    );
    assert!(
        inc_resp
            .interval
            .expect("incomplete frame interval")
            .partial,
        "incomplete frame must set partial"
    );

    // 4. Dropped samples (`coverage.dropped > 0`) MUST mark partial.
    let mut dropped_frame =
        empty_frame("s", Granularity::Short, base + 40_000, base + 45_000, 60.0);
    dropped_frame.coverage.dropped = 3;
    storage::write_frame(&mut conn, &dropped_frame).unwrap();

    let drop_resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 4,
            metric: MetricKind::Cpu,
            start_ms: base + 40_000,
            end_ms: base + 45_000,
            buckets: 10,
            cursor_ms: None,
            range: None,
            overlay: None,
        },
    );
    assert!(
        drop_resp.interval.expect("dropped frame interval").partial,
        "dropped samples must set partial"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn aligned_buckets_stay_stable_across_live_ticks_and_suppress_incomplete_long_tail() {
    let dir = temp_dir("aligned-buckets");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_040_000i64; // aligned to 60s

    // Write 3 complete 1-minute windows (in 5s Short frames) + 10s of an in-progress 4th minute.
    for i in 0..38i64 {
        let ws = base + i * 5_000;
        let cpu = if i == 12 { 92.0 } else { 20.0 };
        storage::write_frame(
            &mut conn,
            &empty_frame("s", Granularity::Short, ws, ws + 5_000, cpu),
        )
        .unwrap();
    }
    let recent = Arc::new(RwLock::new(RecentBuffer::new("s".into(), 60_000)));

    // Query a 1h window (60 buckets => 60s aligned step) at two different live ticks
    // inside the same in-progress minute (+185s and +190s).
    let q1 = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Cpu,
            start_ms: base - 3_415_000,
            end_ms: base + 185_000,
            buckets: 60,
            cursor_ms: None,
            range: None,
            overlay: None,
        },
    );
    let q2 = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 2,
            metric: MetricKind::Cpu,
            start_ms: base - 3_410_000,
            end_ms: base + 190_000,
            buckets: 60,
            cursor_ms: None,
            range: None,
            overlay: None,
        },
    );

    // Every bucket boundary is aligned to 60_000ms.
    for b in &q1.chart {
        assert_eq!(b.start_ms % 60_000, 0);
        assert_eq!(b.end_ms - b.start_ms, 60_000);
    }
    // Populated completed buckets are bit-for-bit identical across ticks (no jitter).
    let pop1: Vec<_> = q1
        .chart
        .iter()
        .filter(|b| b.count > 0)
        .map(|b| (b.start_ms, b.max))
        .collect();
    let pop2: Vec<_> = q2
        .chart
        .iter()
        .filter(|b| b.count > 0)
        .map(|b| (b.start_ms, b.max))
        .collect();
    assert_eq!(pop1, pop2);
    // In-progress 4th minute [base+180s, base+240s) is suppressed in live follow mode.
    assert_eq!(pop1.len(), 3);
    assert!(pop1.iter().all(|(s, _)| *s < base + 180_000));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn gap_reason_classifies_sleep_not_running_disabled_and_clock_jump() {
    let dir = temp_dir("gap-reasons");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_000_000i64;

    // Session 1 at [base, base+5s), Session 2 at [base+30s, base+35s) => NotRunning between them.
    storage::write_frame(
        &mut conn,
        &empty_frame("sess-1", Granularity::Short, base, base + 5_000, 10.0),
    )
    .unwrap();
    storage::write_frame(
        &mut conn,
        &empty_frame(
            "sess-2",
            Granularity::Short,
            base + 30_000,
            base + 35_000,
            15.0,
        ),
    )
    .unwrap();
    // Session 2 later at [base+90s, base+95s) with an explicit Sleep gap marker at [base+35s, base+85s).
    storage::write_frame(
        &mut conn,
        &empty_frame(
            "sess-2",
            Granularity::Short,
            base + 90_000,
            base + 95_000,
            20.0,
        ),
    )
    .unwrap();
    storage::write_gap(
        &conn,
        GapMarker {
            start_ms: base + 35_000,
            end_ms: base + 85_000,
            reason: GapReason::Sleep,
        },
    )
    .unwrap();

    // Explicit Disabled gap marker at [base+95s, base+130s).
    storage::write_gap(
        &conn,
        GapMarker {
            start_ms: base + 95_000,
            end_ms: base + 130_000,
            reason: GapReason::Disabled,
        },
    )
    .unwrap();

    let recent = Arc::new(RwLock::new(RecentBuffer::new("sess-2".into(), 60_000)));

    let r_not_running = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 150_000,
            buckets: 30,
            cursor_ms: Some(base + 15_000),
            range: None,
            overlay: None,
        },
    );
    assert_eq!(r_not_running.gap_reason, Some(GapReason::NotRunning));

    let r_sleep = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 2,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 150_000,
            buckets: 30,
            cursor_ms: Some(base + 60_000),
            range: None,
            overlay: None,
        },
    );
    assert_eq!(r_sleep.gap_reason, Some(GapReason::Sleep));

    let r_disabled = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 3,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 150_000,
            buckets: 30,
            cursor_ms: Some(base + 110_000),
            range: None,
            overlay: None,
        },
    );
    assert_eq!(r_disabled.gap_reason, Some(GapReason::Disabled));

    // Collector detects sleep vs rollback directly.
    let mut col = Collector::new("s".into());
    let _ = col.accept(sys_event(base + 1_000, 1_000, Some(10.0), 100));
    let sleep_ev = col
        .accept(sys_event(base + 60_000, 2_000, Some(10.0), 100))
        .unwrap();
    assert_eq!(sleep_ev.gap.map(|g| g.reason), Some(GapReason::Sleep));
    let jump_ev = col
        .accept(sys_event(base + 30_000, 3_000, Some(10.0), 100))
        .unwrap();
    assert_eq!(jump_ev.gap.map(|g| g.reason), Some(GapReason::ClockJump));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn overlay_query_tracks_single_instance_and_grouped_program_series() {
    let dir = temp_dir("overlay-series");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_000_000i64;

    let mut f = empty_frame("s", Granularity::Short, base, base + 5_000, 80.0);
    f.processes = vec![
        ProcessFrame {
            instance_key: "inst:w1".into(),
            pid: 10,
            start_time: 1,
            name: "worker".into(),
            identity_verified: true,
            cpu: Stat::single(30.0, base + 1_000).unwrap(),
            memory: Stat::single(100.0, base + 1_000).unwrap(),
            disk_bps: Stat::default(),
            disk_bytes_est: 0,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 5_000,
            partial: false,
            exited: false,
        },
        ProcessFrame {
            instance_key: "inst:w2".into(),
            pid: 11,
            start_time: 2,
            name: "worker".into(),
            identity_verified: true,
            cpu: Stat::single(25.0, base + 1_000).unwrap(),
            memory: Stat::single(200.0, base + 1_000).unwrap(),
            disk_bps: Stat::default(),
            disk_bytes_est: 0,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 5_000,
            partial: false,
            exited: false,
        },
    ];
    storage::write_frame(&mut conn, &f).unwrap();

    let recent = Arc::new(RwLock::new(RecentBuffer::new("s".into(), 60_000)));
    let single = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 10_000,
            buckets: 2,
            cursor_ms: None,
            range: None,
            overlay: Some(query::OverlayTarget::Instance {
                key: "inst:w1".into(),
                name: "worker".into(),
            }),
        },
    );
    let ov_single = single.overlay_chart.expect("instance overlay");
    assert_eq!(ov_single[0], Some(30.0));
    assert_eq!(ov_single[1], None);

    let grouped = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 2,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 10_000,
            buckets: 2,
            cursor_ms: None,
            range: None,
            overlay: Some(query::OverlayTarget::Program {
                name: "worker".into(),
            }),
        },
    );
    let ov_grouped = grouped.overlay_chart.expect("program overlay");
    assert_eq!(ov_grouped[0], Some(55.0));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_process_group_aggregation_avoids_summing_sequential_instances() {
    let dir = temp_dir("concurrent-groups");
    let db = dir.join("history.sqlite");
    let mut conn = storage::open_rw(&db).unwrap();
    let base = 1_700_000_000_000i64;

    // 1) Persisted Short frames:
    // Frame 0 [base, base+5s): rustc PID 101 (40% CPU, 200B mem, 1000B disk, exited)
    //                        + rustc PID 102 (30% CPU, 150B mem, 500B disk, live) -> 2 concurrent!
    let mut f0 = empty_frame("s", Granularity::Short, base, base + 5_000, 70.0);
    f0.processes = vec![
        ProcessFrame {
            instance_key: "inst:r1".into(),
            pid: 101,
            start_time: 1,
            name: "rustc".into(),
            identity_verified: true,
            cpu: Stat::single(40.0, base + 2_000).unwrap(),
            memory: Stat::single(200.0, base + 2_000).unwrap(),
            disk_bps: Stat::single(200.0, base + 2_000).unwrap(),
            disk_bytes_est: 1_000,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 5_000,
            partial: false,
            exited: true,
        },
        ProcessFrame {
            instance_key: "inst:r2".into(),
            pid: 102,
            start_time: 2,
            name: "rustc".into(),
            identity_verified: true,
            cpu: Stat::single(30.0, base + 2_000).unwrap(),
            memory: Stat::single(150.0, base + 2_000).unwrap(),
            disk_bps: Stat::single(100.0, base + 2_000).unwrap(),
            disk_bytes_est: 500,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 5_000,
            partial: false,
            exited: false,
        },
    ];
    // Frame 1 [base+5s, base+10s): rustc PID 103 alone (50% CPU, 300B mem, 2000B disk, exited) -> 1 concurrent!
    let mut f1 = empty_frame("s", Granularity::Short, base + 5_000, base + 10_000, 50.0);
    f1.processes = vec![ProcessFrame {
        instance_key: "inst:r3".into(),
        pid: 103,
        start_time: 3,
        name: "rustc".into(),
        identity_verified: true,
        cpu: Stat::single(50.0, base + 7_000).unwrap(),
        memory: Stat::single(300.0, base + 7_000).unwrap(),
        disk_bps: Stat::single(400.0, base + 7_000).unwrap(),
        disk_bytes_est: 2_000,
        network_bps: Stat::default(),
        network_bytes_est: 0,
        network_partial: false,
        gpu: Stat::default(),
        recorded_ms: 5_000,
        partial: false,
        exited: true,
    }];
    storage::write_frame(&mut conn, &f0).unwrap();
    storage::write_frame(&mut conn, &f1).unwrap();

    // 2) Persisted Long (1m) frame with 3 sequential 5s `cc1` jobs (never concurrent: 1 at a time):
    let mut long_f = empty_frame("s", Granularity::Long, base - 60_000, base, 60.0);
    long_f.processes = (0..3)
        .map(|i| ProcessFrame {
            instance_key: format!("inst:cc{i}"),
            pid: 200 + i,
            start_time: 10 + u64::from(i),
            name: "cc1".into(),
            identity_verified: true,
            cpu: Stat::single(60.0, base - 50_000 + i64::from(i) * 10_000).unwrap(),
            memory: Stat::single(250.0, base - 50_000 + i64::from(i) * 10_000).unwrap(),
            disk_bps: Stat::default(),
            disk_bytes_est: 100,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 5_000,
            partial: true,
            exited: true,
        })
        .collect();
    storage::write_frame(&mut conn, &long_f).unwrap();

    // 3) Raw in-memory tier [base+10s, base+12s): two sequential single-instance `rustc` ticks:
    //    t=11s: PID 104 (60% CPU, 100B mem)
    //    t=12s: PID 105 (80% CPU, 400B mem)
    let recent = Arc::new(RwLock::new(RecentBuffer::new("s".into(), 60_000)));
    {
        let mut col = Collector::new("s".into());
        let mut buf = recent.write().unwrap();
        for (dt, pid, key, cpu, mem) in [
            (11_000, 104, "inst:r4", 60.0, 100u64),
            (12_000, 105, "inst:r5", 80.0, 400u64),
        ] {
            if let Some(a) = col.accept(sys_event(base + dt, dt as u64, Some(cpu), 4000)) {
                buf.push(a);
            }
            if let Some(a) = col.accept(proc_event(
                base + dt,
                dt as u64,
                vec![proc_row(
                    key,
                    pid,
                    u64::from(pid),
                    "rustc",
                    Some(cpu),
                    mem,
                    None,
                    None,
                    true,
                )],
            )) {
                buf.push(a);
            }
        }
    }

    // Query covering Short [base, base+10s) + Raw [base+10s, base+12s) (12s total):
    let resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 1,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 12_000,
            buckets: 12,
            cursor_ms: None,
            range: Some((base, base + 12_000)),
            overlay: None,
        },
    );
    let iv = resp.interval.expect("interval stats");
    let rustc = iv
        .process_groups
        .iter()
        .find(|g| g.name == "rustc")
        .expect("rustc group stats");
    // 5 total historical instances, but at most 2 ever ran concurrently (f0).
    assert_eq!(rustc.total_instances, 5);
    assert_eq!(rustc.max_concurrent, 2);
    // Peak CPU is max(70, 50, 60, 80) = 80%, NOT 40+30+50+60+80 = 260%!
    assert!((rustc.cpu_peak.unwrap() - 80.0).abs() < 1e-6, "{rustc:?}");
    // Duration-weighted avg CPU = (70*5 + 50*5 + 60*1 + 80*1) / 12 = 740 / 12 = 61.6667%
    assert!(
        (rustc.cpu_avg.unwrap() - (740.0 / 12.0)).abs() < 1e-3,
        "{rustc:?}"
    );
    // Peak memory is max(350, 300, 100, 400) = 400, NOT 1150!
    assert!(
        (rustc.memory_peak.unwrap() - 400.0).abs() < 1e-6,
        "{rustc:?}"
    );
    // Disk bytes ARE additive over time: 1000 + 500 + 2000 = 3500.
    assert_eq!(rustc.disk_bytes_est, 3_500);
    // Total covered presence duration across all frames/ticks = 5s + 5s + 2s = 12s.
    assert_eq!(rustc.recorded_ms, 12_000);
    assert!(!rustc.all_exited);

    // Query covering the Long (1m) frame with 3 sequential 5s cc1 jobs:
    let long_resp = query::execute_with_conn(
        Some(&conn),
        &recent,
        &QueryRequest {
            seq: 2,
            metric: MetricKind::Cpu,
            start_ms: base - 60_000,
            end_ms: base,
            buckets: 10,
            cursor_ms: None,
            range: Some((base - 60_000, base)),
            overlay: Some(query::OverlayTarget::Program { name: "cc1".into() }),
        },
    );
    let long_iv = long_resp.interval.expect("long interval");
    let cc1 = long_iv
        .process_groups
        .iter()
        .find(|g| g.name == "cc1")
        .expect("cc1 group stats");
    assert_eq!(cc1.total_instances, 3);
    // Sequential 5s jobs summing to 15s <= 60s frame => max_concurrent = 1, peak = 60% / 250B (NOT 180% / 750B!).
    assert_eq!(cc1.max_concurrent, 1);
    assert!((cc1.cpu_peak.unwrap() - 60.0).abs() < 1e-6, "{cc1:?}");
    assert!((cc1.cpu_avg.unwrap() - 60.0).abs() < 1e-6, "{cc1:?}");
    assert!((cc1.memory_peak.unwrap() - 250.0).abs() < 1e-6, "{cc1:?}");
    assert_eq!(cc1.recorded_ms, 15_000);
    assert!(cc1.all_exited);
    // Program overlay curve uses the same concurrent peak (60%, not 180%).
    let ov_cc1 = long_resp.overlay_chart.expect("cc1 overlay");
    assert!(
        ov_cc1.iter().flatten().all(|&v| (v - 60.0).abs() < 1e-6),
        "{ov_cc1:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn readonly_service_loads_wal_history_and_burst_queries_never_starve() {
    let dir = temp_dir("ro-wal-burst");
    let db = dir.join("history.sqlite");
    let base = 1_700_000_000_000i64;

    // Hold the writer lock and an active WAL-mode RW connection (simulating another writer).
    let _lock = match storage::acquire_writer_lock(&dir) {
        storage::LockResult::Acquired(lock) => lock,
        _ => panic!("expected writer lock"),
    };
    let mut writer_conn = storage::open_rw(&db).unwrap();
    for i in 0..10i64 {
        let mut f = empty_frame(
            "other-writer",
            Granularity::Short,
            base + i * 5_000,
            base + (i + 1) * 5_000,
            30.0 + i as f64,
        );
        f.processes.push(ProcessFrame {
            instance_key: "inst:live".into(),
            pid: 777,
            start_time: 10,
            name: "app-worker".into(),
            identity_verified: true,
            cpu: Stat::single(30.0 + i as f64, base + i * 5_000 + 1_000).unwrap(),
            memory: Stat::single(128.0 * 1024.0 * 1024.0, base + i * 5_000 + 1_000).unwrap(),
            disk_bps: Stat::default(),
            disk_bytes_est: 0,
            network_bps: Stat::default(),
            network_bytes_est: 0,
            network_partial: false,
            gpu: Stat::default(),
            recorded_ms: 5_000,
            partial: false,
            exited: false,
        });
        storage::write_frame(&mut writer_conn, &f).unwrap();
    }

    // Start a secondary HistoryService against the same DB (ReadOnlyOtherWriter).
    let svc = HistoryService::start_at(Some(db.clone()), HistoryConfig::default());

    // Fire a burst of 40 rapid queries (well above old channel capacity of 16);
    // the latest query must NEVER be dropped and must load all WAL frames cleanly.
    let mut last_seq = 0;
    for _ in 0..40 {
        last_seq = svc.request_query(QueryRequest {
            seq: 0,
            metric: MetricKind::Cpu,
            start_ms: base,
            end_ms: base + 50_000,
            buckets: 20,
            cursor_ms: None,
            range: None,
            overlay: None,
        });
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let resp = loop {
        if let Some(r) = svc.try_query_result() {
            break r;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "query timed out waiting for seq {last_seq}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(resp.seq, last_seq);
    assert_eq!(resp.db_range, Some((base, base + 50_000)));
    assert!(
        resp.chart.iter().any(|b| b.count > 0),
        "WAL frames must be loaded in read-only mode"
    );
    let iv = resp.interval.expect("interval stats loaded from WAL");
    assert!(iv.processes.iter().any(|p| p.name == "app-worker"));

    svc.shutdown();
    drop(writer_conn);
    let _ = fs::remove_dir_all(&dir);
}

use taskmgr_tui::{
    ProcessKey, ProcessRow, Snapshot,
    query::{Field, Filter, Unit},
};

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

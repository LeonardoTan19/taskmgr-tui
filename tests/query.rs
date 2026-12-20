use taskmgr_tui::{
    ProcessKey, ProcessRow, Snapshot,
    query::{Field, Filter, Unit},
};

#[test]
fn compound_query_preserves_missing_cpu_and_uses_bytes() {
    let mut snapshot = Snapshot::default();
    let rows = [None, Some(0.), Some(5.)]
        .into_iter()
        .enumerate()
        .map(|(i, cpu_percent)| ProcessRow {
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
            memory_bytes: 1024,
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
        [2, 3]
    );
    assert_eq!(Field::Memory.unit(), Unit::Bytes);
    assert_eq!(Field::Cpu.unit(), Unit::Percent);
}

use criterion::{Criterion, criterion_group, criterion_main};
use std::{
    hint::black_box,
    sync::Arc,
    time::{Duration, Instant},
};
use taskmgr_tui::{Project, Snapshot, SystemInfo, chart_points};

fn performance(c: &mut Criterion) {
    let mut snapshot = Snapshot::default();
    let sample = SystemInfo {
        cpu_percent: Some(50.),
        cores: vec![Some(25.); 256],
        ..Default::default()
    };
    let now = Instant::now();
    for i in (0..1000).rev() {
        snapshot.system.history.push_back((
            now - Duration::from_millis(i * 50),
            Arc::new(sample.project(&mut Arc::default())),
        ));
    }
    c.bench_function("performance/cpu_points/1000", |b| {
        b.iter(|| {
            chart_points(
                black_box(&snapshot.system),
                now,
                Duration::from_secs(60),
                |p| p.cpu_percent.get(),
            )
        })
    });
}

criterion_group!(benches, performance);
criterion_main!(benches);

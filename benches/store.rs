use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use std::{sync::Arc, time::Duration};
use taskmgr_tui::bench::{Domain, Snapshot, Store, SystemInfo};

fn history(c: &mut Criterion) {
    let store = Store::default();
    let sample = SystemInfo {
        cores: vec![Some(50.); 256],
        ..Default::default()
    };
    let publish =
        |data| store.publish_domain(|s| &mut s.system, Ok(data), 1000, &mut Arc::default());
    for _ in 0..1000 {
        publish(sample.clone());
    }
    c.bench_function("store/publish/256_cores", |b| {
        b.iter_batched(|| sample.clone(), publish, BatchSize::SmallInput)
    });

    let mut frame = Snapshot::default();
    let window = Duration::from_secs(60);
    store.update_frame(&mut frame, Domain::Performance, window);
    c.bench_function("store/update_frame/1000", |b| {
        // Publish once before each timed read so the frame always has one new point.
        b.iter_batched(
            || publish(sample.clone()),
            |()| store.update_frame(&mut frame, Domain::Performance, window),
            BatchSize::PerIteration,
        );
    });
    assert_eq!(frame.system.history.len(), 1000);
    assert!(!store.update_frame(&mut frame, Domain::Performance, window));
    c.bench_function("store/update_frame/idle/1000", |b| {
        b.iter(|| {
            std::hint::black_box(store.update_frame(
                std::hint::black_box(&mut frame),
                Domain::Performance,
                window,
            ))
        })
    });
}

criterion_group!(benches, history);
criterion_main!(benches);

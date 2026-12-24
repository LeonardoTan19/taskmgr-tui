use std::{cell::OnceCell, hint::black_box, sync::Arc, time::Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use ratatui::{Terminal, backend::TestBackend};
use taskmgr_tui::bench::{
    DomainView, PageAction, PageCtx, Pages, ProcessKey, ProcessRow, ProcessSort, ProcessView,
    SampleState, Snapshot,
};

fn processes(c: &mut Criterion) {
    let user: Arc<str> = "worker".into();
    let rows = (1..=10_000)
        .map(|pid| ProcessRow {
            key: ProcessKey {
                pid,
                start_time: 42,
            },
            instance: Some(1),
            parent: None,
            can_terminate: true,
            exited: false,
            name: format!("Worker-{pid}"),
            user: Some(user.clone()),
            memory_bytes: u64::from(pid * 7919 % 10000),
            cpu_percent: None,
            metrics: None,
        })
        .collect::<Vec<_>>();

    let tree = OnceCell::new();
    let mut view = ProcessView {
        sort: ProcessSort::Memory,
        ..Default::default()
    };
    for (name, query) in [("sort", ""), ("filter_sort", "worker-1")] {
        view.filter.set(query.into());
        c.bench_function(&format!("processes/{name}/10000"), |b| {
            b.iter(|| view.flatten(black_box(&rows), &tree))
        });
    }

    let snapshot = Snapshot {
        processes: DomainView {
            data: Some(Arc::new(rows)),
            state: SampleState::Ready,
            sampled_instant: Some(Instant::now()),
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = PageCtx {
        snapshot: &snapshot,
        readonly: true,
        message: None,
        confirm: None,
        recording: None,
        termination: "",
    };
    let mut pages = Pages::default();
    let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    let mut down = true;
    c.bench_function("processes/render/120x40", |b| {
        b.iter(|| {
            pages.handle(
                if down {
                    PageAction::Down
                } else {
                    PageAction::Up
                },
                &ctx,
            );
            down = !down;
            term.draw(|f| pages.draw(f, &ctx)).unwrap();
        });
    });
}

criterion_group!(benches, processes);
criterion_main!(benches);

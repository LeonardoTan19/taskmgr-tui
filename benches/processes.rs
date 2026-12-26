use std::{cell::OnceCell, hint::black_box, sync::Arc, time::Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use ratatui::{Terminal, backend::TestBackend};
use taskmgr_tui::bench::{
    DomainView, PageAction, PageCtx, Pages, ProcessKey, ProcessMode, ProcessRow, ProcessSort,
    ProcessView, SampleState, Snapshot,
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
            parent: (pid > 1).then_some(pid / 2),
            can_terminate: true,
            exited: false,
            name: format!("Worker-{pid}"),
            user: Some(user.clone()),
            memory_bytes: u64::from(pid * 7919 % 10000),
            cpu_percent: None,
            metrics: None,
        })
        .collect::<Vec<_>>();

    for (name, query) in [("sort", ""), ("filter_sort", "worker-1")] {
        let mut view = ProcessView {
            sort: ProcessSort::Memory,
            ..Default::default()
        };
        view.filter.set(query.into());
        let tree = OnceCell::new();
        c.bench_function(&format!("processes/list/{name}/10000"), |b| {
            b.iter(|| black_box(view.flatten(black_box(&rows), &tree)))
        });
    }

    let mut view = ProcessView {
        mode: ProcessMode::Tree,
        sort: ProcessSort::Memory,
        ..Default::default()
    };
    for (name, query) in [("sort", ""), ("filter_sort", "worker-1")] {
        view.filter.set(query.into());
        let tree = OnceCell::new();
        let _ = view.flatten(&rows, &tree);
        c.bench_function(&format!("processes/tree/{name}/10000"), |b| {
            b.iter(|| black_box(view.flatten(black_box(&rows), &tree)))
        });
    }
    view.filter.set("worker-1".into());
    c.bench_function("processes/tree_rebuild/filter_sort/10000", |b| {
        b.iter(|| {
            let tree = OnceCell::new();
            black_box(view.flatten(black_box(&rows), &tree))
        })
    });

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
        sidebar_collapsed: false,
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

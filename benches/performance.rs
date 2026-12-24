use criterion::{Criterion, criterion_group, criterion_main};
use ratatui::{Terminal, backend::TestBackend};
use std::{
    hint::black_box,
    sync::Arc,
    time::{Duration, Instant},
};
use taskmgr_tui::bench::{Domain, PageAction, PageCtx, Pages, PerformanceAction};
use taskmgr_tui::bench::{Project, Snapshot, SystemInfo, chart_points};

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
    snapshot.system.data = Some(Arc::new(sample));
    let ctx = PageCtx {
        snapshot: &snapshot,
        readonly: true,
        message: None,
        confirm: None,
        recording: None,
        termination: "",
    };
    for (width, height) in [(80, 24), (160, 50)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut pages = Pages::default();
        pages.active = Domain::Performance;
        terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
        pages.handle(PageAction::Performance(PerformanceAction::Toggle), &ctx);
        terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
        pages.handle(PageAction::Down, &ctx);
        c.bench_function(&format!("performance/cores_256/{width}x{height}"), |b| {
            b.iter(|| {
                for action in [PageAction::Down, PageAction::Up] {
                    pages.handle(action, &ctx);
                    terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
                }
            })
        });
    }
}

criterion_group!(benches, performance);
criterion_main!(benches);

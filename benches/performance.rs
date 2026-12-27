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
    let sample = SystemInfo {
        cpu_percent: Some(50.),
        cores: vec![Some(25.); 256],
        ..Default::default()
    };
    // Compress 1000 samples into 5 seconds so wall-clock runs do not age the
    // oldest points out of the 60 second window while a benchmark is running.
    let snapshot = |now: Instant| {
        let mut snapshot = Snapshot::default();
        for i in (0..1000).rev() {
            snapshot.system.history.push_back((
                now - Duration::from_millis(i * 5),
                Arc::new(sample.project(&mut Arc::default())),
            ));
        }
        snapshot
    };
    let now = Instant::now();
    let history = snapshot(now);
    c.bench_function("performance/cpu_points/1000", |b| {
        b.iter(|| {
            black_box(chart_points(
                black_box(&history.system),
                black_box(now),
                Duration::from_secs(60),
                |p| p.cpu_percent.get(),
            ))
        })
    });

    for (width, height) in [(80, 24), (160, 50)] {
        let mut snapshot = snapshot(Instant::now());
        snapshot.system.data = Some(Arc::new(sample.clone()));
        let ctx = PageCtx {
            snapshot: &snapshot,
            readonly: true,
            message: None,
            confirm: None,
            recording: None,
            sidebar_collapsed: false,
            termination: "",
        };
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut pages = Pages::default();
        pages.active = Domain::Performance;
        terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
        for mode in ["overall", "grid"] {
            if mode == "grid" {
                pages.handle(PageAction::Performance(PerformanceAction::Grid), &ctx);
            }
            terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
            for reuse in [false, true] {
                let pass = if reuse { "tick" } else { "refresh" };
                c.bench_function(
                    &format!("performance/cpu_256/{mode}/{pass}/{width}x{height}"),
                    |b| {
                        b.iter(|| {
                            if reuse {
                                assert!(
                                    pages.prepare_chart_tick(
                                        Instant::now() + Duration::from_secs(60)
                                    )
                                );
                            }
                            terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
                        })
                    },
                );
            }
        }
        pages.handle(PageAction::Performance(PerformanceAction::Grid), &ctx);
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
        // Same frame with only the timeline advancing: reuse the cached metric
        // and history projection instead of recomputing for the selected core.
        c.bench_function(
            &format!("performance/cores_256/reuse/{width}x{height}"),
            |b| {
                b.iter(|| {
                    black_box(pages.prepare_chart_tick(Instant::now() + Duration::from_secs(1)));
                    terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
                })
            },
        );
    }
}

criterion_group!(benches, performance);
criterion_main!(benches);

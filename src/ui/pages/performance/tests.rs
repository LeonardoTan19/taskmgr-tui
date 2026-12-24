use super::view::{draw_bars, draw_metric};
use super::*;
use crate::collect::history::Project;
use crate::ui::theme::palette;
use crate::{
    collect::Snapshot,
    core::{DiskInfo, SourceError, SystemInfo},
};
use ratatui::{Terminal, backend::TestBackend};
use std::{sync::Arc, time::Duration};

fn metric(s: &Snapshot, row: &Row) -> Metric {
    super::metric(
        s,
        row,
        Window {
            origin: Instant::now(),
            now: Instant::now(),
            span: Duration::from_secs(60),
        },
    )
}

fn render(page: &mut PerformancePage, s: &Snapshot, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|f| {
            page.draw(
                f,
                &PageCtx {
                    snapshot: s,
                    readonly: true,
                    message: None,
                    confirm: None,
                    recording: None,
                    termination: "",
                },
            )
        })
        .unwrap();
    terminal.backend().to_string()
}
#[test]
fn handles_empty_failed_and_tiny_views() {
    crate::i18n::select("zh-CN");
    let mut s = Snapshot::default();
    let mut page = PerformancePage::default();
    let empty = render(&mut page, &s, 100, 24);
    assert!(
        empty.lines().nth(1).unwrap().contains("CPU · 整机  —"),
        "{empty}"
    );
    page.handle(PageAction::End);
    s.gpus.state = SampleState::Failed(SourceError::Unsupported);
    assert!(render(&mut page, &s, 100, 24).contains("不支持"));
    assert!(render(&mut page, &s, 12, 3).contains("请放大终端"));
    render(&mut page, &s, 24, 6);
    page.handle(PageAction::Home);
    page.handle(PageAction::Up);
    assert_eq!(page.selected, 0);
}
#[test]
fn selected_series_uses_real_times_and_omits_missing_values() {
    let now = Instant::now();
    let mut s = Snapshot::default();
    let a = Arc::new(SystemInfo {
        cpu_percent: Some(20.),
        cores: vec![Some(30.)],
        ..Default::default()
    });
    let b = Arc::new(SystemInfo {
        cpu_percent: None,
        cores: vec![Some(50.)],
        ..Default::default()
    });
    s.system.data = Some(b.clone());
    s.system.history = vec![
        (
            now - Duration::from_secs(7),
            Arc::new(a.project(&mut Arc::default())),
        ),
        (now, Arc::new(b.project(&mut Arc::default()))),
    ]
    .into();
    let mut page = PerformancePage::default();
    page.update(&s);
    let cpu = metric(&s, &page.rows[0]);
    assert_eq!(
        cpu.series[0].values,
        vec![(now - Duration::from_secs(7), 20.)]
    );
    assert!(cpu.detail.contains('—'));
    page.handle(PageAction::Performance(PerformanceAction::Toggle));
    page.update(&s);
    assert_eq!(metric(&s, &page.rows[1]).series[0].values.len(), 2);
}
#[test]
fn memory_chart_scales_to_capacity_for_combined_and_individual_views() {
    let mut s = Snapshot::default();
    s.system.data = Some(Arc::new(SystemInfo {
        memory_total: 4096,
        swap_total: 8192,
        ..Default::default()
    }));
    let mut page = PerformancePage::default();
    page.selected = 1;
    page.update(&s);
    page.handle(PageAction::Performance(PerformanceAction::Toggle));
    for (row, top) in [(1, "8.0 KiB"), (2, "4.0 KiB"), (3, "8.0 KiB")] {
        page.selected = row;
        let screen = render(&mut page, &s, 100, 24);
        // Skip the summary, which also displays total capacity.
        assert!(
            screen
                .lines()
                .skip_while(|line| !line.contains("●"))
                .nth(1)
                .is_some_and(|line| line.contains(top)),
            "{screen}"
        );
    }
}

#[test]
fn disk_rates_and_swap_fit_summary() {
    crate::i18n::select("zh-CN");
    let mut s = Snapshot::default();
    s.system.data = Some(Arc::new(SystemInfo {
        swap_used: 1024,
        swap_total: 4096,
        ..Default::default()
    }));
    s.disks.data = Some(Arc::new(vec![DiskInfo {
        name: "盘".into(),
        read_bps: Some(2048),
        ..Default::default()
    }]));
    let mut page = PerformancePage::default();
    page.selected = 1;
    let memory = render(&mut page, &s, 100, 24);
    assert!(
        memory
            .lines()
            .nth(3)
            .unwrap()
            .contains("交换区 1.0 KiB / 4.0 KiB"),
        "{memory}"
    );
    page.selected = 2;
    let disk = render(&mut page, &s, 100, 24);
    assert!(
        disk.lines().nth(3).unwrap().contains("读取 2.0 KiB/s"),
        "{disk}"
    );
}

#[test]
fn category_navigation_skips_many_cpu_cores() {
    let mut s = Snapshot::default();
    s.system.data = Some(Arc::new(SystemInfo {
        cores: vec![Some(5.); 256],
        ..Default::default()
    }));
    let mut page = PerformancePage::default();
    render(&mut page, &s, 100, 24);
    assert_eq!(page.rows.len(), 5);
    page.handle(PageAction::Performance(PerformanceAction::Toggle));
    render(&mut page, &s, 100, 24);
    page.handle(PageAction::PageDown);
    assert_eq!(page.selected, 257);
    page.handle(PageAction::PageUp);
    assert_eq!(page.selected, 0);
}

#[test]
fn arrow_navigation_and_child_toggle_keep_other_groups_open() {
    crate::i18n::select("zh-CN");
    use PerformanceAction::*;
    let mut s = Snapshot::default();
    s.system.data = Some(Arc::new(SystemInfo {
        cores: vec![Some(10.); 4],
        ..Default::default()
    }));
    let mut page = PerformancePage::default();
    let press = |page: &mut PerformancePage, key| {
        page.handle(PageAction::Performance(key));
        render(page, &s, 100, 24)
    };
    let initial = render(&mut page, &s, 100, 24);
    assert!(initial.contains("▸ CPU (4)"));
    assert!(!initial.contains("核心 0"));
    assert!(press(&mut page, Right).contains("▾ CPU"));
    assert!(press(&mut page, Right).contains("逻辑核心 0"));
    press(&mut page, Left);
    assert_eq!(page.selected, 0);
    page.handle(PageAction::PageDown);
    press(&mut page, Toggle);
    page.handle(PageAction::Down);
    page.handle(PageAction::Down);
    let swap = metric(&s, &page.rows[page.selected]);
    assert_eq!(swap.series.len(), 1);
    assert_eq!(swap.series[0].name, "交换区");
    let text = press(&mut page, Toggle);
    assert!(text.contains("▸ 内存"));
    assert!(text.contains("▾ CPU"));
    page.handle(PageAction::Home);
    press(&mut page, Left);
    assert_eq!(page.rows.len(), 5);
}

#[test]
fn device_selection_follows_id_and_falls_back_to_group_on_removal() {
    let mut s = Snapshot::default();
    let disk = |id: &str, n| DiskInfo {
        id: id.into(),
        name: "same".into(),
        read_bps: Some(n),
        ..Default::default()
    };
    let disks = Arc::new(vec![disk("a", 11), disk("b", 22)]);
    s.disks.data = Some(disks.clone());
    s.disks.history = vec![(Instant::now(), Arc::new(disks.project(&mut Arc::default())))].into();
    let mut page = PerformancePage::default();
    page.update(&s);
    page.handle(PageAction::PageDown);
    page.handle(PageAction::PageDown);
    assert_eq!(
        metric(&s, &page.rows[page.selected]).series[0].values[0].1,
        22.
    );
    page.handle(PageAction::Performance(PerformanceAction::Toggle));
    page.update(&s);
    page.handle(PageAction::Down);
    let reordered = Arc::new(vec![disk("b", 33), disk("a", 44)]);
    s.disks.history.push_back((
        Instant::now(),
        Arc::new(reordered.project(&mut Arc::default())),
    ));
    s.disks.data = Some(reordered);
    page.update(&s);
    assert_eq!(page.selected, 4);
    assert_eq!(
        metric(&s, &page.rows[page.selected]).series[0]
            .values
            .iter()
            .map(|(_, value)| *value)
            .collect::<Vec<_>>(),
        [44., 11.]
    );
    s.disks.data = Some(Arc::new(vec![disk("b", 22)]));
    page.update(&s);
    assert_eq!(page.selected, 2);
    assert!(page.rows[2].item.is_none());
}

#[test]
fn fixed_window_clips_history_and_draws_vertical_braille_bars() {
    let now = Instant::now();
    let mut s = Snapshot::default();
    let sample = Arc::new(SystemInfo {
        cpu_percent: Some(90.),
        ..Default::default()
    });
    s.system.history = [11, 10, 5]
        .map(|age| {
            (
                now - Duration::from_secs(age),
                Arc::new(sample.project(&mut Arc::default())),
            )
        })
        .into();
    let window = Window {
        origin: now,
        now,
        span: Duration::from_secs(10),
    };
    let mut page = PerformancePage::default();
    page.update(&s);
    let m = super::metric(&s, &page.rows[0], window);
    assert_eq!(m.series[0].values.len(), 2);
    let mut term = Terminal::new(TestBackend::new(90, 22)).unwrap();
    term.draw(|f| {
        draw_metric(f, f.area(), &m, window);
    })
    .unwrap();
    let screen = term.backend().to_string();
    assert!(screen.contains("-10s"));
    assert!(
        screen
            .lines()
            .filter(|line| line.contains(['⡇', '⢸', '⣿']))
            .count()
            > 4,
        "{screen}"
    );
}

#[test]
fn bars_follow_the_smaller_series_at_each_sample() {
    let now = Instant::now();
    let window = Window {
        origin: now,
        now,
        span: Duration::from_secs(3),
    };
    let t = |age| now - Duration::from_secs(age);
    let series = [
        Series {
            name: "读取",
            color: palette().accent,
            values: vec![(t(3), 23.), (t(2), 100.), (t(1), 50.)],
        },
        Series {
            name: "写入",
            color: Color::LightMagenta,
            values: vec![(t(3), 100.), (t(2), 23.), (t(1), 50.), (now, 50.)],
        },
    ];
    let mut terminal = Terminal::new(TestBackend::new(4, 10)).unwrap();
    terminal
        .draw(|frame| {
            draw_bars(frame, frame.area(), &series, window, 100.);
        })
        .unwrap();
    let buf = terminal.backend().buffer();
    for (x, low, high) in [
        (0, palette().accent, Color::LightMagenta),
        (1, Color::LightMagenta, palette().accent),
    ] {
        for y in 0..10 {
            assert_eq!(buf[(x, y)].fg, if y >= 7 { low } else { high });
            assert_eq!(buf[(x, y)].symbol(), "⣿");
        }
    }
    assert_eq!(buf[(2, 9)].fg, palette().accent);
    assert_eq!(buf[(3, 9)].fg, Color::LightMagenta);
    assert_eq!(buf[(3, 4)].symbol(), " ");

    let metric = Metric {
        detail: "磁盘".into(),
        status: None,
        series: series.into(),
        unit: Unit::Rate,
    };
    let mut terminal = Terminal::new(TestBackend::new(40, 15)).unwrap();
    terminal
        .draw(|frame| {
            draw_metric(frame, frame.area(), &metric, window);
        })
        .unwrap();
    let buf = terminal.backend().buffer();
    for (label, color) in [("读", palette().accent), ("写", Color::LightMagenta)] {
        assert_eq!(
            buf.content
                .iter()
                .find(|cell| cell.symbol() == label)
                .unwrap()
                .fg,
            color
        );
    }
}

#[test]
fn mouse_selects_devices_and_toggles_groups_inside_list_only() {
    use crate::ui::{Page, pages::tests::mouse};
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    let mut page = PerformancePage::default();
    let s = Snapshot::default();
    render(&mut page, &s, 100, 14);
    assert!(!page.mouse(mouse(Down(Left), 40, 3)));
    assert!(page.mouse(mouse(Down(Left), 5, 2)));
    render(&mut page, &s, 100, 14);
    assert_eq!(page.rows.len(), 7);
    assert!(page.mouse(mouse(Down(Left), 5, 3)));
    assert!(page.rows[page.selected].item == Some(Item::Ram));
    render(&mut page, &s, 49, 10);
    assert!(page.mouse(mouse(ScrollDown, 4, 2)));
    render(&mut page, &s, 49, 10);
    assert!(page.offset > 0);
    assert!(!page.mouse(mouse(ScrollDown, 4, 5)));
}

#[test]
fn menu_reuses_core_labels_until_structure_or_language_changes() {
    crate::i18n::select("zh-CN");
    let mut s = Snapshot::default();
    let mut page = PerformancePage::default();
    let sample = |cores| {
        Arc::new(SystemInfo {
            cores: vec![Some(1.); cores],
            ..Default::default()
        })
    };
    s.system.data = Some(sample(256));
    page.update(&s);
    page.handle(PageAction::Performance(PerformanceAction::Toggle));
    page.update(&s);
    // A rebuilt row loses the marker even if the allocator reuses its address.
    page.rows[256].label = "cached".into();
    s.system.data = Some(sample(256));
    page.handle(PageAction::Down);
    page.update(&s);
    assert_eq!(page.rows[256].label, "cached");
    let old = page.rows[1].label.clone();
    crate::i18n::select("en-US");
    page.update(&s);
    crate::i18n::select("zh-CN");
    assert_ne!(page.rows[1].label, old);
    page.update(&s);
    assert_eq!(page.rows[1].label, old);
    page.handle(PageAction::Down);
    s.system.data = Some(sample(1));
    page.update(&s);
    assert_eq!(page.selected, 0);
    assert_eq!(page.rows.len(), 6);
}

#[test]
fn chart_clock_preserves_gaps_and_does_not_restart_on_input() {
    let origin = Instant::now();
    let at = |ms| origin + Duration::from_millis(ms);
    let series = [Series {
        name: "CPU",
        color: palette().accent,
        values: vec![(at(2000), 20.), (at(500), 10.), (origin, 100.)],
    }];
    let render_at = |ms, width| {
        let window = Window {
            origin,
            now: at(ms),
            span: Duration::from_secs(4),
        };
        let mut terminal = Terminal::new(TestBackend::new(width, 2)).unwrap();
        let mut next = None;
        terminal
            .draw(|frame| {
                next = draw_bars(frame, frame.area(), &series, window, 100.);
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let heights: Vec<_> = (0..width)
            .map(|x| (0..2).filter(|&y| buf[(x, y)].symbol() != " ").count())
            .collect();
        (heights, next)
    };
    let first = render_at(2000, 5);
    assert_eq!(first, (vec![0, 0, 2, 0, 1], Some(at(3000))));
    assert_eq!(render_at(2999, 5), first);
    assert_eq!(render_at(3000, 5), (vec![0, 2, 0, 1, 0], Some(at(4000))));
    assert_eq!(render_at(3000, 9).1, Some(at(3500)));
    assert_eq!(render_at(4001, 5).0, vec![1, 0, 1, 0, 0]);
    assert_eq!(render_at(6001, 5), (vec![0; 5], None));
}

#[test]
fn chart_ticks_reuse_projection_and_drop_expired_peaks() {
    let mut page = PerformancePage::default();
    let mut s = Snapshot::default();
    let now = Instant::now();
    let sample = SystemInfo {
        cpu_percent: Some(12.),
        ..Default::default()
    };
    s.system
        .history
        .push_back((now, Arc::new(sample.project(&mut Arc::default()))));
    render(&mut page, &s, 100, 24);
    assert!(page.next_column.is_some());
    let values = &mut page.last_metric.as_mut().unwrap().series[0].values;
    values.push((now - Duration::from_secs(61), 99.));
    let ptr = values.as_ptr();
    page.reuse_metric = true;
    render(&mut page, &s, 100, 24);
    let values = &page.last_metric.as_ref().unwrap().series[0].values;
    assert_eq!(values.as_ptr(), ptr);
    assert_eq!(values, &[(now, 12.)]);
    assert!(page.next_column.is_some());
    render(&mut page, &s, 12, 3);
    assert!(page.next_column.is_none());
    render(&mut page, &s, 100, 24);
    assert!(page.next_column.is_some());
    s.system.history.clear();
    render(&mut page, &s, 100, 24);
    assert!(page.next_column.is_none());
}

#[test]
fn dense_column_shows_both_extrema_in_either_sample_order() {
    let now = Instant::now();
    let window = Window {
        origin: now,
        now,
        span: Duration::from_secs(4),
    };
    for (a, b) in [(100., 25.), (25., 100.)] {
        let series = [Series {
            name: "CPU",
            color: palette().accent,
            values: vec![
                (now - Duration::from_millis(100), a),
                (now - Duration::from_millis(300), 50.),
                (now - Duration::from_millis(500), b),
            ],
        }];
        let mut term = Terminal::new(TestBackend::new(5, 4)).unwrap();
        term.draw(|f| {
            draw_bars(f, f.area(), &series, window, 100.);
        })
        .unwrap();
        let buf = term.backend().buffer();
        assert_eq!(buf[(3, 3)].symbol(), "⣿");
        for y in 0..3 {
            assert_eq!(buf[(3, y)].symbol(), "⢸");
        }
    }
}

#[test]
fn disk_tree_separates_device_totals_partitions_and_mounts() {
    crate::i18n::select("zh-CN");
    use crate::core::{DiskKind::*, DiskLayout};
    use crate::ui::{Page, pages::tests::mouse};
    use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
    let row = |id: &str, kind, parent: Option<&str>, read| DiskInfo {
        id: id.into(),
        name: id.into(),
        total: 2048,
        available: 1024,
        read_bps: Some(read),
        layout: DiskLayout {
            kind,
            parent: parent.map(str::to_owned),
            ..Default::default()
        },
        ..Default::default()
    };
    let disks = Arc::new(vec![
        row("sda", Device, None, 10),
        row("sda1", Partition, Some("sda"), 7),
        row("/mnt", Volume, Some("sda1"), 7),
        row("/alias", Volume, Some("sda1"), 7),
        row("sda2", Partition, Some("sda"), 3),
        row("sdb", Device, None, 5),
        row("md0", Virtual, None, 40),
    ]);
    let mut s = Snapshot::default();
    s.disks.data = Some(disks.clone());
    s.disks
        .history
        .push_back((Instant::now(), Arc::new(disks.project(&mut Arc::default()))));
    let mut page = PerformancePage::default();
    page.update(&s);
    let overview = metric(&s, &page.rows[2]);
    assert_eq!(overview.series[0].values[0].1, 15.);
    assert!(overview.series[1].values.is_empty());
    page.selected = 2;
    page.handle(PageAction::Performance(PerformanceAction::Toggle));
    let screen = render(&mut page, &s, 110, 25);
    assert!(screen.contains("▸ sda"));
    assert!(!screen.contains("sda1"));
    assert!(page.mouse(mouse(Down(Left), 5, 4)));
    let screen = render(&mut page, &s, 110, 25);
    assert!(screen.contains("sda2") && screen.contains("/alias"));
    assert_eq!(page.selected, 3);
    assert!(!metric(&s, &page.rows[3]).detail.contains("可用"));
    page.handle(PageAction::Down);
    page.handle(PageAction::Down);
    assert!(
        metric(&s, &page.rows[page.selected])
            .detail
            .contains("可用 1.0 KiB")
    );
    page.handle(PageAction::Performance(PerformanceAction::Left));
    assert_eq!(page.selected, 3);
    page.handle(PageAction::Performance(PerformanceAction::Left));
    page.update(&s);
    assert_eq!(page.rows.len(), 8);
    s.disks.data = Some(Arc::new(vec![row("sdb", Device, None, 8)]));
    page.update(&s);
    assert_eq!(page.selected, 2);
}

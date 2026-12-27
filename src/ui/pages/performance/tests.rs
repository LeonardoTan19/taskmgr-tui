use super::*;
use crate::collect::history::Project;
use crate::core::Domain;
use crate::ui::testing::test_terminal;
use crate::ui::widgets::metric_card::draw_metric;
use crate::{
    collect::Snapshot,
    core::{DiskInfo, SourceError, SystemInfo},
};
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
    let mut terminal = test_terminal(width, height);
    let mut pages = crate::ui::Pages {
        active: Domain::Performance,
        performance: std::mem::take(page),
        ..Default::default()
    };
    pages.show(&mut terminal, &PageCtx::read_only(s));
    *page = pages.performance;
    terminal.backend().to_string()
}
#[test]
fn handles_empty_failed_and_tiny_views() {
    crate::i18n::select("zh-CN");
    let mut s = Snapshot::default();
    let mut page = PerformancePage::default();
    let empty = render(&mut page, &s, 100, 24);
    assert!(
        empty.lines().nth(4).unwrap().contains("CPU · 整机  —"),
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
fn selected_series_uses_real_times_and_preserves_missing_values() {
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
        vec![(now, None), (now - Duration::from_secs(7), Some(20.))]
    );
    assert!(cpu.detail.contains('—'));
    page.handle(PageAction::Performance(PerformanceAction::Toggle));
    page.update(&s);
    assert_eq!(metric(&s, &page.rows[1]).series[0].values.len(), 2);
    s.system.state = SampleState::Failed(SourceError::Io);
    let core = metric(&s, &page.rows[1]);
    assert_eq!(core.series[0].values[0].1, None);
    assert_eq!(core.series[0].values[1], (now, Some(50.)));
    assert_eq!(s.system.history.len(), 2);
}
#[test]
fn memory_swap_and_disk_summary_layout() {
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
                .find(|line| line.contains("●"))
                .is_some_and(|line| line.contains(top)),
            "{screen}"
        );
    }

    {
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
                .nth(6)
                .unwrap()
                .contains("交换区 1.0 KiB / 4.0 KiB"),
            "{memory}"
        );
        page.selected = 2;
        let disk = render(&mut page, &s, 100, 24);
        assert!(
            disk.lines().nth(6).unwrap().contains("读取 2.0 KiB/s"),
            "{disk}"
        );
    }
}
#[test]
fn navigation_skips_many_cores_and_keeps_other_groups_open() {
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
    let core = press(&mut page, Right);
    assert!(core.contains("▎ 核心 0"), "{core}");
    assert!(!core.contains("▎ 核心 1"));
    let mut terminal = test_terminal(100, 24);
    let buf = terminal
        .draw(|f| page.draw(f, &PageCtx::read_only(&s)))
        .unwrap()
        .buffer;
    let cpu = page.cards[0].0;
    let palette = crate::ui::theme::palette();
    for y in [cpu.bottom(), cpu.bottom() + 1] {
        let percent = (cpu.left()..cpu.right())
            .find(|&x| buf[(x, y)].symbol() == "%")
            .unwrap();
        assert_eq!(buf[(percent, y)].fg, crate::ui::theme::TEXT);
    }
    for x in cpu.left()..cpu.right() {
        assert_eq!(buf[(x, cpu.bottom())].bg, palette.selection);
        assert_eq!(buf[(x, cpu.bottom() + 1)].bg, palette.panel);
    }
    assert!(!press(&mut page, Left).contains("▎ 核心 0"));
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

    {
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
}

#[test]
fn disk_selection_tree_and_summary() {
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
        Some(22.)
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
        [Some(44.), Some(11.)]
    );
    s.disks.data = Some(Arc::new(vec![disk("b", 22)]));
    page.update(&s);
    assert_eq!(page.selected, 2);
    assert!(page.rows[2].item.is_none());

    {
        crate::i18n::select("zh-CN");
        use crate::core::{DiskKind::*, DiskLayout};
        use crate::ui::{Page, testing::mouse};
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
            {
                let mut device = row("sda", Device, None, 10);
                device.name = "sda Example Solid State Drive".into();
                device.layout.short_name = Some("sda".into());
                device
            },
            row("sda1", Partition, Some("sda"), 7),
            row("/mnt", Volume, Some("sda1"), 7),
            {
                let mut mount = row("/alias", Volume, Some("sda1"), 7);
                mount.name = "/my data  /dev/sda1".into();
                mount.layout.short_name = Some("/my data".into());
                mount
            },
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
        assert_eq!(overview.series[0].values[0].1, Some(15.));
        assert!(overview.series[1].values.iter().all(|(_, v)| v.is_none()));
        page.selected = 2;
        page.handle(PageAction::Performance(PerformanceAction::Toggle));
        let screen = render(&mut page, &s, 110, 25);
        assert!(screen.contains("▸ sda"));
        assert!(!screen.contains("sda1"));
        assert!(page.mouse(mouse(Down(Left), 25, 13)));
        let screen = render(&mut page, &s, 110, 25);
        assert!(screen.contains("▎ ▾ sda"), "{screen}");
        assert!(screen.contains("sda Example Solid State Drive"));
        assert_eq!(page.rows[3].label, "▾ sda");
        assert_eq!(page.rows[6].label, "│ └─ /my data");
        for (label, reading) in [
            ("▾ sda", "2 KiB"),
            ("├─ sda1", "2 KiB"),
            ("│ ├─ /mnt", "50.0%"),
        ] {
            assert!(
                screen
                    .lines()
                    .any(|line| line.contains(label) && line.contains(reading)),
                "{screen}"
            );
        }
        let wide = render(&mut page, &s, 160, 32);
        assert!(
            wide.lines().any(|line| line.contains("│ └─ /my data")
                && line.contains("━")
                && line.contains("50.0%")),
            "{wide}"
        );
        assert!(screen.contains("└─ sda2"));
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

    let volume = DiskInfo {
        name: "D:\\".into(),
        layout: crate::core::DiskLayout {
            filesystem: "NTFS".into(),
            backing: vec!["PhysicalDrive0".into(), "PhysicalDrive2".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    let text = super::disk::summary(&volume);
    assert!(text.contains("NTFS"));
    assert!(text.contains("PhysicalDrive0, PhysicalDrive2"));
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
    let mut term = test_terminal(90, 22);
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
fn mouse_selects_devices_and_toggles_groups_inside_list_only() {
    use crate::ui::{Page, testing::mouse};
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
    let values = &mut page.metrics.get_mut(&page.selected).unwrap().series[0].values;
    values.push((now - Duration::from_secs(61), Some(99.)));
    let ptr = values.as_ptr();
    page.reuse_metric = true;
    render(&mut page, &s, 100, 24);
    let values = &page.metrics[&page.selected].series[0].values;
    assert_eq!(values.as_ptr(), ptr);
    assert_eq!(values, &[(now, Some(12.))]);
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
fn overview_keeps_real_rates_gaps_and_stale_warnings() {
    use crate::core::{GpuInfo, NetworkInfo};
    let now = Instant::now();
    let mut s = Snapshot::default();
    s.system.state = SampleState::Ready;
    s.system.data = Some(Arc::new(SystemInfo {
        cores: vec![None, Some(f32::NAN), Some(87.5)],
        cpu_percent: Some(0.),
        memory_used: 3072,
        memory_total: 4096,
        ..Default::default()
    }));
    let networks = vec![
        NetworkInfo {
            rx_bps: Some(2048),
            ..Default::default()
        },
        NetworkInfo {
            rx_bps: Some(1024),
            tx_bps: Some(0),
            ..Default::default()
        },
    ];
    s.networks.state = SampleState::Ready;
    s.networks.history.push_back((
        now - Duration::from_secs(15),
        Arc::new(networks.project(&mut Arc::default())),
    ));
    s.networks.data = Some(Arc::new(networks));
    s.gpus.data = Some(Arc::new(vec![
        GpuInfo {
            usage: Some(10.),
            ..Default::default()
        },
        GpuInfo {
            usage: Some(98.),
            ..Default::default()
        },
    ]));
    let mut page = PerformancePage::default();
    for lang in ["zh-CN", "en-US"] {
        crate::i18n::select(lang);
        for (w, h) in [(80, 24), (120, 30), (160, 50)] {
            let text = render(&mut page, &s, w, h);
            for value in [
                "0.0%",
                "75.0%",
                "3.0 KiB",
                "↓ 2.0 KiB/s",
                "↑ 0.0 B/s",
                "98.0%",
                "#2  87.5%",
                "100%",
                "-60s",
            ] {
                assert!(text.contains(value), "{value}: {text}");
            }
            assert_eq!(page.cards.len(), 5);
            assert!(page.next_column.is_some(), "only a mini chart has history");
        }
    }
    let network = page
        .rows
        .iter()
        .position(|r| r.category == Category::Network)
        .unwrap();
    let values = &page.metrics[&network].series[0].values;
    let ptr = values.as_ptr();
    page.reuse_metric = true;
    render(&mut page, &s, 160, 50);
    assert_eq!(page.metrics[&network].series[0].values.as_ptr(), ptr);
    assert_eq!(page.status_age(&s), None);
    s.networks.sampled_instant = Some(now - Duration::from_secs(10));
    s.networks.interval = Duration::from_secs(1);
    assert!(page.status_age(&s).is_some());
    let text = render(&mut page, &s, 80, 24);
    assert!(text.contains('!'));
    s.networks.history.clear();
    s.networks.sampled_instant = Some(Instant::now());
    assert!(!render(&mut page, &s, 80, 24).contains('!'));
    assert_eq!(page.next_column, None);
}

#[test]
fn performance_selection_spans_the_card_and_survives_hover() {
    use crate::ui::{Pages, testing::mouse, theme};
    use crossterm::event::MouseEventKind::Moved;
    use ratatui::style::Modifier;

    let snapshot = Snapshot::default();
    let ctx = PageCtx::test(&snapshot);
    for (width, height, x, y) in [(100, 24, 15, 4), (76, 12, 0, 1)] {
        let mut pages = Pages {
            active: Domain::Performance,
            ..Default::default()
        };
        let mut term = test_terminal(width, height);
        let before = term.draw(|f| pages.draw(f, &ctx)).unwrap().buffer.clone();
        let cell = &before[(x, y)];
        assert_eq!(cell.symbol(), "▎");
        assert_eq!(cell.fg, Category::Cpu.color());
        assert!(pages.mouse(mouse(Moved, x, y)));
        let after = term.draw(|f| pages.draw(f, &ctx)).unwrap().buffer;
        let area = pages.hovered.unwrap();
        for pos in area.positions() {
            assert_eq!(before[pos].bg, theme::palette().selection);
            if pos.x == area.x {
                assert_eq!(before[pos].symbol(), "▎");
            }
            let cell = &after[pos];
            assert!(!cell.modifier.contains(Modifier::UNDERLINED));
            if !cell.modifier.contains(Modifier::REVERSED) {
                assert_eq!(cell, &before[pos]);
            }
        }
    }
}

#[test]
fn overview_maps_whole_cards_and_scroll_track_across_resizes() {
    use crate::ui::{Page, testing::mouse};
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    crate::i18n::select("en-US");
    let mut s = Snapshot::default();
    s.system.state = SampleState::Ready;
    s.system.data = Some(Arc::new(SystemInfo {
        cores: vec![Some(33.); 256],
        ..Default::default()
    }));
    let mut page = PerformancePage::default();
    render(&mut page, &s, 120, 30);
    let (cpu, _) = page.cards[0];
    for y in cpu.y..cpu.bottom() {
        assert_eq!(page.input().body(cpu.x + 1, y), Some(cpu));
    }
    assert!(page.mouse(mouse(ScrollDown, cpu.x, cpu.y)));
    assert_eq!(page.selected, 1);
    assert!(page.mouse(mouse(ScrollUp, cpu.x, cpu.y)));
    assert_eq!(page.selected, 0);
    assert!(page.mouse(mouse(Down(Left), cpu.x + 1, cpu.bottom() - 1)));
    render(&mut page, &s, 120, 30);
    assert!(page.mouse(mouse(Down(Left), cpu.x + 1, cpu.bottom())));
    assert!(page.rows[page.selected].item == Some(Item::Core(0)));
    render(&mut page, &s, 120, 30);
    assert!(!page.mouse(mouse(Down(Left), cpu.right(), cpu.y)));
    assert!(page.mouse(mouse(Drag(Left), cpu.right(), 28)));
    let text = render(&mut page, &s, 120, 30);
    assert!(text.contains("GPU") && page.offset > 240);
    assert!(page.mouse(mouse(Drag(Left), cpu.right(), 16)));
    render(&mut page, &s, 120, 30);
    assert!(page.cards.is_empty());
    assert!(matches!(page.rows[page.selected].item, Some(Item::Core(_))));
    page.handle(PageAction::Home);
    render(&mut page, &s, 80, 24);
    assert!(page.mouse(mouse(ScrollDown, 16, 5)));
    let text = render(&mut page, &s, 80, 24);
    assert!(text.contains("Logical core 0"));
    page.handle(PageAction::Down);
    for (w, h) in [(48, 12), (79, 17), (80, 24), (120, 30)] {
        let text = render(&mut page, &s, w, h);
        assert!(
            text.contains("Logical core 1") && text.contains("33.0%") && text.contains("-60s"),
            "{text}"
        );
        assert_eq!(
            page.card_height,
            match w {
                48 => 1,
                120 => 4,
                _ => 3,
            }
        );
    }
}

#[test]
fn child_readings_fit_beside_three_digit_core_names() {
    crate::i18n::select("zh-CN");
    let mut s = Snapshot::default();
    s.system.data = Some(Arc::new(SystemInfo {
        cores: vec![Some(100.); 101],
        ..Default::default()
    }));
    let mut page = PerformancePage::default();
    page.update(&s);
    page.handle(PageAction::Performance(PerformanceAction::Right));
    page.update(&s);
    page.selected = 101;
    for w in [80, 120, 160] {
        let screen = render(&mut page, &s, w, 24);
        let row = screen
            .lines()
            .find(|line| line.contains("▎ 核心 100"))
            .unwrap();
        if w == 160 {
            assert!(row.contains("核心 100   ━━━━━━━━━━ 100.0%"), "{row}");
        }
    }
}

#[test]
fn compact_headers_keep_readings_and_trends_above_the_main_chart() {
    let mut s = Snapshot::default();
    let sample = SystemInfo {
        cpu_percent: Some(51.4),
        cores: vec![Some(51.4); 12],
        memory_used: 64,
        memory_total: 100,
        ..Default::default()
    };
    s.system.state = SampleState::Ready;
    s.system.history.push_back((
        Instant::now(),
        Arc::new(sample.project(&mut Arc::default())),
    ));
    s.system.data = Some(Arc::new(sample));
    s.networks.state = SampleState::Ready;
    s.networks.data = Some(Arc::new(vec![crate::core::NetworkInfo {
        rx_bps: Some(2048),
        tx_bps: Some(0),
        ..Default::default()
    }]));
    for lang in ["en-US", "zh-CN"] {
        crate::i18n::select(lang);
        let mut page = PerformancePage::default();
        let screen = render(&mut page, &s, 48, 12);
        let cpu = screen.lines().nth(1).unwrap();
        assert!(
            cpu.contains("CPU (12)")
                && cpu.contains("51.4%")
                && cpu.chars().any(|c| ('⠁'..='⣿').contains(&c)),
            "{screen}"
        );
        assert!(screen.contains("-60s"));
        let short = render(&mut page, &s, 80, 18);
        assert!(short.contains("64.0%"), "{short}");
        let mut terminal = test_terminal(80, 16);
        let rendered = terminal
            .draw(|frame| page.draw(frame, &PageCtx::read_only(&s)))
            .unwrap();
        let palette = crate::ui::theme::palette();
        assert_eq!(page.card_height, 1);
        for &(rect, index) in &page.cards {
            let expected = if index == page.selected {
                palette.selection
            } else {
                palette.panel
            };
            for x in rect.left()..rect.right() {
                assert_eq!(rendered.buffer[(x, rect.y)].bg, expected);
            }
        }
        page.handle(PageAction::End);
        let screen = render(&mut page, &s, 48, 12);
        assert!(screen.contains("↓2.0 KiB/s ↑0.0 B/s"), "{screen}");
        page.handle(PageAction::Up);
        let narrow = render(&mut page, &s, 22, 15);
        assert!(
            narrow.contains("↓ 2.0 KiB/s")
                && narrow.contains("↑ 0.0 B/s")
                && narrow.contains("-60s"),
            "{narrow}"
        );
    }
}

#[test]
fn cpu_grid_tracks_selection_resizes_and_core_removal() {
    crate::i18n::select("en-US");
    let mut s = Snapshot::default();
    let mut sample = SystemInfo {
        cores: vec![Some(33.); 256],
        cpu_percent: Some(42.),
        ..Default::default()
    };
    sample.cores[12] = None;
    sample.cores[13] = Some(100.);
    s.system.state = SampleState::Ready;
    s.system.history.push_back((
        Instant::now(),
        Arc::new(sample.project(&mut Arc::default())),
    ));
    s.system.data = Some(Arc::new(sample));
    let mut page = PerformancePage::default();
    let grid = PageAction::Performance(PerformanceAction::Grid);
    let single = render(&mut page, &s, 80, 24);
    assert!(single.contains("CPU · Overall"));
    page.handle(grid);
    let text = render(&mut page, &s, 80, 24);
    assert!(text.contains("#0–11 / 256"), "{text}");
    assert_eq!(page.grid_metrics.len(), 12);
    page.handle(PageAction::Performance(PerformanceAction::Right));
    page.update(&s);
    for _ in 0..12 {
        page.handle(PageAction::Down);
    }
    // The wheel moves the viewport three lines and keeps focus until it scrolls out.
    for _ in 0..5 {
        render(&mut page, &s, 80, 24);
        assert!(page.menu_mouse(crate::ui::testing::mouse(
            crossterm::event::MouseEventKind::ScrollDown,
            16,
            5
        )));
    }
    let text = render(&mut page, &s, 80, 24);
    assert!(
        text.contains("#12–23 / 256") && text.contains("▎#12"),
        "{text}"
    );
    assert!(
        page.grid_metrics[&12].series[0]
            .values
            .iter()
            .all(|(_, v)| v.is_none())
    );
    assert_eq!(page.grid_metrics[&13].readings[0], "100.0%");
    let ptr = page.grid_metrics[&13].series[0].values.as_ptr();
    page.reuse_metric = true;
    render(&mut page, &s, 80, 24);
    assert_eq!(ptr, page.grid_metrics[&13].series[0].values.as_ptr());
    assert!(render(&mut page, &s, 48, 12).contains("Logical core 12"));
    assert!(page.grid_metrics.is_empty());
    let narrow = render(&mut page, &s, 22, 18);
    assert!(
        narrow.contains("▎#12") && narrow.contains("/ 256  60s"),
        "{narrow}"
    );
    assert!(render(&mut page, &s, 160, 50).contains("▎#12"));
    assert_eq!(page.grid_metrics.len(), 56);
    page.handle(grid);
    assert!(render(&mut page, &s, 80, 24).contains("Logical core 12"));
    page.handle(grid);
    Arc::make_mut(s.system.data.as_mut().unwrap())
        .cores
        .truncate(1);
    assert!(render(&mut page, &s, 80, 24).contains("CPU · Overall"));
    assert!(page.grid_metrics.is_empty());
}

#[test]
fn system_link_opens_the_parent_device_of_a_nested_volume() {
    let mut s = Snapshot::default();
    let disk = |id: &str, parent: Option<&str>| DiskInfo {
        id: id.into(),
        name: id.into(),
        layout: crate::core::DiskLayout {
            parent: parent.map(str::to_owned),
            ..Default::default()
        },
        ..Default::default()
    };
    s.disks.data = Some(
        vec![
            disk("volume", Some("part")),
            disk("drive", None),
            disk("part", Some("drive")),
        ]
        .into(),
    );
    let mut page = PerformancePage::default();
    page.show_chart(&s, Category::Disk, Some("volume"));
    assert_eq!(
        page.rows[page.selected]
            .item
            .as_ref()
            .and_then(Item::device_id),
        Some("volume")
    );
    s.disks.data = Some(vec![disk("drive", None)].into());
    page.update(&s);
    assert_eq!(page.rows[page.selected].category, Category::Disk);
    assert!(page.rows[page.selected].item.is_none());
}

#[test]
fn auxiliary_group_opens_from_system_link_and_reselects_the_mount() {
    let mut s = Snapshot::default();
    s.disks.data = Some(
        vec![DiskInfo {
            id: "alias".into(),
            name: "/alias".into(),
            layout: crate::core::DiskLayout {
                filesystem: "overlay".into(),
                ..Default::default()
            },
            ..Default::default()
        }]
        .into(),
    );
    let mut page = PerformancePage::default();
    page.show_chart(&s, Category::Disk, Some("alias"));
    assert_eq!(
        page.rows[page.selected]
            .item
            .as_ref()
            .and_then(Item::device_id),
        Some("alias")
    );
    page.handle(PageAction::Performance(PerformanceAction::Left));
    assert!(matches!(
        page.rows[page.selected].item,
        Some(Item::Auxiliary)
    ));
    assert!(metric(&s, &page.rows[page.selected]).series.is_empty());
    page.handle(PageAction::Performance(PerformanceAction::Toggle));
    page.update(&s);
    assert_eq!(page.rows.len(), 6);
    page.handle(PageAction::Performance(PerformanceAction::Right));
    page.update(&s);
    assert_eq!(page.rows.len(), 7);
}

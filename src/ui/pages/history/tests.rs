use crate::{
    collect::Snapshot,
    config::keys::Binding,
    core::Domain,
    history::{
        DetailScope, Granularity, HistoryStatus, InstantSnapshot, IntervalStats, MetricKind,
        ProcessSnapshotRow, QueryResponse, WriterMode, query::ChartBucket,
    },
    ui::{Page, PageAction, PageCtx, Pages, testing::test_terminal},
};

use super::{HistoryAction, view::fmt_duration_ms};

fn sample_response(base: i64, scope: DetailScope, covered_ms: u64) -> QueryResponse {
    let proc_row = ProcessSnapshotRow {
        instance_key: "inst:burst".into(),
        pid: 4242,
        start_time: 100,
        name: "burst-worker".into(),
        identity_verified: true,
        cpu_avg: Some(82.5),
        cpu_peak: Some(96.0),
        memory_peak: Some(256.0 * 1024.0 * 1024.0),
        disk_bps: Some(12_000_000.0),
        disk_bytes_est: 24_000_000,
        network_bps: Some(4_000_000.0),
        network_bytes_est: 8_000_000,
        network_partial: false,
        gpu_avg: None,
        recorded_ms: covered_ms,
        partial: true,
        exited: true,
    };
    let bg_row = ProcessSnapshotRow {
        instance_key: "inst:bg".into(),
        pid: 1001,
        start_time: 50,
        name: "bg-daemon".into(),
        identity_verified: true,
        cpu_avg: Some(12.0),
        cpu_peak: Some(15.0),
        memory_peak: Some(64.0 * 1024.0 * 1024.0),
        disk_bps: Some(0.0),
        disk_bytes_est: 0,
        network_bps: Some(0.0),
        network_bytes_est: 0,
        network_partial: false,
        gpu_avg: None,
        recorded_ms: covered_ms,
        partial: false,
        exited: false,
    };
    let chart = vec![
        ChartBucket {
            start_ms: base,
            end_ms: base + 5_000,
            avg: Some(0.0),
            max: Some(0.0),
            max_at_ms: Some(base + 1_000),
            count: 5,
            partial: false,
            granularity: Some(Granularity::Short),
        },
        ChartBucket {
            start_ms: base + 5_000,
            end_ms: base + 10_000,
            avg: None,
            max: None,
            max_at_ms: None,
            count: 0,
            partial: false,
            granularity: None,
        },
        ChartBucket {
            start_ms: base + 10_000,
            end_ms: base + 15_000,
            avg: Some(50.0),
            max: Some(96.0),
            max_at_ms: Some(base + 12_000),
            count: 5,
            partial: false,
            granularity: Some(Granularity::Short),
        },
    ];
    QueryResponse {
        seq: 1,
        metric: MetricKind::Cpu,
        start_ms: base,
        end_ms: base + 15_000,
        max_scale: Some(100.0),
        chart,
        detail_scope: scope,
        snapshot: Some(InstantSnapshot {
            time_ms: base + 10_000,
            end_ms: base + 15_000,
            granularity: Granularity::Short,
            partial: false,
            dropped: 0,
            cpu_avg: Some(50.0),
            memory_used: Some(4.0 * 1024.0 * 1024.0 * 1024.0),
            memory_total: 16 * 1024 * 1024 * 1024,
            disk_read_bps: Some(12_000_000.0),
            disk_write_bps: Some(0.0),
            network_rx_bps: Some(4_000_000.0),
            network_tx_bps: Some(0.0),
            gpu_avg: None,
            processes: vec![proc_row.clone(), bg_row.clone()],
        }),
        interval: Some(IntervalStats {
            start_ms: base,
            end_ms: base + 15_000,
            actual_start_ms: Some(base),
            actual_end_ms: Some(base + 15_000),
            covered_ms,
            partial: true,
            dropped: 0,
            cpu_avg: Some(25.0),
            cpu_peak: Some(96.0),
            cpu_peak_at_ms: Some(base + 12_000),
            memory_peak: Some(4.0 * 1024.0 * 1024.0 * 1024.0),
            memory_total: 16 * 1024 * 1024 * 1024,
            disk_read_avg: Some(6_000_000.0),
            disk_write_avg: Some(0.0),
            disk_peak: Some(12_000_000.0),
            network_rx_avg: Some(2_000_000.0),
            network_tx_avg: Some(0.0),
            network_peak: Some(4_000_000.0),
            gpu_avg: None,
            gpu_peak: None,
            processes: vec![proc_row, bg_row],
        }),
        db_range: Some((base, base + 15_000)),
        latest_ms: Some(base + 15_000),
        tier_label: Some(Granularity::Short),
    }
}

#[test]
fn history_page_keybindings_do_not_trap_tab_and_table_nav_always_works() {
    let base = 1_700_000_000_000i64;
    let empty = Snapshot::default();
    let ctx = PageCtx::read_only(&empty);
    let mut pages = Pages::default();
    pages.switch_to(Domain::History);
    pages.history.set_status(HistoryStatus {
        enabled: true,
        mode: WriterMode::Writing,
        range_start_ms: Some(base),
        range_end_ms: Some(base + 15_000),
        ..HistoryStatus::default()
    });
    pages.history.window_end_ms = base + 15_000;
    pages.history.mark_query_sent(1);
    assert!(
        pages
            .history
            .apply_response(sample_response(base, DetailScope::Window, 10_000))
    );

    let mut term = test_terminal(100, 24);
    pages.show(&mut term, &ctx);

    // Help menu includes global NextTab/PrevTab AND History bindings.
    let menu = &pages.history.input().shortcuts.menu;
    assert!(menu.iter().any(|(b, _)| *b == Binding::HistoryLeft));
    assert!(menu.iter().any(|(b, _)| *b == Binding::HistoryPageLeft));
    assert!(menu.iter().any(|(b, _)| *b == Binding::HistoryZoomIn));
    assert!(menu.iter().any(|(b, _)| *b == Binding::HistoryRangeStart));
    assert!(menu.iter().any(|(b, _)| *b == Binding::HistoryMetric));
    assert!(menu.iter().any(|(b, _)| *b == Binding::HistoryLatest));
    assert!(menu.iter().any(|(b, _)| *b == Binding::NextTab));

    // Up/Down/Home/End ALWAYS scroll the process list without any focus switch.
    pages.handle(PageAction::Down, &ctx);
    assert_eq!(pages.history.table_state.selected(), Some(1));
    pages.handle(PageAction::Home, &ctx);
    assert_eq!(pages.history.table_state.selected(), Some(0));
    pages.handle(PageAction::End, &ctx);
    assert_eq!(pages.history.table_state.selected(), Some(1));

    // m / M cycle metrics directly.
    assert_eq!(pages.history.metric, MetricKind::Cpu);
    pages.history.handle_history(HistoryAction::NextMetric);
    assert_eq!(pages.history.metric, MetricKind::Memory);
    pages.history.handle_history(HistoryAction::PrevMetric);
    assert_eq!(pages.history.metric, MetricKind::Cpu);

    // Left enters paused cursor mode; ClearRange clears range; FollowLatest returns to window overview.
    pages.history.handle_history(HistoryAction::CursorLeft);
    assert!(!pages.history.follow);
    assert!(pages.history.cursor_ms.is_some());
    pages.history.handle_history(HistoryAction::RangeStart);
    assert!(pages.history.has_range());
    pages.history.handle_history(HistoryAction::ClearRange);
    assert!(!pages.history.has_range());
    assert!(!pages.history.follow);
    pages.history.handle_history(HistoryAction::FollowLatest);
    assert!(pages.history.follow);
    assert!(pages.history.cursor_ms.is_none());
}

#[test]
fn history_page_renders_summary_zero_vs_gap_dated_axis_and_resize_requery() {
    let base = 1_700_000_000_000i64;
    let empty = Snapshot::default();
    let ctx = PageCtx::read_only(&empty);
    let mut pages = Pages::default();
    pages.switch_to(Domain::History);
    pages.history.set_status(HistoryStatus {
        enabled: true,
        mode: WriterMode::Writing,
        range_start_ms: Some(base),
        range_end_ms: Some(base + 15_000),
        ..HistoryStatus::default()
    });
    pages.history.window_end_ms = base + 15_000;
    pages.history.mark_query_sent(1);
    assert!(
        pages
            .history
            .apply_response(sample_response(base, DetailScope::Window, 10_000))
    );

    let mut term = test_terminal(100, 24);
    pages.show(&mut term, &ctx);

    let screen = term.backend().to_string();
    assert!(screen.contains("burst-worker"), "{screen}");
    assert!(screen.contains("4242*"), "exited marker missing:\n{screen}");
    assert!(screen.contains('·'), "zero marker missing:\n{screen}");
    assert!(
        screen.contains("25.0/96.0%"),
        "window summary missing:\n{screen}"
    );
    assert!(screen.contains("10s"), "window coverage missing:\n{screen}");

    // Single range anchor '[' shows pending start feedback.
    pages.history.handle_history(HistoryAction::CursorLeft);
    pages.history.handle_history(HistoryAction::RangeStart);
    pages.show(&mut term, &ctx);
    let screen = term.backend().to_string();
    assert!(
        screen.contains('['),
        "pending start marker missing:\n{screen}"
    );

    // Multi-day zoom (7d) displays dates on the X-axis (MM-DD HH:MM).
    pages.history.zoom_index = 6; // 7d
    pages.show(&mut term, &ctx);
    let week_screen = term.backend().to_string();
    assert!(
        week_screen.contains('-'),
        "multi-day X-axis must show dates:\n{week_screen}"
    );

    // Resizing changes plot_buckets and marks page dirty so next query uses new column width.
    let _ = pages.history.take_query_request(base + 15_000, true);
    let mut narrow = test_terminal(60, 16);
    pages.show(&mut narrow, &ctx);
    assert!(pages.history.dirty);
    let narrow_screen = narrow.backend().to_string();
    assert!(narrow_screen.contains("burst-worker"), "{narrow_screen}");

    // Duration formatter covers ms, s, m, h, and d accurately.
    assert_eq!(fmt_duration_ms(0), "0s");
    assert_eq!(fmt_duration_ms(450), "450ms");
    assert_eq!(fmt_duration_ms(4_998), "5s");
    assert_eq!(fmt_duration_ms(125_000), "2m05s");
    assert_eq!(fmt_duration_ms(3_660_000), "1h01m");
    assert_eq!(fmt_duration_ms(3 * 86_400_000 + 7_200_000), "3d02h");
}

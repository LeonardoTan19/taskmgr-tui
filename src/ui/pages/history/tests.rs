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
        overlay_chart: None,
        overlay_label: None,
        detail_scope: scope,
        gap_reason: None,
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
    assert!(
        screen.contains("10s"),
        "process duration missing:\n{screen}"
    );
    // Section dividers separate chart and process list cleanly, without noisy coverage text.
    assert!(
        screen.matches("────").count() >= 2,
        "expected section divider rules for chart and process table:\n{screen}"
    );
    let partial_label = crate::i18n::tr("history.partial");
    assert_eq!(
        screen.matches(partial_label).count(),
        1,
        "partial badge must appear only once without duplication:\n{screen}"
    );
    assert!(
        !screen.contains("Covered") && !screen.contains("覆盖 "),
        "redundant coverage text should be omitted:\n{screen}"
    );

    // When interval is not partial, no partial badge is displayed.
    let mut clean = sample_response(base, DetailScope::Window, 10_000);
    clean.interval.as_mut().unwrap().partial = false;
    pages.history.mark_query_sent(2);
    clean.seq = 2;
    assert!(pages.history.apply_response(clean));
    pages.show(&mut term, &ctx);
    let clean_screen = term.backend().to_string();
    assert!(
        !clean_screen.contains(partial_label),
        "non-partial interval must not show partial badge:\n{clean_screen}"
    );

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

#[test]
fn zoom_preserves_anchor_ratio_and_clamps_right_edge_to_latest() {
    let latest = 1_700_000_000_000i64;
    let mut page = super::HistoryPage::default();
    page.set_status(HistoryStatus {
        enabled: true,
        mode: WriterMode::Writing,
        range_start_ms: Some(latest - 24 * 3_600_000),
        range_end_ms: Some(latest),
        ..HistoryStatus::default()
    });

    // Case 1: Selected time near the latest edge (5m window, cursor at -1m => ratio 0.8).
    // Zooming out to 15m and 1h must clamp the right edge to `latest` instead of
    // centering the cursor and creating future blank space.
    page.zoom_index = 0; // 5m
    page.follow = false;
    page.window_end_ms = latest;
    page.cursor_ms = Some(latest - 60_000);
    page.zoom(false); // -> 15m
    assert_eq!(page.window_end_ms, latest);
    assert_eq!(page.window_bounds(), (latest - 900_000, latest));
    page.zoom(false); // -> 1h
    assert_eq!(page.window_end_ms, latest);
    assert_eq!(page.window_bounds(), (latest - 3_600_000, latest));

    // Case 2: Selected time deep in history (away from both edges) preserves its
    // exact relative screen position (ratio = 0.25) when zooming in and out.
    let anchor = latest - 12 * 3_600_000;
    page.zoom_index = 2; // 1h
    page.window_end_ms = anchor + 2_700_000; // [anchor - 15m, anchor + 45m] => ratio 0.25
    page.cursor_ms = Some(anchor);
    page.zoom(true); // -> 15m
    let (s, e) = page.window_bounds();
    let ratio_in = (anchor - s) as f64 / (e - s) as f64;
    assert!((ratio_in - 0.25).abs() < 1e-4, "ratio_in={ratio_in}");

    page.zoom(false); // -> 1h
    let (s2, e2) = page.window_bounds();
    let ratio_out = (anchor - s2) as f64 / (e2 - s2) as f64;
    assert!((ratio_out - 0.25).abs() < 1e-4, "ratio_out={ratio_out}");
    assert!(e2 <= latest);

    // Case 3: Short recording (only 20m recorded), zooming out to 1d stays pinned
    // at `latest` rather than pushing recorded data into the future.
    page.set_status(HistoryStatus {
        enabled: true,
        mode: WriterMode::Writing,
        range_start_ms: Some(latest - 1_200_000),
        range_end_ms: Some(latest),
        ..HistoryStatus::default()
    });
    page.zoom_index = 0; // 5m
    page.window_end_ms = latest;
    page.cursor_ms = Some(latest - 30_000);
    page.range_start_ms = Some(latest - 60_000);
    page.range_end_ms = Some(latest - 10_000);
    for _ in 0..4 {
        page.zoom(false); // 15m -> 1h -> 6h -> 1d
        assert_eq!(page.window_end_ms, latest);
    }
}

#[test]
fn zoom_selection_fits_active_range_and_resumes_presets_cleanly() {
    let latest = 1_700_000_000_000i64;
    let mut page = super::HistoryPage::default();
    page.set_status(HistoryStatus {
        enabled: true,
        mode: WriterMode::Writing,
        range_start_ms: Some(latest - 3_600_000),
        range_end_ms: Some(latest),
        ..HistoryStatus::default()
    });
    page.zoom_index = 2; // 1h
    page.follow = false;
    page.window_end_ms = latest;
    // No active range => no-op.
    assert!(!page.handle_history(HistoryAction::ZoomSelection));

    // Select a 90s range and zoom to it.
    let rs = latest - 600_000;
    let re = latest - 510_000;
    page.range_start_ms = Some(rs);
    page.range_end_ms = Some(re);
    assert!(page.handle_history(HistoryAction::ZoomSelection));
    assert_eq!(page.custom_span_ms, Some(90_000));
    assert_eq!(page.window_bounds(), (rs, re));
    assert!(!page.has_range());
    assert!(!page.follow);

    // Zooming out from custom 90s steps cleanly to the next preset above 90s (5m = 300s).
    page.zoom(false);
    assert!(page.custom_span_ms.is_none());
    assert_eq!(page.zoom_ms(), 300_000);
}

#[test]
fn history_filter_and_verified_jump_to_live_process_round_trip() {
    use crate::core::{ProcessKey, ProcessRow};
    let base = 1_700_000_000_000i64;
    let mut snapshot = Snapshot::default();
    snapshot.processes.data = Some(
        vec![ProcessRow {
            key: ProcessKey {
                pid: 1001,
                start_time: 50,
            },
            instance: None,
            parent: None,
            exited: false,
            can_terminate: true,
            metrics: None,
            user: None,
            name: "bg-daemon".into(),
            memory_bytes: 64 * 1024 * 1024,
            cpu_percent: Some(12.0),
        }]
        .into(),
    );
    let ctx = PageCtx::read_only(&snapshot);

    let mut pages = Pages::default();
    pages.switch_to(Domain::History);
    pages.history.mark_query_sent(1);
    assert!(
        pages
            .history
            .apply_response(sample_response(base, DetailScope::Window, 10_000))
    );

    // Filter narrows rows cleanly and updates selection.
    pages.history.filter.set("bg-daemon".into());
    assert_eq!(pages.history.sorted_processes().len(), 1);
    assert_eq!(pages.history.sorted_processes()[0].pid, 1001);

    // Verified live process (matching PID + start_time) jumps to Processes tab and returns on Back.
    assert!(pages.handle(PageAction::Related, &ctx).is_none());
    assert_eq!(pages.active, Domain::Processes);
    pages.route(crate::ui::pages::Route::Back);
    assert_eq!(pages.active, Domain::History);

    // Exited process (burst-worker pid 4242) must NOT jump and emits a notice.
    pages.history.filter.set("burst".into());
    assert_eq!(pages.history.sorted_processes().len(), 1);
    let intent = pages.handle(PageAction::Related, &ctx);
    assert!(matches!(intent, Some(crate::ui::PageIntent::Notice(_))));
    assert_eq!(pages.active, Domain::History);
}

#[test]
fn history_group_by_name_merges_instances_and_toggles_expansion() {
    let base = 1_700_000_000_000i64;
    let mut resp = sample_response(base, DetailScope::Window, 10_000);
    // Add a second instance with the same program name as burst-worker.
    let mut second = resp.interval.as_ref().unwrap().processes[0].clone();
    second.instance_key = "inst:burst-2".into();
    second.pid = 4243;
    second.cpu_avg = Some(10.0);
    second.cpu_peak = Some(20.0);
    second.memory_peak = Some(128.0 * 1024.0 * 1024.0);
    second.exited = false;
    resp.interval.as_mut().unwrap().processes.push(second);

    let mut page = super::HistoryPage::default();
    page.mark_query_sent(1);
    assert!(page.apply_response(resp));
    assert_eq!(page.display_rows().len(), 3);

    // Toggle grouping: 2 burst-worker instances merge into 1 group row + 1 bg-daemon = 2 rows.
    page.handle_history(HistoryAction::ToggleGroup);
    assert!(page.group_by_name);
    let grouped = page.display_rows();
    assert_eq!(grouped.len(), 2);
    assert!(page.selected_is_group());

    // Enter (toggle_selected_group) expands the group to reveal its 2 instances => 4 rows total.
    assert!(page.toggle_selected_group());
    assert_eq!(page.display_rows().len(), 4);

    // Pressing Enter again collapses it back to 2 rows.
    assert!(page.toggle_selected_group());
    assert_eq!(page.display_rows().len(), 2);

    // Pressing 'o' toggles process/program overlay target and marks query dirty.
    page.dirty = false;
    page.handle_history(HistoryAction::ToggleOverlay);
    assert_eq!(
        page.overlay,
        Some(crate::history::OverlayTarget::Program {
            name: "burst-worker".into()
        })
    );
    assert!(page.dirty);
    // Pressing 'o' on the same row clears the overlay.
    page.handle_history(HistoryAction::ToggleOverlay);
    assert!(page.overlay.is_none());

    // Releasing cached response frees response memory while preserving user view state.
    page.follow = false;
    page.cursor_ms = Some(base + 5_000);
    page.dirty = false;
    page.release_cached_response();
    assert!(page.response.is_none());
    assert!(page.dirty);
    assert!(!page.follow);
    assert_eq!(page.cursor_ms, Some(base + 5_000));
    assert!(page.group_by_name);
}

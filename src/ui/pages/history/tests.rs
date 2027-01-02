use crate::{
    collect::Snapshot,
    config::keys::Binding,
    core::Domain,
    history::{
        DetailScope, Granularity, HistoryStatus, InstantSnapshot, IntervalStats, MetricKind,
        ProcessGroupStats, ProcessSnapshotRow, QueryResponse, WriterMode, query::ChartBucket,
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
            process_groups: Vec::new(),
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
    // Add a second sequential (non-concurrent) instance with the same program name as burst-worker.
    let mut second = resp.interval.as_ref().unwrap().processes[0].clone();
    second.instance_key = "inst:burst-2".into();
    second.pid = 4243;
    second.cpu_avg = Some(10.0);
    second.cpu_peak = Some(20.0);
    second.memory_peak = Some(128.0 * 1024.0 * 1024.0);
    second.exited = false;
    resp.interval.as_mut().unwrap().processes.push(second);
    resp.interval.as_mut().unwrap().process_groups = vec![
        ProcessGroupStats {
            name: "burst-worker".into(),
            max_concurrent: 1,
            total_instances: 2,
            cpu_avg: Some(46.25),
            cpu_peak: Some(96.0),
            memory_peak: Some(256.0 * 1024.0 * 1024.0),
            disk_bps: Some(12_000_000.0),
            disk_bytes_est: 48_000_000,
            network_bps: Some(4_000_000.0),
            network_bytes_est: 16_000_000,
            network_partial: false,
            gpu_avg: None,
            recorded_ms: 10_000,
            partial: true,
            all_exited: false,
        },
        ProcessGroupStats {
            name: "bg-daemon".into(),
            max_concurrent: 1,
            total_instances: 1,
            cpu_avg: Some(12.0),
            cpu_peak: Some(15.0),
            memory_peak: Some(64.0 * 1024.0 * 1024.0),
            disk_bps: Some(0.0),
            disk_bytes_est: 0,
            network_bps: Some(0.0),
            network_bytes_est: 0,
            network_partial: false,
            gpu_avg: None,
            recorded_ms: 10_000,
            partial: false,
            all_exited: false,
        },
    ];

    let mut page = super::HistoryPage::default();
    page.mark_query_sent(1);
    assert!(page.apply_response(resp));
    assert_eq!(page.display_rows().len(), 3);

    // Toggle grouping: 2 sequential burst-worker instances merge into 1 group row + 1 bg-daemon = 2 rows,
    // preserving true concurrent count (1, not 2) and peak CPU (96%, not 116%).
    page.handle_history(HistoryAction::ToggleGroup);
    assert!(page.group_by_name);
    assert_eq!(page.total_group_count(), 2);
    let grouped = page.display_rows();
    assert_eq!(grouped.len(), 2);
    assert!(page.selected_is_group());
    match &grouped[0] {
        super::state::DisplayProcessRow::Group {
            name,
            count,
            cpu_peak,
            memory_peak,
            ..
        } => {
            assert_eq!(name, "burst-worker");
            assert_eq!(*count, 1);
            assert_eq!(*cpu_peak, Some(96.0));
            assert_eq!(*memory_peak, Some(256.0 * 1024.0 * 1024.0));
        }
        other => panic!("expected Group row, got {other:?}"),
    }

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

#[test]
fn history_footer_hides_storage_and_other_writer_hints_and_snaps_to_latest_data() {
    let base = 1_700_000_000_000i64;
    let empty = Snapshot::default();
    let ctx = PageCtx::read_only(&empty);
    let mut pages = Pages::default();
    pages.switch_to(Domain::History);
    pages.history.set_status(HistoryStatus {
        enabled: true,
        mode: WriterMode::ReadOnlyOtherWriter,
        owner_pid: Some(9876),
        storage_bytes: 1_258_291,
        range_start_ms: Some(base - 3_600_000),
        range_end_ms: Some(base),
        ..HistoryStatus::default()
    });
    pages.history.mark_query_sent(1);
    assert!(pages.history.apply_response(sample_response(
        base - 15_000,
        DetailScope::Window,
        10_000
    )));

    let mut term = test_terminal(100, 24);
    pages.show(&mut term, &ctx);
    let screen = term.backend().to_string();
    assert!(
        !screen.contains("9876") && !screen.contains("1.2 MiB"),
        "other-writer warning and storage size hint should be omitted:\n{screen}"
    );

    // Periodic refresh must NOT fire while a query is already in flight.
    let mut p = super::HistoryPage::default();
    p.set_status(HistoryStatus {
        enabled: true,
        mode: WriterMode::ReadOnlyOtherWriter,
        range_start_ms: Some(base - 3_600_000),
        range_end_ms: Some(base),
        ..HistoryStatus::default()
    });
    // Even if wall clock is 30 minutes later, Follow mode anchors to known_latest_ms (`base`).
    let req1 = p
        .take_query_request(base + 1_800_000, false)
        .expect("initial query");
    assert_eq!(req1.end_ms, base);
    p.mark_query_sent(1);
    // 2 seconds later while seq 1 is still in flight => must NOT supersede seq 1.
    assert!(p.take_query_request(base + 1_802_000, false).is_none());

    // If an initial query returned an empty future window before DB range was known,
    // apply_response snaps window_end_ms to resp.latest_ms and marks dirty for re-query.
    let mut p2 = super::HistoryPage::default();
    p2.mark_query_sent(1);
    let mut empty_future = sample_response(base + 1_800_000, DetailScope::Window, 0);
    empty_future.chart.iter_mut().for_each(|b| {
        b.count = 0;
        b.avg = None;
        b.max = None;
    });
    empty_future.latest_ms = Some(base);
    empty_future.interval = None;
    empty_future.snapshot = None;
    p2.dirty = false;
    assert!(p2.apply_response(empty_future));
    assert_eq!(p2.window_end_ms, base);
    assert!(p2.dirty);
}

#[test]
fn history_mouse_supports_hover_metrics_headers_chart_drag_wheel_groups_and_scrollbar() {
    use crate::ui::testing::mouse;
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};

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

    // Build a response with enough rows to overflow the process table scrollbar
    // and two instances of the same program name for group marker testing.
    let mut resp = sample_response(base, DetailScope::Window, 10_000);
    let template = resp.interval.as_ref().unwrap().processes[0].clone();
    for i in 0..16u32 {
        let mut row = template.clone();
        row.instance_key = format!("inst:extra-{i}");
        row.pid = 5000 + i;
        row.name = if i == 0 {
            template.name.clone()
        } else {
            format!("worker-{i:02}")
        };
        row.cpu_avg = Some(10.0 - i as f64 * 0.2);
        row.cpu_peak = Some(12.0 - i as f64 * 0.2);
        row.exited = false;
        resp.interval.as_mut().unwrap().processes.push(row);
    }
    pages.history.mark_query_sent(1);
    assert!(pages.history.apply_response(resp));

    let mut term = test_terminal(100, 24);
    pages.show(&mut term, &ctx);

    // 1. Metric tabs: hover highlights, click switches, wheel cycles.
    let (_, mem_rect) = pages.history.metric_areas[1];
    assert!(pages.mouse(mouse(Moved, mem_rect.x + 1, mem_rect.y)));
    pages.show(&mut term, &ctx);
    assert_eq!(pages.history.metric, MetricKind::Cpu);
    assert!(pages.mouse(mouse(Down(Left), mem_rect.x + 1, mem_rect.y)));
    assert_eq!(pages.history.metric, MetricKind::Memory);
    assert!(pages.mouse(mouse(ScrollDown, mem_rect.x + 1, mem_rect.y)));
    assert_eq!(pages.history.metric, MetricKind::Disk);
    assert!(pages.mouse(mouse(ScrollUp, mem_rect.x + 1, mem_rect.y)));
    assert_eq!(pages.history.metric, MetricKind::Memory);
    pages.show(&mut term, &ctx);

    // 2. Table metric column headers: hover highlights, click switches metric/sort.
    let (net_hdr, net_metric) = *pages
        .history
        .header_metric_areas
        .iter()
        .find(|(_, m)| *m == MetricKind::Network)
        .expect("network column header rect");
    assert!(pages.mouse(mouse(Moved, net_hdr.x + 1, net_hdr.y)));
    assert!(pages.mouse(mouse(Down(Left), net_hdr.x + 1, net_hdr.y)));
    assert_eq!(pages.history.metric, net_metric);
    let (cpu_hdr, _) = *pages
        .history
        .header_metric_areas
        .iter()
        .find(|(_, m)| *m == MetricKind::Cpu)
        .expect("cpu column header rect");
    assert!(pages.mouse(mouse(Down(Left), cpu_hdr.x + 1, cpu_hdr.y)));
    assert_eq!(pages.history.metric, MetricKind::Cpu);
    pages.show(&mut term, &ctx);

    // 3. Hover outside the loaded buckets stays local to the pointed column.
    let chart = pages.history.chart_area;
    let cx = chart.x + chart.width / 3;
    let cy = chart.y + chart.height / 2;
    let before_same_col = term.backend().buffer()[(cx, cy)].style();
    let before_other_col = term.backend().buffer()[(cx + 2, cy)].style();
    assert!(pages.mouse(mouse(Moved, cx, cy)));
    pages.show(&mut term, &ctx);
    assert_ne!(term.backend().buffer()[(cx, cy)].style(), before_same_col);
    assert_eq!(
        term.backend().buffer()[(cx + 2, cy)].style(),
        before_other_col
    );

    // 4. Plain click on chart pauses follow and sets cursor WITHOUT creating a range.
    assert!(pages.history.follow);
    assert!(pages.mouse(mouse(Down(Left), cx, cy)));
    assert!(!pages.history.follow);
    assert!(pages.history.cursor_ms.is_some());
    assert!(!pages.history.has_range());
    assert!(!pages.mouse(mouse(Up(Left), cx, cy)));

    // 5. Dragging left-to-right and right-to-left selects a bucket-snapped range.
    let c_left = chart.x + 5;
    let c_right = chart.x + chart.width - 5;
    assert!(pages.mouse(mouse(Down(Left), c_left, cy)));
    assert!(pages.mouse(mouse(Drag(Left), c_right, cy)));
    let (rs1, re1) = pages.history.active_range().expect("drag range");
    assert!(re1 > rs1);
    // Repeated drag in the same column is a no-op (avoids redundant queries).
    assert!(!pages.mouse(mouse(Drag(Left), c_right, cy)));
    assert!(!pages.mouse(mouse(Up(Left), c_right, cy)));

    assert!(pages.mouse(mouse(Down(Left), c_right, cy)));
    assert!(pages.mouse(mouse(Drag(Left), c_left, cy)));
    let (rs2, re2) = pages.history.active_range().expect("reverse drag range");
    assert_eq!((rs1, re1), (rs2, re2));
    assert!(!pages.mouse(mouse(Up(Left), c_left, cy)));

    // 6. Scroll wheel on chart zooms in and out.
    let zoom_before = pages.history.zoom_ms();
    assert!(pages.mouse(mouse(ScrollUp, cx, cy)));
    assert!(pages.history.zoom_ms() < zoom_before);
    assert!(pages.mouse(mouse(ScrollDown, cx, cy)));
    assert_eq!(pages.history.zoom_ms(), zoom_before);

    // 7. Table row hover + click + scrollbar wheel/click/drag.
    let table = pages.history.table_area;
    let row2_y = table.y + 2;
    let row2_before = term.backend().buffer()[(table.x + 1, row2_y)].style();
    assert!(pages.mouse(mouse(Moved, table.x + 4, row2_y)));
    pages.show(&mut term, &ctx);
    assert_ne!(
        term.backend().buffer()[(table.x + 1, row2_y)].style(),
        row2_before
    );
    assert!(pages.mouse(mouse(Down(Left), table.x + 4, row2_y)));
    assert_eq!(pages.history.table_state.selected(), Some(1));

    let scrollbar_x = table.right() - 1;
    assert_eq!(
        term.backend().buffer()[(scrollbar_x, table.y + 1)].symbol(),
        "█"
    );
    assert!(pages.mouse(mouse(ScrollDown, table.x + 4, row2_y)));
    assert!(pages.history.table_state.offset() > 0);
    pages.show(&mut term, &ctx);
    // Click near the bottom of the scrollbar track to jump to the end.
    assert!(pages.mouse(mouse(Down(Left), scrollbar_x, table.bottom() - 1)));
    let offset_after_bar = pages.history.table_state.offset();
    assert!(offset_after_bar > 0);
    pages.show(&mut term, &ctx);
    assert!(pages.mouse(mouse(ScrollUp, table.x + 4, row2_y)));
    assert!(pages.history.table_state.offset() < offset_after_bar);
    pages.show(&mut term, &ctx);
    // Drag scrollbar thumb back toward the top.
    let thumb_y = ((table.y + 1)..table.bottom())
        .find(|&y| term.backend().buffer()[(scrollbar_x, y)].symbol() == "█")
        .expect("scrollbar thumb");
    assert!(!pages.mouse(mouse(Down(Left), scrollbar_x, thumb_y)));
    assert!(pages.mouse(mouse(Drag(Left), scrollbar_x, table.y + 1)));
    assert_eq!(pages.history.table_state.offset(), 0);
    assert!(!pages.mouse(mouse(Up(Left), scrollbar_x, table.y + 1)));
    pages.show(&mut term, &ctx);

    // 8. Group mode: clicking the `▸ ` marker toggles expand/collapse; clicking name only selects.
    pages.history.handle_history(HistoryAction::ToggleGroup);
    pages.show(&mut term, &ctx);
    assert!(pages.history.group_by_name);
    let grouped_len = pages.history.display_rows().len();
    let name_x = pages.history.name_col_x.expect("name column x");
    let first_row_y = table.y + 1;
    // Clicking the name text (past the marker) selects without expanding.
    assert!(pages.mouse(mouse(Down(Left), name_x + 4, first_row_y)));
    assert_eq!(pages.history.display_rows().len(), grouped_len);
    // Clicking the `▸` marker expands the group.
    assert!(pages.mouse(mouse(Down(Left), name_x, first_row_y)));
    assert_eq!(pages.history.display_rows().len(), grouped_len + 2);
    // Clicking `▾` collapses it back.
    assert!(pages.mouse(mouse(Down(Left), name_x, first_row_y)));
    assert_eq!(pages.history.display_rows().len(), grouped_len);

    // 9. Narrow terminal (50x16): metric tabs and footer shortcuts remain clickable.
    let mut narrow = test_terminal(50, 16);
    pages.show(&mut narrow, &ctx);
    let (_, disk_rect) = pages.history.metric_areas[2];
    assert!(pages.mouse(mouse(Down(Left), disk_rect.x + 1, disk_rect.y)));
    assert_eq!(pages.history.metric, MetricKind::Disk);
    pages.show(&mut narrow, &ctx);
    // In narrow mode, single metric header is not advertised as a separate switch target.
    assert!(pages.history.header_metric_areas.is_empty());
    assert_eq!(
        pages.shortcut(mouse(Down(Left), 1, narrow.size().unwrap().height - 1)),
        Some(crate::ui::Control::Key(Binding::Filter))
    );
}

#[test]
fn history_range_highlights_only_columns_rendering_the_selected_bucket() {
    let base = 1_700_000_000_000;
    let empty = Snapshot::default();
    let ctx = PageCtx::read_only(&empty);
    let mut pages = Pages::default();
    pages.switch_to(Domain::History);
    let mut term = test_terminal(100, 24);
    pages.show(&mut term, &ctx);
    let plot = pages.history.chart_area;
    let page = &mut pages.history;
    page.response = Some(sample_response(base, DetailScope::Window, 10_000));
    page.follow = false;
    page.custom_span_ms = Some(i64::from(plot.width) * 5_000);
    page.cursor_ms = Some(base + 2_500);
    page.handle_history(HistoryAction::RangeStart);
    page.handle_history(HistoryAction::RangeEnd);
    assert_eq!(page.active_range(), Some((base, base + 5_000)));

    // Move the cursor away so its background cannot mask the selection.
    page.cursor_ms = Some(base + 22_500);
    // The first bucket is a measured zero, followed by a gap.
    for offset in [0, 1_000] {
        pages.history.window_end_ms = base - offset + pages.history.zoom_ms();
        pages.show(&mut term, &ctx);
        let buf = term.backend().buffer();
        let y = plot.bottom() - 1;
        assert_eq!(buf[(plot.x, y)].symbol(), "·");
        assert_eq!(buf[(plot.x, y)].bg, crate::ui::theme::ROW_HIGHLIGHT);
        assert_eq!(buf[(plot.x + 1, y)].bg, buf[(plot.x + 2, y)].bg);
    }
}

#[test]
fn history_cursor_highlights_all_three_columns_of_a_five_second_bucket() {
    let base = 1_700_000_000_000;
    let empty = Snapshot::default();
    let ctx = PageCtx::read_only(&empty);
    let mut pages = Pages::default();
    pages.switch_to(Domain::History);
    let mut term = test_terminal(100, 24);
    pages.show(&mut term, &ctx);
    let plot = pages.history.chart_area;
    let page = &mut pages.history;
    page.response = Some(sample_response(base, DetailScope::Window, 10_000));
    page.custom_span_ms = Some(i64::from(plot.width) * 5_000 / 3);
    page.window_end_ms = base - 5_000 + page.zoom_ms();
    page.follow = false;

    // The cursor can be anywhere inside the bucket, including its first millisecond.
    for offset in [0, 2_500, 4_999, 5_000] {
        pages.history.cursor_ms = Some(base + offset);
        pages.show(&mut term, &ctx);
        let buf = term.backend().buffer();
        let selected = (0..plot.width)
            .filter(|&x| buf[(plot.x + x, plot.y)].bg == crate::ui::theme::palette().selection)
            .collect::<Vec<_>>();
        let expected = if offset < 5_000 { [3, 4, 5] } else { [6, 7, 8] };
        assert_eq!(selected, expected, "cursor offset {offset} ms");
    }
}

#[test]
fn history_hover_highlights_the_entire_bucket_and_moves_at_its_boundary() {
    use crate::ui::testing::mouse;
    use crossterm::event::MouseEventKind::Moved;

    let base = 1_700_000_000_000;
    let empty = Snapshot::default();
    let ctx = PageCtx::read_only(&empty);
    let mut pages = Pages::default();
    pages.switch_to(Domain::History);
    let mut term = test_terminal(100, 24);
    pages.show(&mut term, &ctx);
    let plot = pages.history.chart_area;
    pages.history.response = Some(sample_response(base, DetailScope::Window, 10_000));
    pages.history.custom_span_ms = Some(i64::from(plot.width) * 5_000 / 3);
    pages.history.window_end_ms = base - 5_000 + pages.history.zoom_ms();
    pages.show(&mut term, &ctx);
    let before = term.backend().buffer().clone();
    for (col, expected) in [(4, [3, 4, 5]), (5, [3, 4, 5]), (6, [6, 7, 8])] {
        pages.mouse(mouse(Moved, plot.x + col, plot.y));
        pages.show(&mut term, &ctx);
        let buf = term.backend().buffer();
        let changed = (0..plot.width)
            .filter(|&x| {
                let pos = (plot.x + x, plot.y);
                buf[pos].style() != before[pos].style()
            })
            .collect::<Vec<_>>();
        assert_eq!(changed, expected);
    }
}

use crate::core::Domain;
use std::{sync::Arc, time::Instant};

use crate::ui::testing::{TestTerminal, filter_actions, test_terminal};

use super::ProcessPage;
use crate::{
    collect::{SampleState, Snapshot},
    core::{ProcessKey, ProcessRow, SourceError},
    ui::{Page, PageAction, PageCtx},
};

fn row(pid: u32, instance: u64) -> ProcessRow {
    let key = ProcessKey {
        pid,
        start_time: 42,
    };
    ProcessRow {
        user: None,
        parent: None,
        key,
        can_terminate: true,
        instance: Some(instance),
        exited: false,
        name: format!("进程-{pid}"),
        metrics: Default::default(),
        memory_bytes: 1024 * 1024 * 2,
        cpu_percent: None,
    }
}

fn snapshot(rows: Vec<ProcessRow>) -> Snapshot {
    Snapshot {
        processes: crate::collect::DomainView {
            data: Some(Arc::new(rows)),
            state: SampleState::Ready,
            sampled_instant: Some(Instant::now()),
            ..Default::default()
        },
        ..Snapshot::default()
    }
}

fn draw(
    page: &mut ProcessPage,
    snapshot: &Snapshot,
    width: u16,
    height: u16,
    confirm: Option<&ProcessRow>,
) -> String {
    render_terminal(page, snapshot, width, height, confirm)
        .backend()
        .to_string()
}

fn render_terminal(
    page: &mut ProcessPage,
    snapshot: &Snapshot,
    width: u16,
    height: u16,
    confirm: Option<&ProcessRow>,
) -> TestTerminal {
    page.on_snapshot(snapshot);
    let mut term = test_terminal(width, height);
    let ctx = PageCtx {
        readonly: confirm.is_none(),
        confirm: confirm.map(|r| crate::ui::Dialog::Process(r, None)),
        termination: "请求终止",
        ..PageCtx::test(snapshot)
    };
    term.draw(|frame| page.draw(frame, &ctx)).unwrap();
    term
}

#[test]
fn tracks_instances_across_reorders_but_clears_on_pid_reuse() {
    let mut page = ProcessPage::default();
    let first = snapshot(vec![row(2, 1), row(3, 2)]);
    page.on_snapshot(&first);
    page.handle(PageAction::Down);
    assert_eq!(page.selected(&first).unwrap().key.pid, 3);
    // PID sorting moves the selected row from the second position to the first.
    let next = snapshot(vec![row(3, 2), row(4, 3)]);
    page.on_snapshot(&next);
    assert_eq!(page.selected(&next).unwrap().key.pid, 3);
    let recycled = snapshot(vec![row(3, 4), row(4, 3)]);
    page.on_snapshot(&recycled);
    assert!(page.selected(&recycled).is_none());
    page.handle(PageAction::Down);
    assert_eq!(
        page.selected(&recycled).unwrap().target().unwrap().instance,
        4
    );

    {
        use crate::config::ProcessMode;
        let parent = app_row(10, 10, None, true, None, "u");
        let child = app_row(11, 12, Some(10), false, None, "u");
        let data = snapshot(vec![parent, child.clone()]);
        let mut page = ProcessPage::default();
        page.set_mode(ProcessMode::Apps);
        page.on_snapshot(&Snapshot::default());
        page.on_snapshot(&data);
        page.handle(PageAction::End);
        let orphan = snapshot(vec![child.clone()]);
        page.on_snapshot(&orphan);
        assert_eq!(page.visible[0].depth, 0);
        assert_eq!(page.selected(&orphan).unwrap().key.pid, 11);
        let reused = snapshot(vec![app_row(10, 13, None, true, None, "u"), child]);
        page.on_snapshot(&reused);
        assert_eq!(page.visible.last().unwrap().depth, 0);
        assert_eq!(page.targets(&reused, false).unwrap()[0].instance, 12);
        let replacement = snapshot(vec![app_row(11, 14, None, true, None, "u")]);
        page.on_snapshot(&replacement);
        assert!(page.selected(&replacement).is_none());
        page.view.filter.draft = Some("missing".into());
        page.handle(PageAction::Filter(crate::ui::FilterAction::Apply));
        page.handle(PageAction::Down);
        assert!(page.selected(&replacement).is_none());
    }
}

#[test]
fn system_totals_stay_aligned_and_independent_of_visible_processes() {
    use crate::{config::ProcessMode, core::SystemInfo, ui::testing::mouse};
    use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
    let mut data = snapshot(vec![
        app_row(10, 10, None, true, None, "u"),
        app_row(11, 11, Some(10), false, None, "u"),
    ]);
    data.system.state = SampleState::Ready;
    data.system.data = Some(Arc::new(SystemInfo {
        cpu_percent: Some(32.5),
        memory_used: 3,
        memory_total: 4,
        ..Default::default()
    }));
    for locale in ["zh-CN", "en-US"] {
        crate::i18n::select(locale);
        let mut page = ProcessPage::default();
        let term = render_terminal(&mut page, &data, 80, 24, None);
        let buf = term.backend().buffer();
        let totals: Vec<_> = (0..80).filter(|&x| buf[(x, 4)].symbol() == "%").collect();
        assert_eq!(totals.len(), 2);
        for (x, field) in totals
            .into_iter()
            .zip([super::tree::Sort::Cpu, super::tree::Sort::Memory])
        {
            // The second cell of a wide Chinese glyph is blank in TestBackend.
            let (end, glyph) = match (field, locale) {
                (super::tree::Sort::Cpu, _) => (x, "U"),
                (_, "zh-CN") => (x - 1, "存"),
                _ => (x, "y"),
            };
            assert_eq!(buf[(end, 5)].symbol(), glyph);
            assert!(page.mouse(mouse(Down(Left), x, 4)));
            assert_eq!(page.view.sort, field);
        }
        let check = |page: &mut ProcessPage| {
            let text = draw(page, &data, 80, 24, None);
            let summary = text.lines().nth(4).unwrap();
            for value in ["32.5%", "75.0%"] {
                assert!(summary.contains(value), "{text}");
            }
            assert!(
                !summary.contains("整机") && !summary.contains("System"),
                "{text}"
            );
        };
        check(&mut page);
        for mode in [ProcessMode::Tree, ProcessMode::Apps] {
            page.set_mode(mode);
            page.handle(PageAction::Home);
            page.handle(PageAction::Processes(super::ProcessAction::Fold));
            assert_eq!(page.visible.len(), 1);
            check(&mut page);
        }
        for action in filter_actions("missing") {
            page.handle(action);
        }
        assert!(page.visible.is_empty());
        check(&mut page);
    }
}

#[test]
fn system_totals_distinguish_missing_zero_and_stale_samples() {
    use crate::core::SystemInfo;
    use std::time::Duration;
    crate::i18n::select("zh-CN");
    let mut page = ProcessPage::default();
    let mut data = snapshot(vec![row(1, 1)]);
    let mut summary = |data: &Snapshot| {
        draw(&mut page, data, 80, 12, None)
            .lines()
            .nth(1)
            .unwrap()
            .to_owned()
    };
    assert_eq!(summary(&data).matches('—').count(), 4);
    data.system.state = SampleState::Failed(SourceError::Denied);
    assert!(summary(&data).contains("整机不可用"));
    data.system.state = SampleState::Ready;
    data.system.data = Some(Arc::new(SystemInfo {
        cpu_percent: Some(0.0),
        ..Default::default()
    }));
    let zero = summary(&data);
    assert!(zero.contains("0.0%") && zero.contains('—'));
    Arc::make_mut(data.system.data.as_mut().unwrap()).memory_total = 1024;
    data.system.interval = Duration::from_secs(1);
    data.system.sampled_instant = Some(Instant::now() - Duration::from_secs(5));
    let stale = summary(&data);
    assert!(stale.contains("整机已过期"));
    assert_eq!(stale.matches("0.0%").count(), 2);
    data.system.sampled_instant = Some(Instant::now());
    assert!(!summary(&data).contains("过期"));
}

#[test]
fn scrolls_by_the_visible_height_and_fits_after_resize() {
    crate::i18n::select("zh-CN");
    let mut page = ProcessPage::default();
    let data = snapshot((11..50).map(|pid| row(pid, 1)).collect());
    draw(&mut page, &data, 80, 10, None);
    page.handle(PageAction::PageDown);
    assert_eq!(page.selected(&data).unwrap().key.pid, 17);
    for (width, height, header) in [(80, 7, 1), (46, 10, 1), (47, 10, 2), (80, 8, 2)] {
        draw(&mut page, &data, width, height, None);
        assert_eq!(page.table.y, header);
        assert_eq!(page.selected(&data).unwrap().key.pid, 17);
    }
    page.handle(PageAction::End);
    let narrow = draw(&mut page, &data, 22, 5, None);
    assert!(narrow.contains("49"));
    assert!(narrow.contains("只读"));
    assert!(!narrow.contains("结束"));
    assert_eq!(page.selected(&data).unwrap().key.pid, 49);
}

#[test]
fn dialog_shows_frozen_instance_and_resists_untrusted_names() {
    crate::i18n::select("zh-CN");
    let mut pages = crate::ui::Pages::default();
    let data = snapshot(vec![row(2, 3)]);
    let mut target = row(u32::MAX, 2);
    target.name = "示例\n名称\x1b[1m".into();
    let ctx = PageCtx {
        confirm: Some(crate::ui::Dialog::Process(&target, None)),
        ..PageCtx::test(&data)
    };
    let mut term = test_terminal(22, 5);
    pages.show(&mut term, &ctx);
    let popup = term.backend().to_string();
    assert!(pages.confirm_visible());
    assert!(popup.contains("4294967295"));
    assert!(popup.contains("y 确认"));
    assert!(!popup.contains('\x1b'));
    pages.show(&mut test_terminal(8, 2), &ctx);
    assert!(!pages.confirm_visible());
}

#[test]
fn stale_data_keeps_metrics_and_recovers_layout() {
    crate::i18n::select("zh-CN");
    let mut page = ProcessPage::default();
    let mut data = snapshot(vec![row(100, 2)]);
    data.processes.state = SampleState::Failed(SourceError::Denied);
    let text = draw(&mut page, &data, 80, 12, None);
    for needle in ["权限不足", "上次更新", "2.0 MiB", "—", "进程-100"] {
        assert!(text.contains(needle), "missing {needle} in {text}");
    }

    {
        use std::time::Duration;
        crate::i18n::select("en-US");
        let mut page = ProcessPage::default();
        let mut data = snapshot((1..=30).map(|pid| row(pid, 1)).collect());
        data.processes.interval = Duration::from_secs(1);
        data.processes.sampled_instant = Some(Instant::now() - Duration::from_secs(5));
        let stale = draw(&mut page, &data, 80, 24, None);
        assert!(stale.contains("Stale data"));
        assert_eq!(page.table.height, 17);
        data.processes.sampled_instant = Some(Instant::now());
        let live = draw(&mut page, &data, 80, 24, None);
        assert!(!live.contains("Stale data"));
        assert_eq!(page.table.height, 18);
    }
}

#[test]
fn selected_process_metrics_are_not_repeated_below_table() {
    crate::i18n::select("zh-CN");
    let mut page = ProcessPage::default();
    let mut selected = row(2, 1);
    selected.cpu_percent = Some(12.5);
    let data = snapshot(vec![row(1, 9), selected]);
    page.on_snapshot(&data);
    page.handle(PageAction::Down);
    let text = draw(&mut page, &data, 120, 12, None);
    assert_eq!(text.matches("进程-2").count(), 1);
    assert_eq!(text.matches("12.5%").count(), 1);
    assert!(text.lines().last().unwrap().contains("Enter 完整详情"));
}

#[test]
fn sibling_sort_filter_detail_and_reused_fold() {
    use super::ProcessAction::*;
    let mut page = ProcessPage::default();
    let mut child = row(20, 2);
    child.parent = Some(10);
    child.cpu_percent = Some(5.);
    let mut sibling = row(30, 3);
    sibling.parent = Some(10);
    sibling.cpu_percent = Some(20.);
    let mut leaf = row(40, 4);
    leaf.parent = Some(20);
    leaf.cpu_percent = Some(90.);
    let mut data = snapshot(vec![row(10, 1), child, sibling, leaf]);
    draw(&mut page, &data, 80, 12, None);
    let order = |p: &ProcessPage| {
        p.visible
            .iter()
            .map(|v| (v.index, v.depth))
            .collect::<Vec<_>>()
    };
    page.handle(PageAction::Processes(Tree));
    for action in [
        PageAction::Header,
        PageAction::ColumnRight,
        PageAction::Sort,
        PageAction::Header,
    ] {
        page.handle(action);
    }
    assert_eq!(order(&page), [(0, 0), (2, 1), (1, 1), (3, 2)]);
    page.handle(PageAction::Processes(Fold));
    assert_eq!(page.visible.len(), 1);
    for action in filter_actions("2") {
        page.handle(action);
    }
    let sort = (page.view.sort, page.view.reversed);
    page.handle(PageAction::Processes(Inspect));
    assert_eq!(order(&page), [(0, 0), (1, 1)]);
    assert_eq!(page.selected(&data).unwrap().key.pid, 20);
    let detail = draw(&mut page, &data, 80, 12, None);
    assert!(page.inspecting());
    page.handle(PageAction::Processes(Clear));
    assert_eq!((page.view.sort, page.view.reversed), sort);
    assert_eq!(page.view.filter.text(), "2");
    assert_eq!(page.selected(&data).unwrap().key.pid, 20);
    assert!(!detail.contains("Unix"), "{detail}");
    page.handle(PageAction::Processes(Descendants));
    assert_eq!(order(&page), [(0, 0), (1, 1), (3, 2)]);
    page.handle(PageAction::Processes(Clear));
    assert_eq!(page.visible.len(), 1);
    Arc::make_mut(data.processes.data.as_mut().unwrap())[0] = row(10, 99);
    page.on_snapshot(&data);
    assert_eq!(page.visible.len(), 4);
    assert!(page.selected(&data).is_none());

    {
        use super::ProcessAction::*;
        let mut page = ProcessPage::default();
        let mut child = row(20, 2);
        child.parent = Some(10);
        let mut leaf = row(40, 4);
        leaf.parent = Some(20);
        let data = snapshot(vec![row(10, 1), child, leaf]);
        draw(&mut page, &data, 80, 12, None);
        page.handle(PageAction::Processes(Tree));
        assert_eq!(page.visible.len(), 3);
        page.handle(PageAction::Processes(FoldAll));
        assert_eq!(page.visible.len(), 1);
        page.handle(PageAction::Processes(FoldAll));
        assert_eq!(page.visible.len(), 3);
        // Expanding one parent shows its direct children only while deeper branches stay folded.
        page.handle(PageAction::Processes(FoldAll));
        assert_eq!(page.visible.len(), 1);
        page.handle(PageAction::Processes(Fold));
        assert_eq!(page.visible.len(), 2);
        // Flat lists have no branches to fold.
        page.handle(PageAction::Processes(Tree));
        page.handle(PageAction::Processes(FoldAll));
        assert_eq!(page.visible.len(), 3);
    }

    {
        let mut page = ProcessPage::default();
        let mut child = row(3, 1);
        child.parent = Some(2);
        let mut snapshot = snapshot(vec![row(2, 1), child]);
        page.on_snapshot(&snapshot);
        assert_eq!(page.targets(&snapshot, false).unwrap().len(), 1);
        assert!(!page.has_tree());
        assert_eq!(page.targets(&snapshot, true).unwrap().len(), 2);
        assert!(page.has_tree());
        Arc::make_mut(snapshot.processes.data.as_mut().unwrap())[1].parent = None;
        page.on_snapshot(&snapshot);
        assert!(!page.has_tree());
        page.handle(PageAction::Processes(super::ProcessAction::Tree));
        assert!(page.has_tree());
        assert_eq!(page.targets(&snapshot, true).unwrap().len(), 1);
    }
}
#[test]
fn header_focus_sort_direction_and_visible_columns() {
    crate::i18n::select("zh-CN");
    use PageAction::{ColumnRight as Right, Sort};
    let mut a = row(2, 1);
    a.cpu_percent = Some(10.);
    let mut b = row(3, 1);
    b.cpu_percent = Some(80.);
    let data = snapshot(vec![a, b, row(4, 1)]);
    let mut page = ProcessPage::default();
    let initial = draw(&mut page, &data, 90, 12, None);
    assert!(!initial.contains("排序"));
    assert!(initial.contains("t 进程树"));
    page.handle(PageAction::Up);
    assert!(page.selected(&data).is_none());
    let header = draw(&mut page, &data, 90, 12, None);
    assert!(
        header
            .lines()
            .nth(10)
            .unwrap_or_default()
            .contains("按名称正序排序"),
        "{header}"
    );
    page.handle(PageAction::Sort);
    let toggled = draw(&mut page, &data, 90, 12, None);
    assert!(
        toggled
            .lines()
            .nth(10)
            .unwrap_or_default()
            .contains("按名称逆序排序"),
        "{toggled}"
    );
    let key = |page: &mut ProcessPage, k| page.handle(k);
    key(&mut page, Right);
    key(&mut page, Right);
    key(&mut page, Sort);
    let order = |page: &ProcessPage| page.visible.iter().map(|v| v.index).collect::<Vec<_>>();
    assert_eq!(order(&page), [1, 0, 2]);
    assert!(draw(&mut page, &data, 90, 12, None).contains("CPU↓"));
    key(&mut page, Sort);
    assert_eq!(order(&page), [0, 1, 2]);
    assert!(draw(&mut page, &data, 90, 12, None).contains("CPU↑"));
    draw(&mut page, &data, 24, 8, None);
    key(&mut page, Right);
    assert_eq!(page.table_input.focused, Some(1));
    key(&mut page, Sort);
    key(&mut page, Sort);
    page.handle(PageAction::Down);
    assert_eq!(page.selected(&data).unwrap().key.pid, 4);
}

#[test]
fn user_column_sorts_filters_and_survives_in_narrow_details() {
    crate::i18n::select("zh-CN");
    use super::ProcessAction::*;
    let mut a = row(2, 1);
    a.user = Some("bob".into());
    let mut b = row(3, 1);
    b.user = Some("Alice".into());
    let data = snapshot(vec![a, b, row(4, 1)]);
    let mut page = ProcessPage::default();
    let wide = draw(&mut page, &data, 80, 12, None);
    assert!(wide.contains("用户") && wide.contains("Alice"));
    for action in [
        PageAction::Header,
        PageAction::ColumnRight,
        PageAction::ColumnRight,
        PageAction::ColumnRight,
        PageAction::Sort,
    ] {
        page.handle(action);
    }
    let order = |page: &ProcessPage| page.visible.iter().map(|v| v.index).collect::<Vec<_>>();
    assert_eq!(order(&page), [1, 0, 2]);
    page.handle(PageAction::Sort);
    assert_eq!(order(&page), [0, 1, 2]);
    page.handle(PageAction::Header);
    for action in filter_actions("a") {
        page.handle(action);
    }
    assert_eq!(order(&page), [1]);
    assert!(!draw(&mut page, &data, 55, 12, None).contains("Alice"));
    page.handle(PageAction::Processes(Inspect));
    let narrow = draw(&mut page, &data, 55, 12, None);
    assert!(
        narrow.contains("用户") && narrow.contains("Alice"),
        "{narrow}"
    );
}
#[test]
fn filters_case_insensitive_names_and_partial_pids() {
    let mut rows = [row(1234, 1), row(5678, 2)];
    rows[0].name = "TaskWorker".into();
    rows[1].name = "进程-Éditeur".into();
    let mut view = super::tree::View::default();
    let tree = std::cell::OnceCell::new();
    for (query, index) in [("kWorK", 0), ("程-éD", 1), ("234", 0)] {
        view.filter.set(query.into());
        let visible = view.flatten(&rows, &tree);
        assert_eq!(visible.len(), 1, "{query}");
        assert_eq!(visible[0].index, index, "{query}");
    }
}

fn app_row(
    pid: u32,
    instance: u64,
    parent: Option<u32>,
    window: bool,
    id: Option<&str>,
    sid: &str,
) -> ProcessRow {
    let mut r = row(pid, instance);
    r.parent = parent;
    r.name = "worker.exe".into();
    r.metrics = Some(Box::new(crate::core::ProcessMetrics {
        exe: Some(format!("C:/program-{pid}/worker.exe")),
        application: Some(crate::core::Application {
            owner_sid: sid.into(),
            id: id.map(str::to_owned),
            window,
        }),
        ..Default::default()
    }));
    r
}

#[test]
fn app_identity_precedes_parent_and_never_merges_by_name() {
    use crate::config::ProcessMode;
    let mut rows = vec![
        app_row(1, 10, None, true, Some("A"), "u"),
        app_row(2, 11, None, true, None, "u"),
        app_row(3, 12, Some(2), false, Some("A"), "u"),
        app_row(4, 13, Some(3), false, None, "u"),
        app_row(5, 14, Some(1), false, Some("A"), "other"),
        app_row(6, 15, Some(2), false, Some("B"), "u"),
        app_row(7, 16, Some(2), false, None, "u"),
        app_row(8, 17, None, true, Some("A"), "u"),
        app_row(9, 18, Some(2), false, None, "u"),
    ];
    rows[6].instance = None;
    rows[8].metrics = None; // outside the current session
    rows[1].cpu_percent = Some(8.);
    rows[1].memory_bytes = 9 * 1024 * 1024;
    rows[2].cpu_percent = Some(6.);
    rows[3].cpu_percent = Some(4.);
    rows.reverse();
    let mut page = ProcessPage::default();
    page.set_mode(ProcessMode::Apps);
    page.view.sort = super::tree::Sort::Cpu;
    let data = snapshot(rows);
    let screen = draw(&mut page, &data, 100, 20, None);
    assert!(screen.contains("~10.0%"), "{screen}");
    let groups: Vec<_> = page
        .visible
        .iter()
        .filter_map(|v| v.group.as_ref())
        .collect();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].count, 4);
    assert_eq!(groups[0].row.memory_bytes, 8 * 1024 * 1024);
    assert_eq!(groups[1].count, 1);
    let mut indices: Vec<_> = page
        .visible
        .iter()
        .filter(|v| v.group.is_none())
        .map(|v| v.index)
        .collect();
    indices.sort_unstable();
    assert_eq!(indices, (0..9).collect::<Vec<_>>());
    page.view.sort = super::tree::Sort::Memory;
    let visible = page
        .view
        .flatten(data.processes.data.as_ref().unwrap(), &Default::default());
    assert_eq!(visible[0].group.as_ref().unwrap().count, 1);
    assert_eq!(visible[2].group.as_ref().unwrap().count, 4);
}

#[test]
fn groups_are_not_targets_and_filter_expansion_is_temporary() {
    use super::ProcessAction::*;
    use crate::config::ProcessMode;
    let parent = app_row(10, 10, None, true, None, "u");
    let child = app_row(11, 12, Some(10), false, None, "u");
    let data = snapshot(vec![parent, child.clone()]);
    let mut page = ProcessPage::default();
    page.set_mode(ProcessMode::Apps);
    page.on_snapshot(&Snapshot::default());
    page.on_snapshot(&data);
    page.handle(PageAction::Home);
    assert!(page.on_group());
    assert!(page.selected(&data).is_none());
    assert!(page.targets(&data, true).is_none());
    assert!(page.targets(&data, false).is_none());
    page.handle(PageAction::Processes(Inspect));
    assert!(!page.inspecting());
    page.handle(PageAction::Processes(Fold));
    assert_eq!(page.visible.len(), 1);
    page.view.filter.draft = Some("11".into());
    page.handle(PageAction::Filter(crate::ui::FilterAction::Apply));
    assert_eq!(page.visible.len(), 2);
    assert_eq!(page.targets(&data, false).unwrap()[0].instance, 12);
    page.handle(PageAction::Filter(crate::ui::FilterAction::Clear));
    assert_eq!(page.visible.len(), 1);
    page.handle(PageAction::Processes(FoldAll));
    assert_eq!(page.visible.len(), 3);
    page.handle(PageAction::End);
}

#[test]
fn mouse_sorts_actual_columns_and_preserves_instance() {
    use crate::ui::testing::mouse;
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    let mut a = row(10, 100);
    a.cpu_percent = Some(1.);
    let mut b = row(20, 200);
    b.cpu_percent = Some(9.);
    let data = snapshot(vec![a, b]);
    let mut page = ProcessPage::default();
    for (width, header) in [(32, 1), (45, 1), (46, 2), (80, 2)] {
        let term = render_terminal(&mut page, &data, width, 12, None);
        let x = (0..width)
            .find(|&x| term.backend().buffer()[(x, header)].symbol() == "C")
            .unwrap();
        assert!(page.mouse(mouse(Down(Left), 3, header + 1)));
        assert!(page.mouse(mouse(Down(Left), x, header)));
        assert!(page.view.sort == super::tree::Sort::Cpu);
        assert_eq!(page.visible[0].index, 1);
        assert_eq!(page.selected(&data).unwrap().instance, Some(100));
        assert!(page.mouse(mouse(Down(Left), x, 1)));
        assert_eq!(page.visible[0].index, 0);
        assert!(!page.mouse(mouse(Down(Left), 3, 5)));
        page.view.sort = super::tree::Sort::Pid;
    }
}

#[test]
fn drag_scrollbar_then_click_and_fold_a_tree() {
    use crate::ui::testing::mouse;
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    let mut rows = (1..=40).map(|pid| row(pid, pid as u64)).collect::<Vec<_>>();
    rows[39].parent = Some(39);
    let data = snapshot(rows);
    let mut page = ProcessPage::default();
    page.set_mode(crate::config::ProcessMode::Tree);
    draw(&mut page, &data, 80, 10, None);
    page.mouse(mouse(Down(Left), 79, 3));
    assert!(page.mouse(mouse(Drag(Left), 76, 9)));
    draw(&mut page, &data, 80, 10, None);
    page.mouse(mouse(Up(Left), 79, 7));
    assert!(!page.mouse(mouse(Drag(Left), 79, 2)));
    assert!(page.mouse(mouse(Down(Left), 4, 8)));
    assert_eq!(page.selected(&data).unwrap().key.pid, 40);
    assert!(page.mouse(mouse(Down(Left), 2, 7)));
    assert_eq!(page.visible.len(), 39);
    assert_eq!(page.selected(&data).unwrap().key.pid, 39);
    draw(&mut page, &data, 22, 5, None);
    page.mouse(mouse(Down(Left), 21, 2));
    page.mouse(mouse(Drag(Left), 21, 1));
    assert!(page.mouse(mouse(ScrollUp, 2, 2)));
}

#[test]
fn multirow_headers_highlight_the_whole_column_in_each_theme() {
    use crate::ui::{Pages, testing::mouse, theme};
    use crossterm::event::MouseEventKind::Moved;
    use ratatui::style::Modifier;

    let data = snapshot(vec![row(1, 1)]);
    let ctx = PageCtx::test(&data);
    let mut term = test_terminal(120, 24);
    for name in ["default", "amber", "violet"] {
        theme::configure(name, true);
        let colors = theme::palette();
        let mut pages = Pages::default();
        pages.show(&mut term, &ctx);
        let columns = pages.processes.table_input.columns.clone();
        let buf = term.backend().buffer();
        let table = pages.processes.table;
        for x in table.left()..table.right() {
            let spacer = &buf[(x, table.y - 2)];
            assert_eq!(spacer.symbol(), " ");
            assert!(spacer.modifier.contains(Modifier::UNDERLINED));
            assert_eq!(spacer.underline_color, crate::ui::theme::RULE);
            let summary = &buf[(x, table.y - 1)];
            let title = &buf[(x, table.y)];
            assert_eq!(summary.bg, theme::CONTENT);
            assert_eq!(title.bg, theme::CONTENT);
            assert!(!summary.modifier.contains(Modifier::UNDERLINED));
            assert!(title.modifier.contains(Modifier::UNDERLINED));
            assert_eq!(title.underline_color, crate::ui::theme::RULE);
        }
        for pair in columns.windows(2) {
            let x = pair[0].0.right();
            assert_eq!(x + 1, pair[1].0.x);
            for y in table.y - 1..=table.y + 1 {
                assert_eq!(buf[(x, y)].symbol(), "│");
                assert_eq!(buf[(x, y)].fg, theme::RULE);
            }
            assert_eq!(buf[(x, table.y + 2)].symbol(), " ");
        }
        let second = columns[1].0.x;
        for (i, &(mut rect, _)) in columns.iter().enumerate() {
            let label_x = rect.x;
            let end = columns.get(i + 1).map_or(rect.right(), |(next, _)| next.x);
            rect.x = if i == 0 { table.left() } else { rect.x - 1 };
            rect.width = end - rect.x;
            assert_eq!(rect.height, 2);
            assert!(pages.mouse(mouse(Moved, label_x, rect.y)));
            pages.show(&mut term, &ctx);
            assert!(!pages.mouse(mouse(Moved, rect.right() - 1, rect.y + 1)));
            let buf = term.backend().buffer();
            if i == 0 {
                assert_eq!(buf[(second, rect.y)].bg, theme::CONTENT);
                assert_eq!(buf[(rect.x - 1, rect.y)].bg, colors.panel);
            }
            for pos in rect.positions() {
                let cell = &buf[pos];
                if !cell.modifier.contains(Modifier::REVERSED) {
                    assert_eq!(cell.bg, colors.hover);
                    assert_ne!(cell.bg, buf[(0, rect.y)].bg);
                }
            }
        }
    }
    theme::configure("default", true);
}

#[test]
fn filtered_clicks_cannot_pass_through_confirmation_or_select_hidden_processes() {
    use crate::ui::{Dialog, Pages, testing::mouse};
    use crossterm::event::{
        MouseButton::Left,
        MouseEventKind::{Down, Moved},
    };
    let data = snapshot(vec![row(1, 1), row(2, 2), row(11, 3)]);
    let mut pages = Pages::default();
    let mut ctx = PageCtx {
        termination: "kill",
        ..PageCtx::test(&data)
    };
    let mut term = test_terminal(90, 12);
    pages.show(&mut term, &ctx);
    assert!(pages.mouse(mouse(Moved, 3, 2)));
    pages.show(&mut term, &ctx);
    assert!(
        term.backend().buffer()[(3, 2)]
            .modifier
            .intersects(ratatui::style::Modifier::REVERSED)
            || term.backend().buffer()[(3, 2)].bg == crate::ui::theme::palette().hover
    );
    assert!(!pages.mouse(mouse(Moved, 4, 2)));
    assert!(pages.mouse(mouse(Moved, 4, 6)));
    pages.show(&mut term, &ctx);
    assert!(pages.hovered.is_none());
    for action in filter_actions("1") {
        pages.handle(action, &ctx);
    }
    pages.show(&mut term, &ctx);
    assert!(pages.mouse(mouse(Down(Left), 12, 4)));
    let target = pages.processes.selected(&data).unwrap();
    assert_eq!(target.key.pid, 11);
    ctx.confirm = Some(Dialog::Process(target, None));
    pages.show(&mut term, &ctx);
    assert!(!pages.mouse(mouse(Moved, 12, 2)));
    assert!(!pages.mouse(mouse(Moved, 14, 0)));
    let (x, y) = (0..12)
        .flat_map(|y| (0..90).map(move |x| (x, y)))
        .find(|&(x, y)| pages.shortcut(mouse(Down(Left), x, y)) == Some(crate::ui::Control::Accept))
        .unwrap();
    assert!(pages.mouse(mouse(Moved, x, y)));
    pages.show(&mut term, &ctx);
    assert!(pages.confirm_visible());
    assert!(!pages.mouse(mouse(Down(Left), 12, 2)));
    assert!(!pages.mouse(mouse(Down(Left), 14, 0)));
    assert_eq!(pages.processes.selected(&data).unwrap().key.pid, 11);
}

#[test]
fn network_round_trips_restore_both_pages_after_refresh() {
    use crate::core::{EndpointRow, Owner, Protocol};
    use crate::ui::{FilterAction, Pages, ProcessAction};

    let endpoint = |port, pid: Option<u32>| EndpointRow {
        protocol: Protocol::Tcp,
        local: ([127, 0, 0, 1], port).into(),
        remote: None,
        tcp_state: Some("LISTEN"),
        owner: pid.map(|pid| Owner { pid, name: None }),
    };
    let mut data = snapshot(vec![row(7, 1), row(70, 2), row(8, 3)]);
    data.endpoints.state = SampleState::Ready;
    data.endpoints.data = Some(
        vec![
            endpoint(80, Some(70)),
            endpoint(81, Some(7)),
            endpoint(82, None),
        ]
        .into(),
    );
    let ctx = PageCtx::read_only(&data);
    let mut pages = Pages::default();
    let mut term = test_terminal(100, 14);

    let filter = |pages: &mut Pages, text: &str| {
        for action in filter_actions(text) {
            pages.handle(action, &ctx);
        }
    };
    pages.show(&mut term, &ctx);
    filter(&mut pages, "进程");
    pages.handle(PageAction::Down, &ctx);
    assert_eq!(pages.processes.selected(&data).unwrap().key.pid, 8);
    pages.switch_to(Domain::Network);
    pages.show(&mut term, &ctx);
    filter(&mut pages, "LISTEN");
    pages.handle(PageAction::End, &ctx);
    assert!(matches!(
        pages.handle(PageAction::Related, &ctx),
        Some(crate::ui::PageIntent::Notice(_))
    ));
    assert_eq!(pages.active, Domain::Network);
    pages.handle(PageAction::Up, &ctx);
    pages.handle(PageAction::Related, &ctx);
    assert_eq!(pages.active, Domain::Processes);
    let empty = Snapshot::default();
    let pending = PageCtx::read_only(&empty);
    pages.show(&mut term, &pending);
    pages.show(&mut term, &ctx);
    assert!(!pages.processes.inspecting());
    assert_eq!(pages.processes.selected(&data).unwrap().key.pid, 7);
    assert_eq!(pages.processes.visible.len(), 1);
    pages.handle(PageAction::Processes(ProcessAction::Inspect), &ctx);
    assert!(pages.processes.inspecting());
    pages.handle(PageAction::Processes(ProcessAction::Clear), &ctx);
    assert_eq!(pages.active, Domain::Processes);
    assert!(!pages.processes.inspecting());
    assert_eq!(pages.processes.selected(&data).unwrap().key.pid, 7);

    let mut refreshed = snapshot(vec![row(8, 3), row(70, 2)]);
    refreshed.endpoints.state = SampleState::Ready;
    refreshed.endpoints.data = Some(
        vec![
            endpoint(81, Some(7)),
            endpoint(80, Some(70)),
            endpoint(83, Some(8)),
            endpoint(84, Some(8)),
        ]
        .into(),
    );
    let next = PageCtx::read_only(&refreshed);
    pages.handle(PageAction::Processes(ProcessAction::Clear), &ctx);

    pages.show(&mut term, &pending);
    pages.show(&mut term, &next);
    assert_eq!(pages.active, Domain::Network);
    assert_eq!(pages.network.list.filter.text(), "LISTEN");
    assert_eq!(
        pages
            .network
            .list
            .selected(&refreshed.endpoints)
            .unwrap()
            .local
            .port(),
        81
    );
    pages.switch_to(Domain::Processes);
    pages.show(&mut term, &next);
    pages.handle(PageAction::Related, &next);
    pages.show(&mut term, &next);
    assert_eq!(pages.active, Domain::Network);
    assert_eq!(pages.network.list.filter.text(), "pid=8");
    assert_eq!(
        pages
            .network
            .list
            .selected(&refreshed.endpoints)
            .unwrap()
            .local
            .port(),
        83
    );
    pages.handle(PageAction::Filter(FilterAction::Clear), &next);
    pages.show(&mut term, &pending);
    pages.show(&mut term, &next);
    assert_eq!(pages.active, Domain::Processes);
    assert_eq!(pages.processes.view.filter.text(), "进程");
    assert_eq!(pages.processes.selected(&refreshed).unwrap().key.pid, 8);
    assert!(!pages.processes.inspecting());
    assert_eq!(pages.network.list.filter.text(), "LISTEN");

    pages.handle(PageAction::Related, &next);
    pages.show(&mut term, &next);
    assert!(!pages.route(crate::ui::Route::Forward));
    assert!(pages.route(crate::ui::Route::Back));
    assert_eq!(pages.active, Domain::Processes);
    assert_eq!(pages.network.list.filter.text(), "LISTEN");
    assert!(pages.route(crate::ui::Route::Back));
    assert_eq!(pages.active, Domain::Network);
    assert!(pages.route(crate::ui::Route::Forward));
    assert_eq!(pages.active, Domain::Processes);
    assert!(!pages.route(crate::ui::Route::Forward));
}

#[test]
fn inspector_hides_arguments_and_copies_whole_wrapped_field() {
    use super::ProcessAction::*;
    use PageAction::Processes;
    let mut item = row(42, 77);
    let command = format!("demo --token=secret {}", "中文".repeat(48));
    item.metrics = Some(Box::new(crate::core::ProcessMetrics {
        profile: Some(Box::new(crate::core::Profile {
            disk_error: None,
            exe: Some("/opt/demo".into()),
            cwd: Some("/tmp".into()),
            command: Some(command.clone()),
            status: "Running".into(),
            read_bps: Some(1024),
            write_bps: None,
        })),
        ..Default::default()
    }));
    let data = snapshot(vec![item]);
    let mut page = ProcessPage::default();
    page.on_snapshot(&data);
    page.handle(Processes(Inspect));
    let text = draw(&mut page, &data, 90, 19, None);
    assert!(text.contains("/opt/demo") && text.contains("/tmp"));
    assert!(!text.contains("secret"));
    page.handle(PageAction::End);
    assert!(page.inspector.as_ref().unwrap().copy().is_none());
    page.handle(Processes(Reveal));
    assert!(draw(&mut page, &data, 90, 19, None).contains("secret"));
    draw(&mut page, &data, 24, 6, None);
    page.handle(PageAction::End);
    assert_eq!(page.inspector.as_ref().unwrap().copy(), Some(command));
    page.handle(Processes(SectionNext));
    assert!(draw(&mut page, &data, 80, 15, None).contains("1.0 KiB/s"));
    page.handle(Processes(SectionPrevious));
    assert!(!draw(&mut page, &data, 90, 19, None).contains("secret"));
    page.handle(Processes(Clear));
    assert!(!page.inspecting());
    assert_eq!(page.selected(&data).unwrap().instance, Some(77));
}

#[test]
fn inspector_reports_denied_disk_access_in_both_directions() {
    use super::ProcessAction::*;
    let mut item = row(42, 77);
    item.metrics = Some(Box::new(crate::core::ProcessMetrics {
        profile: Some(Box::new(crate::core::Profile {
            disk_error: Some(SourceError::Denied),
            ..Default::default()
        })),
        ..Default::default()
    }));
    let data = snapshot(vec![item]);
    let mut page = ProcessPage::default();
    page.on_snapshot(&data);
    page.handle(PageAction::Processes(Inspect));
    page.handle(PageAction::Processes(SectionNext));
    let text = draw(&mut page, &data, 80, 15, None);
    assert_eq!(text.matches(&SourceError::Denied.to_string()).count(), 2);
}

#[test]
fn inspector_pauses_recovers_and_freezes_on_same_second_reuse() {
    use super::ProcessAction::*;
    use PageAction::Processes;
    let first = snapshot(vec![row(42, 100)]);
    let mut page = ProcessPage::default();
    page.on_snapshot(&first);
    page.handle(Processes(Inspect));
    page.handle(Processes(SectionNext));
    draw(&mut page, &first, 100, 15, None);
    let mut unknown = row(42, 100);
    unknown.instance = None;
    unknown.memory_bytes = 0;
    let uncertain = snapshot(vec![unknown]);
    let text = draw(&mut page, &uncertain, 100, 15, None);
    assert!(text.contains(crate::i18n::tr("inspector.paused")) && text.contains("2.0 MiB"));
    assert!(page.selected(&uncertain).is_none());
    let mut recovered = row(42, 100);
    recovered.memory_bytes = 4096;
    let next = snapshot(vec![recovered]);
    assert!(draw(&mut page, &next, 100, 15, None).contains("4.0 KiB"));
    assert!(page.selected(&next).is_some());
    let replacement = snapshot(vec![row(42, 101)]);
    let text = draw(&mut page, &replacement, 100, 15, None);
    assert!(text.contains(crate::i18n::tr("inspector.exited")) && text.contains("4.0 KiB"));
    assert_eq!(page.inspection(), (None, false));
    assert!(page.selected(&replacement).is_none());
    assert!(draw(&mut page, &first, 100, 15, None).contains("4.0 KiB"));

    {
        use super::ProcessAction::*;
        use PageAction::Processes;
        let mut data = snapshot(vec![row(42, 1)]);
        let mut page = ProcessPage::default();
        page.on_snapshot(&data);
        page.handle(Processes(Inspect));
        assert!(!page.inspection().1);
        page.handle(Processes(SectionPrevious));
        assert!(page.inspection().1);
        data.endpoints.state = SampleState::Ready;
        data.endpoints.data = Some(
            vec![crate::core::EndpointRow {
                protocol: crate::core::Protocol::Udp,
                local: "127.0.0.1:8080".parse().unwrap(),
                remote: None,
                tcp_state: None,
                owner: Some(crate::core::Owner {
                    pid: 42,
                    name: None,
                }),
            }]
            .into(),
        );
        assert!(draw(&mut page, &data, 80, 12, None).contains("127.0.0.1:8080"));
        let gone = snapshot(vec![]);
        assert!(draw(&mut page, &gone, 80, 12, None).contains("127.0.0.1:8080"));
        assert_eq!(page.inspection(), (None, false));
    }
}
#[test]
fn inspector_buttons_follow_rendered_labels_and_resize() {
    use crate::{
        config::keys::Binding as B,
        ui::{Control::Key, testing::mouse},
    };
    use crossterm::event::{
        MouseButton::{Left, Right},
        MouseEventKind::Down,
    };
    let data = snapshot(vec![row(42, 77)]);
    for lang in ["en-US", "zh-CN"] {
        crate::i18n::select(lang);
        let mut page = ProcessPage::default();
        draw(&mut page, &data, 100, 16, None);
        assert!((0..100).any(|x| page.input().shortcuts.at(x, 15) == Some(Key(B::Inspect))));
        page.handle(PageAction::Processes(super::ProcessAction::Inspect));
        for (width, perf, net) in [
            (
                100,
                if lang == "en-US" { 11 } else { 7 },
                if lang == "en-US" { 24 } else { 13 },
            ),
            (22, 7, 14),
        ] {
            let term = render_terminal(&mut page, &data, width, 16, None);
            let command_y = (2..14)
                .find(|&y| term.backend().buffer()[(1, y)].symbol() == "▸")
                .unwrap();
            assert_eq!(
                page.input().shortcuts.at(1, command_y),
                Some(Key(B::Reveal))
            );
            assert!(!page.mouse(mouse(Down(Right), net, 1)));
            assert!(page.mouse(mouse(Down(Left), net, 1)));
            assert!(page.inspection().1);
            draw(&mut page, &data, width, 16, None);
            assert_eq!(page.input().shortcuts.at(1, command_y), None);
            assert!(page.mouse(mouse(Down(Left), perf, 1)));
            assert!(!page.inspection().1);
            assert!(draw(&mut page, &data, width, 16, None).contains("CPU"));
            assert!(page.mouse(mouse(Down(Left), 2, 1)));
            let term = render_terminal(&mut page, &data, width, 16, None);
            let command_y = (2..14)
                .find(|&y| term.backend().buffer()[(1, y)].symbol() == "▸")
                .unwrap();
            assert_eq!(
                page.input().shortcuts.at(1, command_y),
                Some(Key(B::Reveal))
            );
            assert!(!page.mouse(mouse(Down(Left), width - 1, 1)));
        }
        draw(&mut page, &data, 50, 8, None);
        assert_eq!(page.input().shortcuts.at(1, 10), None);
        page.handle(PageAction::End);
        draw(&mut page, &data, 50, 8, None);
        assert_eq!(page.input().shortcuts.at(1, 6), Some(Key(B::Reveal)));
    }
}

#[test]
fn traffic_history_uses_its_own_clock_and_rejects_another_instance() {
    use super::ProcessAction::*;
    use crate::collect::traffic::{TcpRates, Traffic};
    use PageAction::Processes;
    crate::i18n::select("en-US");
    let mut data = snapshot(vec![row(9, 77)]);
    let mut page = ProcessPage::default();
    page.on_snapshot(&data);
    page.handle(Processes(Inspect));
    page.handle(Processes(SectionNext));
    let target = page.inspection().0.unwrap();
    let start = Instant::now();
    let sample = |bps, partial| Ok(Some(TcpRates { bps, partial }));
    let mut show = |n, instance, rates| {
        data.traffic.state = SampleState::Ready;
        data.traffic.sampled_instant = Some(start + std::time::Duration::from_secs(n));
        data.traffic.data = Some(Arc::new(Traffic {
            target: crate::core::ProcessTarget { instance, ..target },
            generation: 1,
            rates,
        }));
        draw(&mut page, &data, 100, 15, None)
    };
    assert!(show(1, 77, Ok(None)).contains("TCP receive  —"));
    let read = show(2, 77, sample([1024, 2048], false));
    assert!(read.contains("TCP receive  1.0 KiB/s") && read.contains("TCP send  2.0 KiB/s"));
    assert!(show(3, 78, sample([8192, 1024], false)).contains("TCP receive  1.0 KiB/s"));
    assert!(show(4, 77, sample([2048, 4096], false)).contains("TCP receive  2.0 KiB/s"));
    let failed = show(5, 77, Err(SourceError::Denied));
    let partial = show(6, 77, sample([0, 2048], true));
    assert!(
        partial.contains("TCP receive  ~0.0 B/s") && partial.contains("TCP send  ~2.0 KiB/s"),
        "{partial}"
    );
    assert!(failed.contains("TCP receive  —") && failed.contains(&SourceError::Denied.to_string()));
}

#[test]
fn desktop_actions_follow_target_permissions_and_input_focus() {
    use crate::{
        config::keys::Binding as B,
        ui::{
            Control::{Key, Select},
            FilterAction, Pages, Tab,
            testing::mouse,
        },
    };
    use crossterm::event::{
        MouseButton::Left,
        MouseEventKind::{Down, ScrollUp},
    };
    let click = |x, y| mouse(Down(Left), x, y);
    let data = snapshot(vec![row(101, 1)]);
    let mut pages = Pages::default();
    let mut term = test_terminal(120, 30);
    let ctx = PageCtx::test(&data);
    let controls = |pages: &Pages, y| {
        (0..120)
            .filter_map(|x| pages.shortcut(click(x, y)))
            .collect::<Vec<_>>()
    };
    pages.show(&mut term, &ctx);
    for key in [B::Refresh, B::Inspect, B::Kill] {
        assert!(controls(&pages, 2).contains(&Key(key)));
        assert!(!controls(&pages, 29).contains(&Key(key)));
    }
    assert_eq!(pages.shortcut(click(60, 0)), Some(Key(B::Filter)));
    assert_eq!(pages.shortcut(click(5, 28)), Some(Select(Tab::Settings)));
    pages.show(&mut term, &PageCtx::read_only(&data));
    assert!(!controls(&pages, 2).contains(&Key(B::Kill)));
    pages.handle(PageAction::Filter(FilterAction::Begin), &ctx);
    pages.handle(
        PageAction::Filter(FilterAction::Edit(crate::ui::TextEdit::Insert('x'))),
        &ctx,
    );
    pages.show(&mut term, &ctx);
    assert!(
        term.backend()
            .to_string()
            .lines()
            .next()
            .unwrap()
            .contains("x▏")
    );
    assert!(!pages.mouse(click(4, 4)));
    assert_eq!(controls(&pages, 2), vec![crate::ui::Control::Accept; 120]);
    assert_eq!(
        pages.shortcut(click(5, 28)),
        Some(crate::ui::Control::Accept)
    );
    pages.handle(PageAction::Filter(FilterAction::Cancel), &ctx);
    pages.show(&mut term, &ctx);
    assert!(pages.select_tab(click(4, 4)));
    assert_eq!(pages.active, Domain::Performance);
    pages.show(&mut term, &ctx);
    assert!(pages.select_tab(mouse(ScrollUp, 4, 4)));
    assert_eq!(pages.active, Domain::Processes);
    for (w, h) in [(79, 30), (120, 17)] {
        pages.show(&mut test_terminal(w, h), &ctx);
        assert_ne!(pages.shortcut(click(60, 0)), Some(Key(B::Filter)));
        assert!(controls(&pages, h - 1).contains(&Key(B::Filter)));
    }
}

#[test]
fn selected_row_keeps_left_marker_while_filter_or_help_is_open() {
    use crate::ui::{FilterAction, Pages, theme};
    use ratatui::style::Modifier;
    let data = snapshot(vec![row(1, 1), row(2, 2)]);
    let ctx = PageCtx::test(&data);
    let mut pages = Pages::default();
    let mut term = test_terminal(120, 24);
    pages.show(&mut term, &ctx);
    pages.handle(PageAction::Down, &ctx);
    let mut check = |pages: &mut Pages| {
        pages.show(&mut term, &ctx);
        let table = pages.processes.table;
        let y = table.y + 2;
        let buf = term.backend().buffer();
        assert_eq!(buf[(table.x + 2, y)].bg, theme::ROW_HIGHLIGHT);
        assert_eq!(buf[(table.x, y)].symbol(), "▎");
        assert_ne!(buf[(table.right() - 1, y)].symbol(), "│");
        for line in [y - 1, y] {
            assert!(!buf[(table.x, line)].modifier.contains(Modifier::UNDERLINED));
        }
    };
    check(&mut pages);
    pages.handle(PageAction::Filter(FilterAction::Begin), &ctx);
    check(&mut pages);
    pages.handle(PageAction::Filter(FilterAction::Cancel), &ctx);
    check(&mut pages);
    pages.toggle_help();
    check(&mut pages);
    pages.toggle_help();
    check(&mut pages);
}

#[test]
fn resource_shading_preserves_selection_and_missing_values() {
    use crate::{
        core::SystemInfo,
        ui::{Pages, theme},
    };
    let mut hot = row(1, 1);
    // Use single-width glyphs so the test backend records every cell.
    hot.name = "worker".into();
    hot.cpu_percent = Some(30.0);
    hot.memory_bytes = 1024 << 20;
    let mut idle = row(2, 2);
    idle.cpu_percent = Some(0.0);
    let mut data = snapshot(vec![hot, idle, row(3, 3)]);
    data.system.data = Some(Arc::new(SystemInfo {
        memory_total: 4096 << 20,
        ..Default::default()
    }));
    let mut pages = Pages::default();
    let mut term = test_terminal(120, 30);
    let ctx = PageCtx::test(&data);
    pages.show(&mut term, &ctx);
    let x = |key| {
        pages
            .processes
            .table_input
            .columns
            .iter()
            .find(|(_, c)| c.key == key)
            .unwrap()
            .0
            .x
    };
    let cpu = x(super::tree::Sort::Cpu);
    let mem = x(super::tree::Sort::Memory);
    let buf = term.backend().buffer();
    assert_eq!(buf[(cpu, 8)].bg, theme::CONTENT);
    for y in [6, 7] {
        assert_eq!(buf[(cpu - 1, y)].symbol(), "│");
        assert_eq!(buf[(mem - 1, y)].symbol(), "│");
        for x in cpu - 1..mem {
            assert_eq!(buf[(x, y)].bg, buf[(cpu, y)].bg);
        }
    }
    assert_eq!(buf[(20, 6)].symbol(), "▎");
    let backgrounds = |term: &TestTerminal| {
        (20..120)
            .map(|x| term.backend().buffer()[(x, 6)].bg)
            .collect::<Vec<_>>()
    };
    let selected = backgrounds(&term);
    for col in [cpu, mem] {
        assert_ne!(buf[(col, 6)].bg, theme::ROW_HIGHLIGHT);
        assert_ne!(buf[(col, 6)].bg, buf[(col, 7)].bg);
    }
    pages.handle(PageAction::End, &ctx);
    pages.show(&mut term, &ctx);
    let buf = term.backend().buffer();
    assert_eq!(buf[(cpu, 8)].bg, theme::ROW_HIGHLIGHT);
    assert!(
        selected
            .iter()
            .zip(backgrounds(&term))
            .all(|(a, b)| *a != b)
    );
    for col in [cpu, mem] {
        assert_ne!(buf[(col, 6)].bg, buf[(col, 7)].bg);
    }
    if !crossterm::style::Colored::ansi_color_disabled_memoized() {
        use crate::ui::testing::mouse;
        use crossterm::event::MouseEventKind::Moved;
        assert!(pages.mouse(mouse(Moved, cpu, 6)));
        pages.show(&mut term, &ctx);
        assert_eq!(backgrounds(&term), selected);
        pages.handle(PageAction::Home, &ctx);
        pages.show(&mut term, &ctx);
        assert_eq!(backgrounds(&term), selected);
        pages.clear_hover();
        pages.handle(PageAction::End, &ctx);
    }
    theme::configure("default", false);
    pages.show(&mut term, &ctx);
    theme::configure("default", true);
    let buf = term.backend().buffer();
    for col in [cpu, mem] {
        assert_eq!(buf[(col, 6)].bg, theme::CONTENT);
        assert_eq!(buf[(col, 8)].bg, theme::ROW_HIGHLIGHT);
    }
}

#[test]
fn group_navigation_keeps_viewport_and_marks_partial_rates_independently() {
    crate::i18n::select("zh-CN");
    let mut parent = app_row(10, 10, None, true, None, "u");
    let mut child = app_row(11, 11, Some(10), false, None, "u");
    parent.metrics.as_mut().unwrap().disk_bps = Some(1024);
    parent.metrics.as_mut().unwrap().network_bps = Some(2048);
    child.metrics.as_mut().unwrap().network_bps = Some(1024);
    let data = snapshot(vec![parent, child]);
    let mut page = ProcessPage::default();
    page.set_mode(crate::config::ProcessMode::Apps);
    page.on_snapshot(&data);
    page.handle(PageAction::Home);
    let screen = draw(&mut page, &data, 130, 22, None);
    assert!(
        screen.contains("磁盘") && screen.contains("网络"),
        "{screen}"
    );
    assert!(
        screen.contains("~1.0 KiB/s") && screen.contains("3.0 KiB/s"),
        "{screen}"
    );
    assert!(!screen.contains("~3.0 KiB/s"));
    let table = page.table;
    for action in [PageAction::Down, PageAction::Up, PageAction::Down] {
        page.handle(action);
        draw(&mut page, &data, 130, 22, None);
        assert_eq!(page.table, table);
    }
    assert!(!page.on_group());
    let narrow = draw(&mut page, &data, 55, 12, None);
    assert!(!narrow.contains("KiB/s"));
}

#[test]
fn app_network_scope_survives_folding_and_filtering() {
    use super::ProcessAction::Fold;
    for (child_rate, partial, expected) in [
        (None, false, "~0.0 B/s"),
        (Some(1024), true, "~1.0 KiB/s"),
        (Some(1024), false, "1.0 KiB/s"),
    ] {
        let mut parent = app_row(10, 10, None, true, None, "u");
        let mut child = app_row(11, 11, Some(10), false, None, "u");
        parent.metrics.as_mut().unwrap().network_bps = Some(0);
        let metrics = child.metrics.as_mut().unwrap();
        metrics.network_bps = child_rate;
        metrics.network_partial = partial;
        let data = snapshot(vec![parent, child]);
        let mut page = ProcessPage::default();
        page.set_mode(crate::config::ProcessMode::Apps);
        page.on_snapshot(&data);
        page.handle(PageAction::Home);
        page.handle(PageAction::Processes(Fold));
        assert_eq!(page.visible.len(), 1);
        let check = |page: &mut ProcessPage| {
            let text = draw(page, &data, 132, 22, None);
            assert!(text.contains(expected), "{text}");
            assert_eq!(text.contains('~'), expected.starts_with('~'));
            assert_eq!(
                page.rates.network,
                u128::from(child_rate.unwrap_or_default())
            );
        };
        check(&mut page);
        for action in filter_actions("pid=10") {
            page.handle(action);
        }
        assert_eq!(page.visible.len(), 2);
        check(&mut page);
    }
}

#[test]
fn rate_sort_keeps_missing_last_and_filter_uses_bytes_per_second() {
    use super::tree::Sort;
    let mut a = row(1, 1);
    let mut b = row(2, 2);
    a.metrics = Some(Box::new(crate::core::ProcessMetrics {
        disk_bps: Some(0),
        network_bps: Some(2048),
        ..Default::default()
    }));
    b.metrics = Some(Box::new(crate::core::ProcessMetrics {
        disk_bps: Some(4096),
        network_bps: Some(0),
        ..Default::default()
    }));
    let data = snapshot(vec![a, b, row(3, 3)]);
    let mut page = ProcessPage::default();
    page.on_snapshot(&data);
    let order = |page: &ProcessPage| page.visible.iter().map(|v| v.index).collect::<Vec<_>>();
    page.set_sort(Sort::Disk, false);
    assert_eq!(order(&page), [1, 0, 2]);
    page.set_sort(Sort::Network, false);
    assert_eq!(order(&page), [0, 1, 2]);
    page.set_sort(Sort::Network, true);
    assert_eq!(order(&page), [1, 0, 2]);
    for action in filter_actions("disk>=1KiB") {
        page.handle(action);
    }
    assert_eq!(order(&page), [1]);
}

#[test]
fn io_headers_use_physical_device_peaks_and_expire_independently() {
    use crate::core::{DiskInfo, DiskKind, DiskLayout, NetworkInfo};
    use std::time::Duration;
    let mut page = ProcessPage::default();
    let mut data = snapshot(vec![
        app_row(10, 10, None, true, None, "u"),
        app_row(11, 11, Some(10), false, None, "u"),
    ]);
    let disk = |kind, active_percent| DiskInfo {
        layout: DiskLayout {
            kind,
            ..Default::default()
        },
        active_percent: Some(active_percent),
        ..Default::default()
    };
    data.disks.state = SampleState::Ready;
    data.disks.data = Some(Arc::new(vec![
        disk(DiskKind::Device, 12.),
        disk(DiskKind::Partition, 99.),
        disk(DiskKind::Device, 65.),
        disk(DiskKind::Virtual, 98.),
    ]));
    data.networks.state = SampleState::Ready;
    data.networks.data = Some(Arc::new(
        [None, Some(23.5), Some(9.)]
            .map(|utilization| NetworkInfo {
                utilization,
                ..Default::default()
            })
            .into(),
    ));
    let header = |page: &mut ProcessPage, data: &Snapshot| {
        draw(page, data, 132, 22, None)
            .lines()
            .nth(4)
            .unwrap()
            .to_owned()
    };
    let expanded = header(&mut page, &data);
    page.set_mode(crate::config::ProcessMode::Apps);
    page.handle(PageAction::Home);
    page.handle(PageAction::Processes(super::ProcessAction::Fold));
    assert_eq!(page.visible.len(), 1);
    assert_eq!(expanded, header(&mut page, &data));
    for filter in ["", "missing"] {
        if !filter.is_empty() {
            for action in filter_actions(filter) {
                page.handle(action);
            }
        }
        let text = header(&mut page, &data);
        assert!(text.contains("65.0%") && text.contains("23.5%"), "{text}");
    }
    data.disks.interval = Duration::from_secs(1);
    data.disks.sampled_instant = Some(Instant::now() - Duration::from_secs(5));
    let text = header(&mut page, &data);
    assert!(!text.contains("65.0%") && text.contains("23.5%"));
    data.networks.state = SampleState::Failed(SourceError::Io);
    assert_eq!(header(&mut page, &data).matches('—').count(), 4);
}

#[test]
fn io_heatmap_keeps_the_unfiltered_denominator() {
    use super::tree::Sort;
    use crate::ui::theme::palette;
    let mut rows = vec![row(1, 1), row(2, 2), row(3, 3)];
    for (r, (disk, network)) in rows.iter_mut().zip([(90, 10), (10, 90)]) {
        r.metrics = Some(Box::new(crate::core::ProcessMetrics {
            disk_bps: Some(disk),
            network_bps: Some(network),
            ..Default::default()
        }));
    }
    let data = snapshot(rows);
    let mut page = ProcessPage::default();
    let check = |page: &mut ProcessPage| {
        let term = render_terminal(page, &data, 132, 22, None);
        let buf = term.backend().buffer();
        for (key, percent) in [(Sort::Disk, 10.), (Sort::Network, 90.)] {
            let (rect, _) = page
                .table_input
                .columns
                .iter()
                .find(|(_, c)| c.key == key)
                .unwrap();
            let y =
                page.table.y + 1 + page.visible.iter().position(|v| v.index == 1).unwrap() as u16;
            assert_eq!(
                Some(buf[(rect.x + 1, y)].bg),
                palette().resource(Some(percent)).bg
            );
        }
    };
    check(&mut page);
    for action in filter_actions("pid=2") {
        page.handle(action);
    }
    page.handle(PageAction::Header);
    check(&mut page);
}

#[test]
fn resource_columns_keep_their_order_and_width_at_breakpoints() {
    use super::tree::{Sort, columns};
    use ratatui::layout::Constraint::Length;
    for (width, count, user, cpu, memory) in [
        (63, 4, 0, 7, 11),
        (64, 5, 16, 7, 11),
        (78, 5, 16, 12, 15),
        (79, 5, 16, 12, 15),
        (80, 7, 8, 7, 11),
        (89, 7, 8, 7, 11),
        (90, 7, 16, 7, 11),
        (101, 7, 16, 7, 11),
        (102, 7, 16, 12, 15),
    ] {
        for desktop in [false, true] {
            let cols = columns(width, desktop);
            assert_eq!(cols.len(), count);
            let resource = if desktop && count >= 5 { 3 } else { 2 };
            assert_eq!(cols[resource].field, Sort::Cpu);
            assert_eq!(cols[resource].width, Length(if desktop { cpu } else { 7 }));
            assert_eq!(
                cols[resource + 1].width,
                Length(if desktop { memory } else { 11 })
            );
            if count >= 5 {
                let column = cols[if desktop { 2 } else { 4 }];
                assert_eq!(column.field, Sort::User);
                assert_eq!(column.width, Length(user));
            }
            if count == 7 {
                assert_eq!((cols[5].field, cols[6].field), (Sort::Disk, Sort::Network));
            }
        }
    }
}

#[test]
fn connection_table_matches_network_tracks_selection_and_freezes_on_reuse() {
    use super::ProcessAction::{Inspect, SectionNext, SectionPrevious};
    use crate::{
        core::{EndpointRow, Owner, Protocol},
        ui::{Pages, testing::mouse},
    };
    use PageAction::Processes;
    use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
    crate::i18n::select("en-US");
    let endpoint = |port| EndpointRow {
        protocol: Protocol::Tcp,
        local: ([127, 0, 0, 1], port).into(),
        remote: Some("[2001:db8:abcd:ffff::1]:65535".parse().unwrap()),
        tcp_state: Some("ESTABLISHED"),
        owner: Some(Owner {
            pid: 42,
            name: Some("demo".into()),
        }),
    };
    let mut data = snapshot(vec![row(42, 7)]);
    data.endpoints.state = SampleState::Ready;
    data.endpoints.data = Some(vec![endpoint(8081), endpoint(8080)].into());
    let mut page = ProcessPage::default();
    page.on_snapshot(&data);
    page.handle(Processes(Inspect));
    page.handle(Processes(SectionPrevious));
    let mut network = Pages::default();
    network.switch_to(Domain::Network);
    for width in [120, 65, 48, 26] {
        let mut term = test_terminal(width, 12);
        network.show(&mut term, &PageCtx::read_only(&data));
        let detail = render_terminal(&mut page, &data, width, 12, None);
        for y in 1..=3 {
            for x in 0..width {
                assert_eq!(
                    term.backend().buffer()[(x, y)].symbol(),
                    detail.backend().buffer()[(x, y + 1)].symbol(),
                    "{width} at {x},{y}"
                );
            }
        }
    }
    let copy = |p: &ProcessPage| p.inspector.as_ref().unwrap().copy().unwrap();
    assert_eq!(copy(&page), endpoint(8081).search_summary());
    let text = draw(&mut page, &data, 120, 12, None);
    assert!(text.contains("ESTABLISHED") && text.contains("demo") && text.contains("65535"));
    assert!(page.input().body(9, 2).is_some());
    assert!(page.mouse(mouse(Down(Left), 9, 2)));
    let sorted = draw(&mut page, &data, 120, 12, None);
    assert!(sorted.find("8080").unwrap() < sorted.find("8081").unwrap());
    assert_eq!(copy(&page), endpoint(8081).search_summary());
    page.handle(PageAction::Up);
    page.handle(PageAction::Up);
    assert_eq!(copy(&page), endpoint(8080).search_summary());
    page.handle(Processes(SectionNext));
    assert!(!page.inspection().1);
    page.handle(Processes(SectionPrevious));
    data.endpoints.data = Some(vec![endpoint(8080), endpoint(8081)].into());
    assert!(draw(&mut page, &data, 22, 5, None).contains("8080"));
    assert_eq!(copy(&page), endpoint(8080).search_summary());
    let mut reused = snapshot(vec![row(42, 8)]);
    reused.endpoints.state = SampleState::Ready;
    reused.endpoints.data = Some(vec![endpoint(9999)].into());
    let frozen = draw(&mut page, &reused, 120, 12, None);
    assert!(frozen.contains("8080") && !frozen.contains("9999"));
    assert_eq!(page.inspection(), (None, false));
    assert_eq!(copy(&page), endpoint(8080).search_summary());
}

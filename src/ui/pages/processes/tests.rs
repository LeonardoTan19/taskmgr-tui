use std::{sync::Arc, time::Instant};

use ratatui::{Terminal, backend::TestBackend};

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
) -> Terminal<TestBackend> {
    page.on_snapshot(snapshot);
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|frame| {
        page.draw(
            frame,
            &PageCtx {
                snapshot,
                readonly: confirm.is_none(),
                message: None,
                confirm: confirm.map(|r| crate::ui::Dialog::Process(r, None)),
                recording: None,
                termination: "请求终止",
            },
        );
    })
    .unwrap();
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
}

#[test]
fn scrolls_by_the_visible_height_and_fits_after_resize() {
    crate::i18n::select("zh-CN");
    let mut page = ProcessPage::default();
    let data = snapshot((11..50).map(|pid| row(pid, 1)).collect());
    draw(&mut page, &data, 80, 10, None);
    page.handle(PageAction::PageDown);
    assert_eq!(page.selected(&data).unwrap().key.pid, 18);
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
    let mut page = ProcessPage::default();
    let data = snapshot(vec![row(2, 3)]);
    let mut target = row(u32::MAX, 2);
    target.name = "示例\n名称\x1b[1m".into();
    let popup = draw(&mut page, &data, 22, 5, Some(&target));
    assert!(page.confirm_visible());
    assert!(popup.contains("4294967295"));
    assert!(popup.contains("y 确认"));
    assert!(!popup.contains('\x1b'));
    draw(&mut page, &data, 8, 2, Some(&target));
    assert!(!page.confirm_visible());
}

#[test]
fn stale_data_keeps_metrics_and_error() {
    crate::i18n::select("zh-CN");
    let mut page = ProcessPage::default();
    let mut data = snapshot(vec![row(100, 2)]);
    data.processes.state = SampleState::Failed(SourceError::Denied);
    let text = draw(&mut page, &data, 80, 12, None);
    for needle in ["权限不足", "上次更新", "2.0 MiB", "—", "进程-100"] {
        assert!(text.contains(needle), "missing {needle} in {text}");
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
    assert!(text.lines().last().unwrap().contains("i 完整详情"));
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
    use super::super::page::FilterAction;
    for a in [
        FilterAction::Begin,
        FilterAction::Input('2'),
        FilterAction::Apply,
    ] {
        page.handle(PageAction::Filter(a))
    }
    page.handle(PageAction::Processes(Detail));
    assert_eq!(order(&page), [(0, 0), (1, 1)]);
    assert_eq!(page.selected(&data).unwrap().key.pid, 20);
    let detail = draw(&mut page, &data, 80, 12, None);
    assert!(detail.contains("PPID"));
    assert!(!detail.contains("Unix"), "{detail}");
    page.handle(PageAction::Processes(Descendants));
    assert_eq!(order(&page), [(0, 0), (1, 1), (3, 2)]);
    page.handle(PageAction::Processes(Clear));
    assert_eq!(page.visible.len(), 1);
    Arc::make_mut(data.processes.data.as_mut().unwrap())[0] = row(10, 99);
    page.on_snapshot(&data);
    assert_eq!(page.visible.len(), 4);
    assert!(page.selected(&data).is_none());
}

#[test]
fn fold_all_toggles_every_branch_in_tree_view() {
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
    use super::super::page::FilterAction;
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
    for action in [
        FilterAction::Begin,
        FilterAction::Input('a'),
        FilterAction::Apply,
    ] {
        page.handle(PageAction::Filter(action));
    }
    assert_eq!(order(&page), [1]);
    assert!(!draw(&mut page, &data, 55, 12, None).contains("Alice"));
    page.handle(PageAction::Processes(Detail));
    let narrow = draw(&mut page, &data, 55, 12, None);
    assert!(
        narrow.contains("用户 Alice") && narrow.contains("仅供查看"),
        "{narrow}"
    );
}

#[test]
fn flat_view_builds_tree_only_for_subtree_actions_and_invalidates_on_change() {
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
    page.handle(PageAction::Processes(Detail));
    assert!(!page.detail);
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

#[test]
fn mouse_sorts_actual_columns_and_preserves_instance() {
    use crate::ui::pages::tests::mouse;
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    let mut a = row(10, 100);
    a.cpu_percent = Some(1.);
    let mut b = row(20, 200);
    b.cpu_percent = Some(9.);
    let data = snapshot(vec![a, b]);
    let mut page = ProcessPage::default();
    for width in [32, 46, 80] {
        let term = render_terminal(&mut page, &data, width, 12, None);
        let x = (0..width)
            .find(|&x| term.backend().buffer()[(x, 1)].symbol() == "C")
            .unwrap();
        page.mouse(mouse(Down(Left), 3, 2));
        assert!(page.mouse(mouse(Down(Left), x, 1)));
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
    use crate::ui::pages::tests::mouse;
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    let mut rows = (1..=40).map(|pid| row(pid, pid as u64)).collect::<Vec<_>>();
    rows[39].parent = Some(39);
    let data = snapshot(rows);
    let mut page = ProcessPage::default();
    page.set_mode(crate::config::ProcessMode::Tree);
    draw(&mut page, &data, 80, 10, None);
    page.mouse(mouse(Down(Left), 79, 2));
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
fn filtered_clicks_cannot_pass_through_confirmation_or_select_hidden_processes() {
    use crate::ui::{Dialog, FilterAction, Pages, pages::tests::mouse};
    use crossterm::event::{
        MouseButton::Left,
        MouseEventKind::{Down, Moved},
    };
    let data = snapshot(vec![row(1, 1), row(2, 2), row(11, 3)]);
    let mut pages = Pages::default();
    let mut ctx = PageCtx {
        snapshot: &data,
        readonly: false,
        message: None,
        confirm: None,
        recording: None,
        termination: "kill",
    };
    let mut term = Terminal::new(TestBackend::new(90, 12)).unwrap();
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert!(pages.mouse(mouse(Moved, 3, 1)));
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert!(
        term.backend().buffer()[(3, 1)]
            .modifier
            .intersects(ratatui::style::Modifier::REVERSED)
            || term.backend().buffer()[(3, 1)].bg == crate::ui::theme::palette().hover
    );
    assert!(!pages.mouse(mouse(Moved, 4, 1)));
    assert!(pages.mouse(mouse(Moved, 4, 5)));
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert!(pages.hovered.is_none());
    for edit in [
        FilterAction::Begin,
        FilterAction::Input('1'),
        FilterAction::Apply,
    ] {
        pages.handle(PageAction::Filter(edit), &ctx);
    }
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert!(pages.mouse(mouse(Down(Left), 12, 3)));
    let target = pages.processes.selected(&data).unwrap();
    assert_eq!(target.key.pid, 11);
    ctx.confirm = Some(Dialog::Process(target, None));
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert!(!pages.mouse(mouse(Moved, 12, 2)));
    assert!(!pages.mouse(mouse(Moved, 14, 0)));
    let (x, y) = (0..12)
        .flat_map(|y| (0..90).map(move |x| (x, y)))
        .find(|&(x, y)| pages.shortcut(mouse(Down(Left), x, y)) == Some(crate::ui::Control::Accept))
        .unwrap();
    assert!(pages.mouse(mouse(Moved, x, y)));
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert!(pages.confirm_visible());
    assert!(!pages.mouse(mouse(Down(Left), 12, 2)));
    assert!(!pages.mouse(mouse(Down(Left), 14, 0)));
    assert_eq!(pages.processes.selected(&data).unwrap().key.pid, 11);
}

#[test]
fn network_round_trips_restore_both_pages_after_refresh() {
    use crate::core::{EndpointRow, Owner, Protocol};
    use crate::ui::{FilterAction, Pages, ProcessAction, Tab};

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
    let ctx = PageCtx {
        snapshot: &data,
        readonly: true,
        confirm: None,
        recording: None,
        termination: "",
        message: None,
    };
    let mut pages = Pages::default();
    let mut term = Terminal::new(TestBackend::new(100, 14)).unwrap();
    let mut show = |pages: &mut Pages, ctx: &PageCtx<'_>| {
        term.draw(|frame| pages.draw(frame, ctx)).unwrap();
    };
    let filter = |pages: &mut Pages, text: &str| {
        for edit in std::iter::once(FilterAction::Begin)
            .chain(text.chars().map(FilterAction::Input))
            .chain([FilterAction::Apply])
        {
            pages.handle(PageAction::Filter(edit), &ctx);
        }
    };
    show(&mut pages, &ctx);
    filter(&mut pages, "进程");
    pages.handle(PageAction::Down, &ctx);
    pages.handle(PageAction::Processes(ProcessAction::Detail), &ctx);
    assert_eq!(pages.processes.selected(&data).unwrap().key.pid, 8);
    pages.switch_to(Tab::Network);
    show(&mut pages, &ctx);
    filter(&mut pages, "LISTEN");
    pages.handle(PageAction::End, &ctx);
    assert!(matches!(
        pages.handle(PageAction::Related, &ctx),
        Some(crate::ui::PageIntent::Notice(_))
    ));
    assert_eq!(pages.active, Tab::Network);
    pages.handle(PageAction::Up, &ctx);
    pages.handle(PageAction::Related, &ctx);
    assert_eq!(pages.active, Tab::Processes);
    show(
        &mut pages,
        &PageCtx {
            snapshot: &Snapshot::default(),
            confirm: None,
            ..ctx
        },
    );
    show(&mut pages, &ctx);
    assert!(pages.processes.detail);
    assert_eq!(pages.processes.selected(&data).unwrap().key.pid, 7);
    assert_eq!(pages.processes.visible.len(), 1);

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
    let next = PageCtx {
        snapshot: &refreshed,
        confirm: None,
        ..ctx
    };
    pages.handle(PageAction::Processes(ProcessAction::Clear), &ctx);
    let pending = PageCtx {
        snapshot: &Snapshot::default(),
        confirm: None,
        ..ctx
    };
    show(&mut pages, &pending);
    show(&mut pages, &next);
    assert_eq!(pages.active, Tab::Network);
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
    pages.switch_to(Tab::Processes);
    show(&mut pages, &next);
    pages.handle(PageAction::Related, &next);
    show(&mut pages, &next);
    assert_eq!(pages.active, Tab::Network);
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
    show(&mut pages, &pending);
    show(&mut pages, &next);
    assert_eq!(pages.active, Tab::Processes);
    assert_eq!(pages.processes.view.filter.text(), "进程");
    assert_eq!(pages.processes.selected(&refreshed).unwrap().key.pid, 8);
    assert!(pages.processes.detail);
    assert_eq!(pages.network.list.filter.text(), "LISTEN");

    pages.handle(PageAction::Related, &next);
    show(&mut pages, &next);
    assert!(!pages.route(crate::ui::Route::Forward));
    assert!(pages.route(crate::ui::Route::Back));
    assert_eq!(pages.active, Tab::Processes);
    assert_eq!(pages.network.list.filter.text(), "LISTEN");
    assert!(pages.route(crate::ui::Route::Back));
    assert_eq!(pages.active, Tab::Network);
    assert!(pages.route(crate::ui::Route::Forward));
    assert_eq!(pages.active, Tab::Processes);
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
    page.handle(Processes(Detail));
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
    page.handle(Processes(Right));
    assert!(draw(&mut page, &data, 80, 15, None).contains("1.0 KiB/s"));
    page.handle(Processes(Left));
    assert!(!draw(&mut page, &data, 90, 19, None).contains("secret"));
    page.handle(Processes(Clear));
    assert!(page.detail && !page.inspecting());
    assert_eq!(page.selected(&data).unwrap().instance, Some(77));
}

#[test]
fn inspector_pauses_recovers_and_freezes_on_same_second_reuse() {
    use super::ProcessAction::*;
    use PageAction::Processes;
    let first = snapshot(vec![row(42, 100)]);
    let mut page = ProcessPage::default();
    page.on_snapshot(&first);
    page.handle(Processes(Inspect));
    page.handle(Processes(Right));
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
}

#[test]
fn inspector_keeps_last_connections_after_exit() {
    use super::ProcessAction::*;
    use PageAction::Processes;
    let mut data = snapshot(vec![row(42, 1)]);
    let mut page = ProcessPage::default();
    page.on_snapshot(&data);
    page.handle(Processes(Inspect));
    assert!(!page.inspection().1);
    page.handle(Processes(Left));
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

#[test]
fn inspector_buttons_follow_rendered_labels_and_resize() {
    use crate::{
        config::keys::Binding as B,
        ui::{Control::Key, pages::tests::mouse},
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
    use crate::collect::traffic::Traffic;
    use PageAction::Processes;
    crate::i18n::select("en-US");
    let mut data = snapshot(vec![row(9, 77)]);
    let mut page = ProcessPage::default();
    page.on_snapshot(&data);
    page.handle(Processes(Inspect));
    page.handle(Processes(Right));
    let target = page.inspection().0.unwrap();
    let start = Instant::now();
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
    let read = show(2, 77, Ok(Some([1024, 2048])));
    assert!(read.contains("TCP receive  1.0 KiB/s") && read.contains("TCP send  2.0 KiB/s"));
    assert!(show(3, 78, Ok(Some([8192, 1024]))).contains("TCP receive  1.0 KiB/s"));
    assert!(show(4, 77, Ok(Some([2048, 4096]))).contains("TCP receive  2.0 KiB/s"));
    let failed = show(5, 77, Err(SourceError::Denied));
    assert!(failed.contains("TCP receive  —") && failed.contains(&SourceError::Denied.to_string()));
}

#[test]
fn stale_warning_releases_its_row_on_recovery_and_readonly_help_hides_kill() {
    use crate::config::keys::Binding as B;
    use std::time::Duration;
    crate::i18n::select("en-US");
    let mut page = ProcessPage::default();
    let mut data = snapshot((1..=30).map(|pid| row(pid, 1)).collect());
    data.processes.interval = Duration::from_secs(1);
    data.processes.sampled_instant = Some(Instant::now() - Duration::from_secs(5));
    let stale = draw(&mut page, &data, 80, 24, None);
    assert!(stale.contains("Stale data"));
    assert_eq!(page.table.height, 21);
    assert!(
        !page
            .menu()
            .iter()
            .any(|(b, _)| matches!(b, B::Kill | B::KillTree))
    );
    data.processes.sampled_instant = Some(Instant::now());
    let live = draw(&mut page, &data, 80, 24, None);
    assert!(!live.contains("Stale data"));
    assert_eq!(page.table.height, 22);
}

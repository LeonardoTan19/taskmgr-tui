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
                termination: "请求终止",
            },
        );
    })
    .unwrap();
    term.backend().to_string()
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
    let mut page = ProcessPage::default();
    let data = snapshot((11..50).map(|pid| row(pid, 1)).collect());
    draw(&mut page, &data, 80, 10, None);
    page.handle(PageAction::PageDown);
    assert_eq!(page.selected(&data).unwrap().key.pid, 17);
    page.handle(PageAction::End);
    let narrow = draw(&mut page, &data, 22, 5, None);
    assert!(narrow.contains("49"));
    assert!(narrow.contains("只读"));
    assert!(!narrow.contains("结束"));
    assert_eq!(page.selected(&data).unwrap().key.pid, 49);
}

#[test]
fn dialog_shows_frozen_instance_and_resists_untrusted_names() {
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
    let mut page = ProcessPage::default();
    let mut data = snapshot(vec![row(100, 2)]);
    data.processes.state = SampleState::Failed(SourceError::Denied);
    let text = draw(&mut page, &data, 80, 12, None);
    for needle in ["权限不足", "上次更新", "2.0 MiB", "—", "进程-100"] {
        assert!(text.contains(needle), "missing {needle} in {text}");
    }
}

#[test]
fn status_bar_summarizes_the_selected_process() {
    let mut page = ProcessPage::default();
    let mut selected = row(2, 1);
    selected.cpu_percent = Some(12.5);
    let data = snapshot(vec![row(1, 9), selected]);
    page.on_snapshot(&data);
    page.handle(PageAction::Down);
    let text = draw(&mut page, &data, 120, 12, None);
    let status = text.lines().nth(10).unwrap();
    assert!(
        status.contains("进程-2  PID 2  CPU 12.5%  内存 2.0 MiB"),
        "{status}"
    );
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
    for action in [Header, Right, Sort, Clear] {
        page.handle(PageAction::Processes(action));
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
    use super::ProcessAction::{Right, Sort};
    let mut a = row(2, 1);
    a.cpu_percent = Some(10.);
    let mut b = row(3, 1);
    b.cpu_percent = Some(80.);
    let data = snapshot(vec![a, b, row(4, 1)]);
    let mut page = ProcessPage::default();
    let initial = draw(&mut page, &data, 90, 12, None);
    assert!(!initial.contains("排序"));
    assert!(initial.contains("切换进程树"));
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
    page.handle(PageAction::Processes(Sort));
    let toggled = draw(&mut page, &data, 90, 12, None);
    assert!(
        toggled
            .lines()
            .nth(10)
            .unwrap_or_default()
            .contains("按名称逆序排序"),
        "{toggled}"
    );
    let key = |page: &mut ProcessPage, k| page.handle(PageAction::Processes(k));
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
    assert_eq!(page.header, Some(1));
    key(&mut page, Sort);
    key(&mut page, Sort);
    page.handle(PageAction::Down);
    assert_eq!(page.selected(&data).unwrap().key.pid, 4);
}

#[test]
fn user_column_sorts_filters_and_survives_in_narrow_details() {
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
    for action in [Header, Right, Right, Right, Sort] {
        page.handle(PageAction::Processes(action));
    }
    let order = |page: &ProcessPage| page.visible.iter().map(|v| v.index).collect::<Vec<_>>();
    assert_eq!(order(&page), [1, 0, 2]);
    page.handle(PageAction::Processes(Sort));
    assert_eq!(order(&page), [0, 1, 2]);
    page.handle(PageAction::Processes(Clear));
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
        view.filter.query = query.into();
        let visible = view.flatten(&rows, &tree);
        assert_eq!(visible.len(), 1, "{query}");
        assert_eq!(visible[0].index, index, "{query}");
    }
}

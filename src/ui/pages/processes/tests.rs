use std::{sync::Arc, time::Instant};

use ratatui::{Terminal, backend::TestBackend};

use super::ProcessPage;
use crate::{
    collect::{SampleState, Snapshot},
    core::{ProcessKey, ProcessRow, ProcessTarget, SourceError},
    ui::{PageAction, PageCtx},
};

fn row(pid: u32, instance: u64) -> ProcessRow {
    let key = ProcessKey {
        pid,
        start_time: 42,
    };
    ProcessRow {
        key,
        target: Some(ProcessTarget { key, instance }),
        name: format!("进程-{pid}"),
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
                confirm,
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
    let next = snapshot(vec![row(3, 2), row(2, 1)]);
    page.on_snapshot(&next);
    assert_eq!(page.selected(&next).unwrap().key.pid, 3);
    let recycled = snapshot(vec![row(3, 4), row(2, 1)]);
    page.on_snapshot(&recycled);
    assert!(page.selected(&recycled).is_none());
    page.handle(PageAction::Down);
    assert_eq!(
        page.selected(&recycled).unwrap().target.unwrap().instance,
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

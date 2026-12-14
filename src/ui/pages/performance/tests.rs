use super::*;
use crate::{
    collect::Snapshot,
    core::{DiskInfo, SourceError, SystemInfo},
};
use ratatui::{Terminal, backend::TestBackend};
use std::{sync::Arc, time::Duration};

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
                    termination: "",
                },
            )
        })
        .unwrap();
    terminal.backend().to_string()
}
#[test]
fn handles_empty_failed_and_tiny_views() {
    let mut s = Snapshot::default();
    let mut page = PerformancePage::default();
    assert!(render(&mut page, &s, 100, 24).contains("CPU"));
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
    s.system.history = vec![(now - Duration::from_secs(7), a), (now, b)].into();
    let ctx = PageCtx {
        snapshot: &s,
        readonly: true,
        message: None,
        confirm: None,
        termination: "",
    };
    let all = metrics(&ctx, 0);
    assert_eq!(
        all[0].series[0].values,
        vec![(now - Duration::from_secs(7), 20.)]
    );
    assert!(all[1].series[0].values.is_empty());
    assert!(all[0].detail.contains('—'));
    let all = metrics(&ctx, 1);
    assert_eq!(all[1].series[0].values.len(), 2);
}
#[test]
fn disk_rates_and_swap_fit_summary() {
    let mut s = Snapshot::default();
    s.system.data = Some(Arc::new(SystemInfo {
        swap_used: 1024,
        ..Default::default()
    }));
    s.disks.data = Some(Arc::new(vec![DiskInfo {
        name: "盘".into(),
        read_bps: Some(2048),
        ..Default::default()
    }]));
    let mut page = PerformancePage {
        selected: 1,
        ..Default::default()
    };
    assert!(render(&mut page, &s, 100, 24).contains("交换区"));
    page.selected = 2;
    assert!(render(&mut page, &s, 100, 24).contains("2.0 KiB/s"));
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
    page.handle(PageAction::PageDown);
    assert_eq!(page.selected, 257);
    page.handle(PageAction::PageUp);
    assert_eq!(page.selected, 0);
}

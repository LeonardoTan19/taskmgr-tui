use super::*;
#[test]
fn filter_editor_owns_the_entire_status_line() {
    use crate::{collect::Snapshot, ui::FilterAction};
    use ratatui::{Terminal, backend::TestBackend};
    crate::i18n::select("en-US");
    let mut snapshot = Snapshot::default();
    snapshot.processes.data = Some(Vec::new().into());
    let ctx = PageCtx {
        snapshot: &snapshot,
        readonly: false,
        confirm: None,
        termination: "",
        message: Some("accounts-daemon.service  Accounts Service"),
    };
    let mut pages = Pages::default();
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    for tab in [Tab::Processes, Tab::Services, Tab::Startup, Tab::Sessions] {
        pages.active = tab;
        let mut status = |pages: &mut Pages| {
            terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
            let buf = terminal.backend().buffer();
            (0..80)
                .map(|x| buf[(x, 10)].symbol())
                .collect::<String>()
                .trim()
                .to_owned()
        };
        assert_eq!(status(&mut pages), ctx.message.unwrap());
        for (action, expected) in [
            (FilterAction::Begin, "Filter ▏"),
            (FilterAction::Input('a'), "Filter a▏"),
            (FilterAction::Erase, "Filter ▏"),
            (FilterAction::Cancel, ctx.message.unwrap()),
        ] {
            pages.handle(PageAction::Filter(action), &ctx);
            assert_eq!(status(&mut pages), expected, "{tab:?}");
        }
    }
}

#[test]
fn all_tabs_share_status_style_and_report_stale_samples() {
    use crate::{
        collect::{SampleState, Snapshot},
        core::SourceError,
    };
    use ratatui::{Terminal, backend::TestBackend, style::Color};
    use std::time::Instant;
    fn set_state<T, H>(domain: &mut crate::collect::DomainView<T, H>, state: SampleState) {
        domain.state = state;
        domain.sampled_instant = Some(Instant::now());
    }
    let mut pages = Pages::default();
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    for (locale, reason, age) in [
        ("en-US", "Permission denied", "Updated"),
        ("zh-CN", "权限不足", "上次更新"),
    ] {
        crate::i18n::select(locale);
        for state in [SampleState::Ready, SampleState::Failed(SourceError::Denied)] {
            for tab in Tab::ORDER {
                // Leave every other domain pending so a wrong source is observable.
                let mut snapshot = Snapshot::default();
                match tab {
                    Tab::Processes => set_state(&mut snapshot.processes, state),
                    Tab::Performance => set_state(&mut snapshot.system, state),
                    Tab::Services => set_state(&mut snapshot.services, state),
                    Tab::Startup => set_state(&mut snapshot.startup, state),
                    Tab::Sessions => set_state(&mut snapshot.sessions, state),
                }
                pages.active = tab;
                for message in [None, Some("done\nnow")] {
                    let ctx = PageCtx {
                        snapshot: &snapshot,
                        readonly: false,
                        confirm: None,
                        termination: "",
                        message,
                    };
                    terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
                    let buf = terminal.backend().buffer();
                    let first = &buf[(0, 10)];
                    assert_eq!(
                        (first.fg, first.bg),
                        (Color::Yellow, Color::Reset),
                        "{tab:?}"
                    );
                    // Wide glyphs cover the next cell, which can still hold old text.
                    let mut text = String::new();
                    let mut x = 0;
                    while x < 80 {
                        let symbol = buf[(x, 10)].symbol();
                        text.push_str(symbol);
                        x += ratatui::text::Span::raw(symbol).width().max(1) as u16;
                    }
                    assert!(!text.starts_with(' '), "{tab:?}");
                    if message.is_some() {
                        assert_eq!(text.trim_end(), "done�now");
                    } else if state != SampleState::Ready {
                        assert!(
                            text.contains(reason) && text.contains(age),
                            "{tab:?} {text}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn list_pages_keep_independent_filters_and_selections() {
    use crate::{
        collect::{SampleState, Snapshot},
        core::Entry,
        ui::FilterAction,
    };
    use ratatui::{Terminal, backend::TestBackend};
    crate::i18n::select("en-US");
    let mut snapshot = Snapshot::default();
    for view in [
        &mut snapshot.services,
        &mut snapshot.startup,
        &mut snapshot.sessions,
    ] {
        view.state = SampleState::Ready;
        view.data = Some(
            ["alpha", "beta", "gamma"]
                .map(|name| Entry {
                    name: name.into(),
                    status: "idle".into(),
                    detail: "detail".into(),
                    change: None,
                })
                .to_vec()
                .into(),
        );
    }
    let ctx = PageCtx {
        snapshot: &snapshot,
        readonly: false,
        message: None,
        confirm: None,
        termination: "",
    };
    let mut pages = Pages::default();
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    let mut show = |pages: &mut Pages, tab| {
        pages.active = tab;
        terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
        let buf = terminal.backend().buffer();
        (0..80).map(|x| buf[(x, 10)].symbol()).collect::<String>()
    };
    show(&mut pages, Tab::Services);
    pages.handle(PageAction::Down, &ctx);
    show(&mut pages, Tab::Startup);
    for action in [
        FilterAction::Begin,
        FilterAction::Input('g'),
        FilterAction::Apply,
    ] {
        pages.handle(PageAction::Filter(action), &ctx);
    }
    assert!(show(&mut pages, Tab::Sessions).starts_with("alpha"));
    pages.handle(PageAction::End, &ctx);
    assert!(show(&mut pages, Tab::Services).starts_with("beta"));
    assert!(show(&mut pages, Tab::Startup).contains("Filter g"));
    assert!(show(&mut pages, Tab::Sessions).starts_with("gamma"));
}

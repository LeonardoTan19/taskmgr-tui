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
        recording: None,
        termination: "",
        message: Some("accounts-daemon.service  Accounts Service"),
    };
    let mut pages = Pages::default();
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    for tab in [
        Tab::Processes,
        Tab::Services,
        Tab::Startup,
        Tab::Sessions,
        Tab::Network,
    ] {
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
                    Tab::Network => set_state(&mut snapshot.endpoints, state),
                    Tab::Sessions => set_state(&mut snapshot.sessions, state),
                }
                pages.active = tab;
                for message in [None, Some("done\nnow")] {
                    let ctx = PageCtx {
                        snapshot: &snapshot,
                        readonly: false,
                        confirm: None,
                        recording: None,
                        termination: "",
                        message,
                    };
                    terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
                    if state != SampleState::Ready {
                        assert!(pages.status_age(&snapshot).is_some(), "{tab:?}");
                    }
                    let buf = terminal.backend().buffer();
                    let first = &buf[(0, 10)];
                    if state == SampleState::Ready && message.is_none() {
                        continue;
                    }
                    assert_eq!(
                        (first.fg, first.bg),
                        (
                            if state == SampleState::Ready {
                                Color::Gray
                            } else {
                                Color::LightRed
                            },
                            Color::Reset
                        ),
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
                        assert!(text.trim_end().ends_with("done�now"));
                    }
                    if state != SampleState::Ready {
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
        recording: None,
        termination: "",
    };
    let mut pages = Pages::default();
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    let mut show = |pages: &mut Pages, tab| {
        pages.active = tab;
        terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
        let buf = terminal.backend().buffer();
        let y = if tab == Tab::Startup {
            10
        } else {
            (2..11).find(|&y| buf[(0, y)].symbol() == "›").unwrap()
        };
        (if tab == Tab::Startup { 0 } else { 2 }..80)
            .map(|x| buf[(x, y)].symbol())
            .collect::<String>()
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

use crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind};

pub(super) fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    }
}

#[test]
fn hover_respects_help_and_clears_on_keyboard_navigation() {
    use crate::collect::Snapshot;
    use ratatui::{Terminal, backend::TestBackend};
    let ctx = PageCtx {
        snapshot: &Snapshot::default(),
        readonly: false,
        confirm: None,
        recording: None,
        termination: "",
        message: None,
    };
    let mut pages = Pages::default();
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    let original = term.backend().buffer()[(1, 23)].clone();
    assert!(pages.mouse(mouse(MouseEventKind::Moved, 1, 23)));
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert_ne!(term.backend().buffer()[(1, 23)].style(), original.style());
    pages.clear_hover();
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert_eq!(term.backend().buffer()[(1, 23)], original);
    pages.toggle_help();
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert!(!pages.mouse(mouse(MouseEventKind::Moved, 1, 23)));
    assert!(!pages.mouse(mouse(MouseEventKind::Moved, 1, 0)));
    assert!(pages.mouse(mouse(MouseEventKind::Moved, 20, 11)));
}

#[test]
fn tab_clicks_follow_display_width_and_modal_focus() {
    use crate::{collect::Snapshot, ui::FilterAction};
    use MouseEventKind::*;
    use ratatui::{Terminal, backend::TestBackend};
    let mut data = Snapshot::default();
    data.processes.data = Some(Vec::new().into());
    let ctx = PageCtx {
        snapshot: &data,
        readonly: true,
        confirm: None,
        recording: None,
        termination: "",
        message: None,
    };
    for (language, width, x) in [("en-US", 100, 13), ("zh-CN", 22, 5)] {
        crate::i18n::select(language);
        let mut pages = Pages::default();
        let mut term = Terminal::new(TestBackend::new(width, 12)).unwrap();
        let click = mouse(Down(Left), x, 0);
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        pages.handle(PageAction::Filter(FilterAction::Begin), &ctx);
        assert!(!pages.mouse(click));
        pages.handle(PageAction::Filter(FilterAction::Cancel), &ctx);
        assert!(pages.mouse(click));
        assert_eq!(pages.active, Tab::Performance);
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert!(pages.mouse(mouse(Moved, 1, 0)));
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert_eq!(pages.active, Tab::Performance);
        assert!(!pages.mouse(mouse(Moved, 2, 0)));
        assert!(pages.mouse(mouse(Down(Left), 1, 0)));
        let mut tiny = Terminal::new(TestBackend::new(16, 4)).unwrap();
        tiny.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert!(!pages.mouse(click));
        assert_eq!(pages.active, Tab::Processes);
    }
}

#[test]
fn entry_mouse_uses_scrolled_rows_without_toggling() {
    use crate::{
        collect::{SampleState, Snapshot},
        core::Entry,
    };
    use MouseEventKind::*;
    use ratatui::{Terminal, backend::TestBackend};
    let mut data = Snapshot::default();
    for domain in [&mut data.services, &mut data.startup, &mut data.sessions] {
        domain.state = SampleState::Ready;
        domain.data = Some(
            (0..30)
                .map(|i| Entry {
                    name: format!("item-{i:02}"),
                    detail: String::new(),
                    status: "idle".into(),
                    change: None,
                })
                .collect::<Vec<_>>()
                .into(),
        );
    }
    let ctx = PageCtx {
        snapshot: &data,
        readonly: false,
        confirm: None,
        recording: None,
        termination: "",
        message: None,
    };
    let mut term = Terminal::new(TestBackend::new(80, 10)).unwrap();
    for tab in [Tab::Services, Tab::Startup, Tab::Sessions] {
        let mut pages = Pages {
            active: tab,
            ..Default::default()
        };
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert_eq!(term.backend().buffer()[(79, 2)].symbol(), "█");
        let original = term.backend().buffer().clone();
        assert!(pages.mouse(mouse(Moved, 5, 3)));
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        let buf = term.backend().buffer();
        assert_ne!(buf[(0, 3)].style(), original[(0, 3)].style());
        assert_ne!(buf[(78, 3)].style(), original[(78, 3)].style());
        assert_eq!(buf[(79, 3)], original[(79, 3)]);
        assert_eq!(buf[(0, 2)], original[(0, 2)]);
        assert!(!pages.mouse(mouse(Moved, 70, 3)));
        assert!(pages.mouse(mouse(Moved, 79, 3)));
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert_ne!(
            term.backend().buffer()[(79, 2)].style(),
            original[(79, 2)].style()
        );
        assert!(pages.mouse(mouse(Moved, 1, 1)));
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert_eq!(term.backend().buffer(), &original);
        assert!(pages.mouse(mouse(ScrollDown, 5, 3)));
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert!(pages.mouse(mouse(Down(Left), 10, 4)));
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        let buf = term.backend().buffer();
        assert_eq!(buf[(0, 4)].symbol(), "›");
        let name = (2..9).map(|x| buf[(x, 4)].symbol()).collect::<String>();
        assert_eq!(name, "item-05");
        assert!(pages.mouse(mouse(Down(Left), 79, 8)));
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert_eq!(term.backend().buffer()[(79, 8)].symbol(), "█");
        assert!(!pages.mouse(mouse(Down(Left), 20, 9)));
    }
}

#[test]
fn footer_routes_visible_actions_and_isolates_filter_controls() {
    use crate::{collect::Snapshot, config::keys::Binding as B, ui::FilterAction};
    use ratatui::{Terminal, backend::TestBackend};
    let mut data = Snapshot::default();
    data.processes.data = Some(Vec::new().into());
    let ctx = PageCtx {
        snapshot: &data,
        readonly: false,
        confirm: None,
        recording: None,
        termination: "",
        message: None,
    };
    let mut pages = Pages::default();
    let mut term = Terminal::new(TestBackend::new(220, 12)).unwrap();
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    let click = |x| mouse(MouseEventKind::Down(Left), x, 11);
    let actions: Vec<_> = (0..220).filter_map(|x| pages.shortcut(click(x))).collect();
    for key in [B::Filter, B::Tree, B::Help, B::Quit] {
        assert!(actions.contains(&crate::ui::Control::Key(key)), "{key:?}");
    }
    for key in [B::Record, B::Reload, B::Settings, B::Detail, B::Kill] {
        assert!(!actions.contains(&crate::ui::Control::Key(key)));
    }
    pages.handle(PageAction::Filter(FilterAction::Begin), &ctx);
    assert!(pages.shortcut(click(1)).is_none());
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    let controls: Vec<_> = (0..220).filter_map(|x| pages.shortcut(click(x))).collect();
    use crate::ui::Control::*;
    assert!(controls.contains(&Accept) && controls.contains(&Cancel));
    assert!(!controls.iter().any(|c| matches!(c, Key(_))));
    pages.handle(PageAction::Filter(FilterAction::Cancel), &ctx);
    term.draw(|f| {
        pages.draw(
            f,
            &PageCtx {
                readonly: true,
                ..ctx
            },
        )
    })
    .unwrap();
    assert!(
        !(0..220).any(|x| matches!(pages.shortcut(click(x)), Some(Key(B::Kill | B::KillTree))))
    );
}

#[test]
fn narrow_help_scrolls_and_keeps_both_directions_clickable() {
    use crate::{collect::Snapshot, config::keys::Binding as B, ui::Control::Key};
    use ratatui::{Terminal, backend::TestBackend};
    let ctx = PageCtx {
        snapshot: &Snapshot::default(),
        readonly: false,
        confirm: None,
        recording: None,
        termination: "",
        message: None,
    };
    for lang in ["en-US", "zh-CN"] {
        crate::i18n::select(lang);
        let mut pages = Pages::default();
        let mut term = Terminal::new(TestBackend::new(40, 12)).unwrap();
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        let click = |x, y| mouse(MouseEventKind::Down(Left), x, y);
        assert!((0..40).any(|x| pages.shortcut(click(x, 11)) == Some(Key(B::Help))));
        pages.toggle_help();
        let mut controls = vec![];
        for _ in 0..25 {
            term.draw(|f| pages.draw(f, &ctx)).unwrap();
            controls.extend((2..10).filter_map(|y| pages.shortcut(click(20, y))));
            assert!(pages.mouse(mouse(MouseEventKind::ScrollDown, 3, 4)));
        }
        for key in [
            B::Up,
            B::Down,
            B::Settings,
            B::Quit,
            B::Reload,
            B::Language,
            B::Record,
        ] {
            assert!(controls.contains(&Key(key)), "{lang} {key:?}");
        }
    }
}

#[test]
fn chart_timer_is_inactive_behind_settings_or_other_tabs() {
    use std::time::{Duration, Instant};
    let mut pages = Pages::default();
    let now = Instant::now();
    pages.performance.next_column = Some(now);
    assert!(!pages.prepare_chart_tick(now));
    pages.active = Tab::Performance;
    assert!(!pages.prepare_chart_tick(now - Duration::from_millis(1)));
    assert!(pages.prepare_chart_tick(now));
    let path = std::path::Path::new("src/config/default.toml");
    pages.settings = Some(SettingsPage::new(
        crate::config::editor::Editor::open(Some(path)).unwrap(),
    ));
    assert!(!pages.prepare_chart_tick(now));
}

#[test]
fn service_filter_accepts_localized_and_native_status_after_locale_change() {
    use crate::{
        collect::{SampleState, Snapshot},
        core::{Entry, EntryStatus, ServiceState},
        ui::FilterAction,
    };
    use ratatui::{Terminal, backend::TestBackend};

    let mut snapshot = Snapshot::default();
    snapshot.services.state = SampleState::Ready;
    snapshot.services.data = Some(
        vec![Entry {
            name: "demo.service".into(),
            status: EntryStatus::Service {
                state: ServiceState::Running,
                native: Some("active/running".into()),
            },
            detail: "Example".into(),
            change: None,
        }]
        .into(),
    );
    let ctx = PageCtx {
        snapshot: &snapshot,
        readonly: true,
        message: None,
        confirm: None,
        recording: None,
        termination: "",
    };
    let mut pages = Pages {
        active: Tab::Services,
        ..Default::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(140, 16)).unwrap();
    let mut render = |pages: &mut Pages| {
        terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
    };
    let original = crate::i18n::locale();
    crate::i18n::select("zh-CN");
    render(&mut pages);
    let apply = |pages: &mut Pages, query: &str| {
        for edit in [FilterAction::Clear, FilterAction::Begin]
            .into_iter()
            .chain(query.chars().map(FilterAction::Input))
            .chain([FilterAction::Apply])
        {
            pages.handle(PageAction::Filter(edit), &ctx);
        }
    };
    for query in [
        "活动中",
        "运行中",
        "status=running",
        "status:ACTIVE",
        "active/running",
    ] {
        apply(&mut pages, query);
        assert_eq!(
            render(&mut pages).contains("demo.service"),
            query != "活动中",
            "{query}"
        );
    }
    apply(&mut pages, "status=运行中");
    assert!(render(&mut pages).contains("demo.service"));
    crate::i18n::select("en-US");
    assert!(!render(&mut pages).contains("demo.service"));
    crate::i18n::select("zh-CN");
    assert!(render(&mut pages).contains("demo.service"));
    pages.handle(PageAction::Filter(FilterAction::Clear), &ctx);
    crate::i18n::select("en-US");
    let screen = render(&mut pages);
    assert!(screen.contains("Running"));
    assert!(screen.contains("Example  [active/running]"));
    crate::i18n::select(original);
}

#[test]
fn recording_and_notices_keep_the_last_row_visible() {
    use crate::{
        collect::{SampleState, Snapshot},
        config::keys::Binding as B,
        core::Entry,
        ui::Control::Key,
    };
    use ratatui::{Terminal, backend::TestBackend};
    let mut data = Snapshot::default();
    data.sessions.state = SampleState::Ready;
    data.sessions.data = Some(
        (0..100)
            .map(|id| Entry {
                name: format!("user-{id:02}"),
                status: "idle".into(),
                detail: String::new(),
                change: None,
            })
            .collect::<Vec<_>>()
            .into(),
    );
    for lang in ["zh-CN", "en-US"] {
        crate::i18n::select(lang);
        let mut pages = Pages {
            active: Tab::Sessions,
            ..Default::default()
        };
        for (w, h) in [(80, 24), (160, 50), (40, 12)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            let mut ctx = PageCtx {
                snapshot: &data,
                readonly: true,
                message: None,
                recording: Some("● REC 00:00:05"),
                confirm: None,
                termination: "",
            };
            terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
            pages.handle(PageAction::End, &ctx);
            for message in [None, Some("done"), None] {
                ctx.message = message;
                terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
                let buf = terminal.backend().buffer();
                let title = (0..w).map(|x| buf[(x, 0)].symbol()).collect::<String>();
                assert!(title.contains("● REC 00:00:05"));
                assert!(
                    terminal
                        .backend()
                        .to_string()
                        .contains(crate::i18n::tr("app.readonly_badge").trim())
                );
                let y = h - 2 - u16::from(message.is_some() || w < 54);
                assert_eq!(buf[(0, y)].symbol(), "›");
                assert_eq!(
                    (2..9).map(|x| buf[(x, y)].symbol()).collect::<String>(),
                    "user-99"
                );
                assert!((0..w).any(|x| pages.shortcut(mouse(
                    MouseEventKind::Down(Left),
                    x,
                    h - 1
                )) == Some(Key(B::Record))));
            }
        }
    }
}

#[test]
fn table_headers_share_styles_and_preserve_selection_when_sorted() {
    use crate::{
        collect::{SampleState, Snapshot},
        config::keys::Focus,
        core::Entry,
        ui::theme::palette,
    };
    use MouseEventKind::*;
    use ratatui::{Terminal, backend::TestBackend, style::Modifier};
    crate::i18n::select("en-US");
    let mut snapshot = Snapshot::default();
    for view in [
        &mut snapshot.services,
        &mut snapshot.sessions,
        &mut snapshot.startup,
    ] {
        view.state = SampleState::Ready;
        view.data = Some(
            ["beta", "alpha"]
                .map(|name| Entry {
                    name: name.into(),
                    status: "ready".into(),
                    detail: String::new(),
                    change: None,
                })
                .to_vec()
                .into(),
        );
    }
    snapshot.processes.data = Some(Vec::new().into());
    snapshot.endpoints.data = Some(Vec::new().into());
    let ctx = PageCtx {
        snapshot: &snapshot,
        readonly: false,
        confirm: None,
        recording: None,
        termination: "",
        message: None,
    };
    let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
    let mut pages = Pages::default();
    for tab in [
        Tab::Services,
        Tab::Startup,
        Tab::Sessions,
        Tab::Processes,
        Tab::Network,
    ] {
        pages.switch_to(tab);
        terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
        let title = &terminal.backend().buffer()[(2, 1)];
        assert_eq!(title.bg, palette().panel);
        assert!(title.modifier.contains(Modifier::BOLD));
        assert!(!pages.mouse(mouse(Down(Left), 1, 1)));
        assert!(pages.mouse(mouse(Moved, 2, 1)));
        terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert_ne!(pages.focus(), Focus::Header);
        assert!(pages.mouse(mouse(Down(Left), 2, 1)));
        terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
        if matches!(tab, Tab::Services | Tab::Startup | Tab::Sessions) {
            let buf = terminal.backend().buffer();
            assert_eq!(buf[(2, 2)].symbol(), "a");
            assert_eq!(buf[(0, 3)].symbol(), "›");
        }
        pages.handle(PageAction::Header, &ctx);
        terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert_eq!(pages.focus(), Focus::Header);
        assert_eq!(terminal.backend().buffer()[(2, 1)].bg, palette().accent);
        assert!(pages.handle(PageAction::Sort, &ctx).is_none());
        pages.handle(PageAction::Header, &ctx);
        terminal.draw(|f| pages.draw(f, &ctx)).unwrap();
        let buf = terminal.backend().buffer();
        assert!((2..40).any(|x| buf[(x, 1)].symbol() == "↓"), "{tab:?}");
        if matches!(tab, Tab::Services | Tab::Startup | Tab::Sessions) {
            assert_eq!(buf[(2, 2)].symbol(), "b");
            assert_eq!(buf[(0, 2)].symbol(), "›");
        }
    }
}

#[test]
fn compact_tabs_work_during_recording_and_on_a_resize_notice() {
    use MouseEventKind::*;
    use ratatui::{Terminal, backend::TestBackend};
    crate::i18n::select("zh-CN");
    let mut pages = Pages::default();
    let ctx = PageCtx {
        snapshot: &Default::default(),
        readonly: true,
        recording: Some("● REC 00:00:05"),
        confirm: None,
        message: None,
        termination: "",
    };
    let mut term = Terminal::new(TestBackend::new(22, 5)).unwrap();
    for tab in Tab::ORDER {
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        assert_eq!(pages.active, tab);
        let buf = term.backend().buffer();
        let title = term
            .backend()
            .to_string()
            .lines()
            .next()
            .unwrap()
            .to_owned();
        assert!(title.contains("● REC") && title.contains("只读"), "{title}");
        let x = (0..22).find(|&x| buf[(x, 0)].symbol() == "›").unwrap();
        assert!(pages.mouse(mouse(Down(Left), x, 0)));
        assert!(!pages.mouse(mouse(Down(Left), x, 0)), "stale hit area");
    }
    assert_eq!(pages.active, Tab::Processes);
    term.draw(|f| pages.draw(f, &ctx)).unwrap();
    assert!(pages.mouse(mouse(Down(Left), 0, 0)));
    assert_eq!(pages.active, Tab::Network);
}

#[test]
fn tab_wheel_respects_input_layers_and_long_filters_keep_the_cursor() {
    use crate::ui::FilterAction;
    use MouseEventKind::*;
    use ratatui::{Terminal, backend::TestBackend};
    let mut pages = Pages::default();
    let ctx = PageCtx {
        snapshot: &Default::default(),
        readonly: false,
        recording: None,
        confirm: None,
        message: None,
        termination: "",
    };
    let mut term = Terminal::new(TestBackend::new(36, 10)).unwrap();
    let mut draw = |pages: &mut Pages| {
        term.draw(|f| pages.draw(f, &ctx)).unwrap();
        term.backend().to_string()
    };
    draw(&mut pages);
    let wheel = mouse(ScrollDown, 1, 0);
    assert!(pages.mouse(wheel));
    assert_eq!(pages.active, Tab::Performance);
    pages.route(Route::Back);
    draw(&mut pages);
    pages.handle(PageAction::Filter(FilterAction::Begin), &ctx);
    for c in "很长的过滤表达式".repeat(4).chars() {
        pages.handle(PageAction::Filter(FilterAction::Input(c)), &ctx);
    }
    let screen = draw(&mut pages);
    assert!(screen.contains("表达式▏"), "{screen}");
    assert!(!pages.mouse(wheel));
    pages.handle(PageAction::Filter(FilterAction::Cancel), &ctx);
    pages.toggle_help();
    draw(&mut pages);
    pages.mouse(wheel);
    assert_eq!(pages.active, Tab::Processes);
    pages.toggle_help();
    draw(&mut pages);
    assert!(pages.route(Route::Forward));
    assert_eq!(pages.active, Tab::Performance);
}

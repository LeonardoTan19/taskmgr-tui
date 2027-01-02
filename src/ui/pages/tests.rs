use super::*;
use crate::ui::TextEdit;
use crate::ui::testing::{filter_actions, mouse, test_terminal};

#[test]
fn filter_editor_owns_the_entire_status_line() {
    use crate::{collect::Snapshot, ui::FilterAction};
    crate::i18n::select("en-US");
    let mut snapshot = Snapshot::default();
    snapshot.processes.data = Some(Vec::new().into());
    let ctx = PageCtx {
        message: Some("accounts-daemon.service  Accounts Service"),
        ..PageCtx::test(&snapshot)
    };
    let mut pages = Pages::default();
    let mut terminal = test_terminal(80, 12);
    for tab in [
        Domain::Processes,
        Domain::Services,
        Domain::Startup,
        Domain::Network,
    ] {
        pages.active = tab;
        let mut status = |pages: &mut Pages| {
            pages.show(&mut terminal, &ctx);
            let buf = terminal.backend().buffer();
            (0..80)
                .map(|x| buf[(x, 10)].symbol())
                .collect::<String>()
                .trim()
                .to_owned()
        };
        assert_eq!(status(&mut pages), ctx.message.unwrap());
        let empty = match tab {
            Domain::Processes => "Filter ▏pid=  Tab ↑↓",
            Domain::Network => "Filter ▏protocol:  Tab ↑↓",
            _ => "Filter ▏name:  Tab ↑↓",
        };
        for (action, expected) in [
            (FilterAction::Begin, empty),
            (FilterAction::Edit(TextEdit::Insert('a')), "Filter a▏"),
            (FilterAction::Edit(TextEdit::Backspace), empty),
            (FilterAction::Cancel, ctx.message.unwrap()),
        ] {
            pages.handle(PageAction::Filter(action), &ctx);
            assert_eq!(status(&mut pages), expected, "{tab:?}");
        }
    }
}

#[test]
fn list_filters_share_search_and_keep_drafts_across_layout_changes() {
    use crate::{
        collect::Snapshot,
        config::keys::Binding as B,
        ui::{Control, FilterAction::*},
    };
    crate::i18n::select("en-US");
    let data = Snapshot::default();
    let ctx = PageCtx::read_only(&data);
    let mut pages = Pages::default();
    let mut wide = test_terminal(100, 24);
    let mut compact = test_terminal(79, 24);
    let click = |x, y| mouse(MouseEventKind::Down(Left), x, y);
    let filter = Some(Control::Key(B::Filter));
    for tab in Tab::all().filter_map(Tab::domain) {
        pages.active = tab;
        pages.show(&mut wide, &ctx);
        if matches!(tab, Domain::Performance | Domain::System | Domain::History) {
            assert_eq!(pages.shortcut(click(50, 0)), None);
            continue;
        }
        assert_eq!(pages.shortcut(click(50, 0)), filter, "{tab:?}");
        assert!(!(0..100).any(|x| pages.shortcut(click(x, 23)) == filter));
        for action in [
            Begin,
            Edit(TextEdit::Insert('x')),
            Apply,
            Begin,
            Edit(TextEdit::Insert('y')),
            Edit(TextEdit::Left),
        ] {
            pages.handle(PageAction::Filter(action), &ctx);
        }
        pages.show(&mut wide, &ctx);
        assert!(
            wide.backend()
                .to_string()
                .lines()
                .next()
                .unwrap()
                .contains("x▏y")
        );
        assert_eq!(pages.shortcut(click(50, 0)), None);
        assert_eq!(pages.shortcut(click(0, 0)), Some(Control::Accept));
        assert_eq!(
            pages.shortcut(mouse(MouseEventKind::ScrollDown, 0, 5)),
            None
        );
        pages.show(&mut compact, &ctx);
        assert!(compact.backend().to_string().contains("Filter x▏y"));
        assert_eq!(pages.shortcut(click(5, 22)), None);
        assert_eq!(pages.shortcut(click(5, 8)), Some(Control::Accept));
        assert!((0..79).any(|x| pages.shortcut(click(x, 23)) == Some(Control::Cancel)));
        pages.handle(PageAction::Filter(Cancel), &ctx);
        pages.show(&mut wide, &ctx);
        assert!(
            wide.backend()
                .to_string()
                .lines()
                .next()
                .unwrap()
                .contains("⌕  x ")
        );
        pages.handle(PageAction::Filter(Clear), &ctx);
        pages.show(&mut compact, &ctx);
        assert!((0..79).any(|x| pages.shortcut(click(x, 23)) == filter));
    }
}

#[test]
fn all_tabs_share_status_style_and_report_stale_samples() {
    use crate::{
        collect::{SampleState, Snapshot},
        core::SourceError,
    };
    use ratatui::style::Color;
    use std::time::Instant;
    fn set_state<T, H>(domain: &mut crate::collect::DomainView<T, H>, state: SampleState) {
        domain.state = state;
        domain.sampled_instant = Some(Instant::now());
    }
    let mut pages = Pages::default();
    let mut terminal = test_terminal(80, 12);
    for (locale, reason, age) in [
        ("en-US", "Permission denied", "Updated"),
        ("zh-CN", "权限不足", "上次更新"),
    ] {
        crate::i18n::select(locale);
        for state in [SampleState::Ready, SampleState::Failed(SourceError::Denied)] {
            for tab in Tab::all().filter_map(Tab::domain) {
                // Leave every other domain pending so a wrong source is observable.
                let mut snapshot = Snapshot::default();
                match tab {
                    Domain::Processes => set_state(&mut snapshot.processes, state),
                    Domain::System | Domain::Performance => set_state(&mut snapshot.system, state),
                    Domain::Services => set_state(&mut snapshot.services, state),
                    Domain::Startup => set_state(&mut snapshot.startup, state),
                    Domain::Network => set_state(&mut snapshot.endpoints, state),
                    Domain::History => continue,
                }
                pages.active = tab;
                for message in [None, Some("done\nnow")] {
                    let ctx = PageCtx {
                        message,
                        ..PageCtx::test(&snapshot)
                    };
                    pages.show(&mut terminal, &ctx);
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
    };
    crate::i18n::select("en-US");
    let mut snapshot = Snapshot::default();
    for view in [&mut snapshot.services, &mut snapshot.startup] {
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
    let ctx = PageCtx::test(&snapshot);
    let mut pages = Pages::default();
    let mut terminal = test_terminal(80, 12);
    let mut show = |pages: &mut Pages, tab| {
        pages.active = tab;
        pages.show(&mut terminal, &ctx);
        let buf = terminal.backend().buffer();
        let y = if tab == Domain::Startup {
            10
        } else {
            (2..11).find(|&y| buf[(0, y)].symbol() == "▎").unwrap()
        };
        (if tab == Domain::Startup { 0 } else { 2 }..80)
            .map(|x| buf[(x, y)].symbol())
            .collect::<String>()
    };
    show(&mut pages, Domain::Services);
    pages.handle(PageAction::Down, &ctx);
    show(&mut pages, Domain::Startup);
    for action in filter_actions("g") {
        pages.handle(action, &ctx);
    }
    assert!(show(&mut pages, Domain::Services).starts_with("beta"));
    assert!(show(&mut pages, Domain::Startup).contains("Filter g"));
}

use crossterm::event::{MouseButton::Left, MouseEventKind};

#[test]
fn hover_respects_help_and_clears_on_keyboard_navigation() {
    let empty = crate::collect::Snapshot::default();
    let ctx = PageCtx::test(&empty);
    let mut pages = Pages::default();
    let mut term = test_terminal(80, 24);
    pages.show(&mut term, &ctx);
    let original = term.backend().buffer()[(16, 23)].clone();
    assert!(pages.mouse(mouse(MouseEventKind::Moved, 16, 23)));
    pages.show(&mut term, &ctx);
    assert_ne!(term.backend().buffer()[(16, 23)].style(), original.style());
    pages.clear_hover();
    pages.show(&mut term, &ctx);
    assert_eq!(term.backend().buffer()[(16, 23)], original);
    pages.toggle_help();
    pages.show(&mut term, &ctx);
    assert!(!pages.mouse(mouse(MouseEventKind::Moved, 16, 23)));
    assert!(!pages.mouse(mouse(MouseEventKind::Moved, 1, 0)));
    assert!(pages.mouse(mouse(MouseEventKind::Moved, 20, 11)));
}

#[test]
fn sidebar_toggle_preserves_navigation_across_resizes() {
    use crate::collect::Snapshot;
    let snapshot = Snapshot::default();
    let ctx = PageCtx::test(&snapshot);
    let mut pages = Pages::default();
    let mut wide = test_terminal(120, 24);
    let click = |x, y| mouse(MouseEventKind::Down(Left), x, y);
    pages.show(&mut wide, &ctx);
    assert!(pages.select_tab(mouse(MouseEventKind::ScrollUp, 2, 2)));
    assert_eq!(pages.tab(), Tab::Settings);
    pages.show(&mut wide, &ctx);
    assert_eq!(wide.backend().buffer()[(1, 22)].symbol(), "▎");
    assert!(pages.mouse(click(2, 0)));
    pages.show(&mut wide, &ctx);
    assert_eq!(pages.tab_bar.width, 5);
    assert!(pages.select_tab(click(2, 4)));
    assert!(pages.settings.is_none());
    assert_eq!(pages.active, Domain::Performance);

    pages.show(&mut test_terminal(79, 24), &ctx);
    assert_eq!(pages.tab_bar.height, 1);
    pages.show(&mut wide, &ctx);
    assert_eq!(pages.tab_bar.width, 5);
    assert!(pages.mouse(click(2, 0)));
    pages.show(&mut wide, &ctx);
    assert_eq!(pages.tab_bar.width, 20);
    assert_eq!(pages.active, Domain::Performance);
}

fn test_settings() -> SettingsPage {
    SettingsPage::new(
        crate::config::editor::Editor::from_text("config.toml".as_ref(), None).unwrap(),
    )
}

#[test]
fn settings_choice_blocks_navigation_until_cancelled() {
    use crate::{collect::Snapshot, ui::Control};
    use MouseEventKind::*;
    let data = Snapshot::default();
    let ctx = PageCtx::test(&data);
    let mut pages = Pages {
        settings: Some(test_settings()),
        ..Default::default()
    };
    let mut term = test_terminal(120, 24);
    pages.show(&mut term, &ctx);
    assert!(pages.mouse(mouse(Down(Left), 60, 6)));
    pages.show(&mut term, &ctx);
    let performance = mouse(Down(Left), 2, 4);
    assert!(!pages.select_tab(performance));
    assert!(!pages.select_tab(mouse(ScrollUp, 2, 4)));
    pages.settings.as_mut().unwrap().control(Control::Cancel);
    pages.show(&mut term, &ctx);
    assert!(pages.select_tab(performance));
    assert!(pages.settings.is_none());
    assert_eq!(pages.active, Domain::Performance);
}

#[test]
fn tab_clicks_wheel_and_compaction_follow_layers_and_width() {
    use crate::{collect::Snapshot, ui::FilterAction};
    use MouseEventKind::*;
    let mut data = Snapshot::default();
    data.processes.data = Some(Vec::new().into());
    let ctx = PageCtx::read_only(&data);
    for (language, width, x) in [("en-US", 100, 13), ("zh-CN", 27, 5)] {
        crate::i18n::select(language);
        let mut pages = Pages::default();
        let mut term = test_terminal(width, 12);
        let click = mouse(Down(Left), x, 0);
        pages.show(&mut term, &ctx);
        pages.handle(PageAction::Filter(FilterAction::Begin), &ctx);
        assert!(!pages.select_tab(click));
        pages.handle(PageAction::Filter(FilterAction::Cancel), &ctx);
        assert!(pages.select_tab(click), "{language} {}", term.backend());
        assert_eq!(pages.active, Domain::Performance);
        pages.show(&mut term, &ctx);
        assert!(pages.mouse(mouse(Moved, 1, 0)));
        pages.show(&mut term, &ctx);
        assert_eq!(pages.active, Domain::Performance);
        assert!(!pages.mouse(mouse(Moved, 2, 0)));
        assert!(pages.select_tab(mouse(Down(Left), 1, 0)));
        let mut tiny = test_terminal(16, 4);
        pages.show(&mut tiny, &ctx);
        assert!(!pages.select_tab(click));
        assert_eq!(pages.active, Domain::Processes);
    }

    {
        crate::i18n::select("zh-CN");
        let mut pages = Pages::default();
        let empty = crate::collect::Snapshot::default();
        let ctx = PageCtx::read_only(&empty);
        let mut term = test_terminal(27, 5);
        let settings = Some(crate::ui::Control::Select(Tab::Settings));
        for tab in Tab::ORDER {
            pages.show(&mut term, &ctx);
            assert_eq!(pages.tab(), tab);
            let buf = term.backend().buffer();
            let screen = term.backend().to_string();
            let title = screen.lines().next().unwrap();
            assert!(title.contains("只读"), "{title}");
            let next = tab.adjacent(false).labels().1;
            let x = (0..27).find(|&x| buf[(x, 0)].symbol() == next).unwrap();
            let click = mouse(Down(Left), x, 0);
            assert!(pages.select_tab(click));
            assert!(!pages.select_tab(click), "stale hit area");
        }
        assert_eq!(pages.tab(), Tab::Processes);
        pages.show(&mut term, &ctx);
        let buf = term.backend().buffer();
        let settings_x = (0..27)
            .find(|&x| buf[(x, 0)].symbol() == Tab::Settings.labels().1)
            .unwrap();
        assert_eq!(pages.shortcut(mouse(Down(Left), settings_x, 0)), settings);
        pages.settings = Some(test_settings());
        pages.show(&mut term, &ctx);
        let buf = term.backend().buffer();
        let network_x = (0..27)
            .find(|&x| buf[(x, 0)].symbol() == Tab::Network.labels().1)
            .unwrap();
        assert!(pages.select_tab(mouse(Down(Left), network_x, 0)));
        assert_eq!(pages.active, Domain::Network);
        // At width 22, 7 zh-CN tabs compact into `‹ 历 › 只读`.
        let mut compact = test_terminal(22, 5);
        pages.active = Domain::History;
        pages.show(&mut compact, &ctx);
        let title = compact.backend().to_string();
        let first_line = title.lines().next().unwrap();
        assert!(
            first_line.contains('‹') && first_line.contains('›') && first_line.contains("只读"),
            "{first_line}"
        );
    }

    {
        let mut pages = Pages::default();
        let empty = crate::collect::Snapshot::default();
        let ctx = PageCtx::test(&empty);
        let mut term = test_terminal(36, 10);
        pages.show(&mut term, &ctx);
        let wheel = mouse(ScrollDown, 1, 0);
        assert!(pages.select_tab(wheel));
        assert_eq!(pages.active, Domain::Performance);
        pages.route(Route::Back);
        pages.show(&mut term, &ctx);
        pages.handle(PageAction::Filter(FilterAction::Begin), &ctx);
        for c in "很长的过滤表达式".repeat(4).chars() {
            pages.handle(
                PageAction::Filter(FilterAction::Edit(TextEdit::Insert(c))),
                &ctx,
            );
        }
        pages.show(&mut term, &ctx);
        let screen = term.backend().to_string();
        assert!(screen.contains("表达式▏"), "{screen}");
        assert!(!pages.select_tab(wheel));
        pages.handle(PageAction::Filter(FilterAction::Cancel), &ctx);
        pages.toggle_help();
        pages.show(&mut term, &ctx);
        pages.mouse(wheel);
        assert_eq!(pages.active, Domain::Processes);
        pages.toggle_help();
        pages.show(&mut term, &ctx);
        assert!(pages.route(Route::Forward));
        assert_eq!(pages.active, Domain::Performance);
    }
}

#[test]
fn entry_mouse_uses_scrolled_rows_without_toggling() {
    use crate::{
        collect::{SampleState, Snapshot},
        core::Entry,
    };
    use MouseEventKind::*;
    let mut data = Snapshot::default();
    for domain in [&mut data.services, &mut data.startup] {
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
    let ctx = PageCtx::test(&data);
    let mut term = test_terminal(80, 10);
    for tab in [Domain::Services, Domain::Startup] {
        let mut pages = Pages {
            active: tab,
            ..Default::default()
        };
        pages.show(&mut term, &ctx);
        assert_eq!(term.backend().buffer()[(79, 2)].symbol(), "█");
        let original = term.backend().buffer().clone();
        assert!(pages.mouse(mouse(Moved, 5, 3)));
        pages.show(&mut term, &ctx);
        let buf = term.backend().buffer();
        assert_ne!(buf[(0, 3)].style(), original[(0, 3)].style());
        assert_ne!(buf[(78, 3)].style(), original[(78, 3)].style());
        if !buf[(0, 3)]
            .modifier
            .contains(ratatui::style::Modifier::REVERSED)
        {
            assert_eq!(buf[(0, 3)].bg, crate::ui::theme::ROW_HIGHLIGHT);
            assert_eq!(buf[(78, 3)].bg, crate::ui::theme::ROW_HIGHLIGHT);
        }
        assert_eq!(buf[(79, 3)], original[(79, 3)]);
        assert_eq!(buf[(0, 2)], original[(0, 2)]);
        assert!(!pages.mouse(mouse(Moved, 70, 3)));
        assert!(pages.mouse(mouse(Moved, 79, 3)));
        pages.show(&mut term, &ctx);
        assert_ne!(
            term.backend().buffer()[(79, 2)].style(),
            original[(79, 2)].style()
        );
        assert!(pages.mouse(mouse(Moved, 1, 1)));
        pages.show(&mut term, &ctx);
        let buf = term.backend().buffer();
        for x in 0..=2 {
            assert_ne!(buf[(x, 1)].style(), original[(x, 1)].style());
        }
        assert!(!pages.mouse(mouse(Moved, 2, 1)));
        assert!(pages.mouse(mouse(Moved, 79, 1)));
        pages.show(&mut term, &ctx);
        assert_eq!(term.backend().buffer(), &original);
        assert!(pages.mouse(mouse(ScrollDown, 5, 3)));
        pages.show(&mut term, &ctx);
        assert!(pages.mouse(mouse(Down(Left), 10, 4)));
        pages.show(&mut term, &ctx);
        let buf = term.backend().buffer();
        let accent = crate::ui::theme::palette().accent;
        assert_eq!(buf[(0, 4)].symbol(), "▎");
        assert_eq!(buf[(0, 4)].fg, accent);
        assert_ne!(buf[(78, 4)].symbol(), "│");
        assert_eq!(buf[(78, 4)].bg, crate::ui::theme::ROW_HIGHLIGHT);
        for y in [3, 4] {
            for x in 0..79 {
                let cell = &buf[(x, y)];
                assert!(!cell.modifier.contains(ratatui::style::Modifier::UNDERLINED));
                assert_eq!(cell.underline_color, ratatui::style::Color::Reset);
            }
            assert_ne!(buf[(79, y)].underline_color, accent);
        }
        assert_eq!(buf[(2, 4)].bg, crate::ui::theme::ROW_HIGHLIGHT);
        let name = (2..9).map(|x| buf[(x, 4)].symbol()).collect::<String>();
        assert_eq!(name, "item-05");
        assert!(pages.mouse(mouse(Down(Left), 79, 8)));
        pages.show(&mut term, &ctx);
        assert_eq!(term.backend().buffer()[(79, 8)].symbol(), "█");
        assert!(!pages.mouse(mouse(Down(Left), 20, 9)));
    }
}

#[test]
fn footer_and_help_route_visible_actions_without_readonly_writes() {
    use crate::{collect::Snapshot, config::keys::Binding as B, ui::FilterAction};
    let mut data = Snapshot::default();
    data.processes.data = Some(Vec::new().into());
    let ctx = PageCtx::test(&data);
    let mut pages = Pages::default();
    let mut term = test_terminal(220, 12);
    pages.show(&mut term, &ctx);
    let click = |x| mouse(MouseEventKind::Down(Left), x, 11);
    let actions: Vec<_> = (0..220).filter_map(|x| pages.shortcut(click(x))).collect();
    for key in [B::Filter, B::Tree, B::Help, B::Quit] {
        assert!(actions.contains(&crate::ui::Control::Key(key)), "{key:?}");
    }
    for key in [B::Reload, B::Settings, B::Inspect, B::Kill] {
        assert!(!actions.contains(&crate::ui::Control::Key(key)));
    }
    pages.handle(PageAction::Filter(FilterAction::Begin), &ctx);
    assert!(pages.shortcut(click(1)).is_none());
    pages.show(&mut term, &ctx);
    let controls: Vec<_> = (0..220).filter_map(|x| pages.shortcut(click(x))).collect();
    use crate::ui::Control::*;
    assert!(controls.contains(&Accept) && controls.contains(&Cancel));
    assert!(!controls.iter().any(|c| matches!(c, Key(_))));
    pages.handle(PageAction::Filter(FilterAction::Cancel), &ctx);
    pages.show(&mut term, &PageCtx::read_only(&data));
    assert!(
        !(0..220).any(|x| matches!(pages.shortcut(click(x)), Some(Key(B::Kill | B::KillTree))))
    );

    {
        use crate::{config::keys::Binding as B, ui::Control::Key};
        let empty = crate::collect::Snapshot::default();
        let ctx = PageCtx::test(&empty);
        for lang in ["en-US", "zh-CN"] {
            crate::i18n::select(lang);
            let mut pages = Pages::default();
            let mut term = test_terminal(40, 12);
            pages.show(&mut term, &ctx);
            let click = |x, y| mouse(MouseEventKind::Down(Left), x, y);
            assert!((0..40).any(|x| pages.shortcut(click(x, 11)) == Some(Key(B::Help))));
            pages.toggle_help();
            let mut controls = vec![];
            for _ in 0..25 {
                pages.show(&mut term, &ctx);
                controls.extend((2..10).filter_map(|y| pages.shortcut(click(20, y))));
                assert!(pages.mouse(mouse(MouseEventKind::ScrollDown, 3, 4)));
            }
            for key in [B::Up, B::Down, B::Settings, B::Quit, B::Reload] {
                assert!(controls.contains(&Key(key)), "{lang} {key:?}");
            }
        }
    }
    pages.toggle_help();
    pages.show(&mut term, &PageCtx::read_only(&data));
    assert!(!(0..220).any(|x| (0..12).any(|y| {
        matches!(
            pages.shortcut(mouse(MouseEventKind::Down(Left), x, y)),
            Some(Key(
                crate::config::keys::Binding::Kill | crate::config::keys::Binding::KillTree
            ))
        )
    })));
}
#[test]
fn chart_timer_is_inactive_behind_settings_or_other_tabs() {
    use std::time::{Duration, Instant};
    let mut pages = Pages::default();
    let now = Instant::now();
    pages.performance.next_column = Some(now);
    assert!(!pages.prepare_chart_tick(now));
    pages.active = Domain::Performance;
    assert!(!pages.prepare_chart_tick(now - Duration::from_millis(1)));
    assert!(pages.prepare_chart_tick(now));
    pages.settings = Some(test_settings());
    assert!(!pages.prepare_chart_tick(now));
}

#[test]
fn service_filter_accepts_localized_and_native_status_after_locale_change() {
    use crate::{
        collect::{SampleState, Snapshot},
        core::{Entry, EntryStatus, ServiceState},
        ui::FilterAction,
    };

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
    let ctx = PageCtx::read_only(&snapshot);
    let mut pages = Pages {
        active: Domain::Services,
        ..Default::default()
    };
    let mut terminal = test_terminal(140, 16);
    let mut render = |pages: &mut Pages| {
        pages.show(&mut terminal, &ctx);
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
        pages.handle(PageAction::Filter(FilterAction::Clear), &ctx);
        for action in filter_actions(query) {
            pages.handle(action, &ctx);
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
fn notices_keep_the_last_row_visible() {
    use crate::{
        collect::{SampleState, Snapshot},
        core::Entry,
    };
    let mut data = Snapshot::default();
    data.services.state = SampleState::Ready;
    data.services.data = Some(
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
            active: Domain::Services,
            ..Default::default()
        };
        for (w, h) in [(80, 24), (160, 50), (40, 12)] {
            let mut terminal = test_terminal(w, h);
            let mut ctx = PageCtx::read_only(&data);
            pages.show(&mut terminal, &ctx);
            pages.handle(PageAction::End, &ctx);
            for message in [None, Some("done"), None] {
                ctx.message = message;
                pages.show(&mut terminal, &ctx);
                let buf = terminal.backend().buffer();
                assert!(
                    terminal
                        .backend()
                        .to_string()
                        .contains(crate::i18n::tr("app.readonly_badge").trim())
                );
                let y = h - 2 - u16::from(message.is_some() || w < 54);
                let left =
                    crate::ui::layout::navigation(buf.area, false).map_or(0, |nav| nav.right());
                assert_eq!(buf[(left, y)].symbol(), "▎");
                assert_eq!(
                    (left + 2..left + 9)
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>(),
                    "user-99"
                );
            }
        }
    }
}

#[test]
fn table_headers_share_styles_and_preserve_selection_when_sorted() {
    use crate::{
        collect::{SampleState, Snapshot},
        config::keys::{Binding as B, Focus},
        core::Entry,
        ui::theme::palette,
    };
    use MouseEventKind::*;
    use ratatui::style::Modifier;
    crate::i18n::select("en-US");
    let mut snapshot = Snapshot::default();
    for view in [&mut snapshot.services, &mut snapshot.startup] {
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
    let ctx = PageCtx::test(&snapshot);
    let mut terminal = test_terminal(100, 12);
    let footer_has = |pages: &Pages, key| {
        (0..100)
            .any(|x| pages.shortcut(mouse(Down(Left), x, 11)) == Some(crate::ui::Control::Key(key)))
    };
    let mut pages = Pages::default();
    for tab in [
        Domain::Services,
        Domain::Startup,
        Domain::Processes,
        Domain::Network,
    ] {
        pages.switch_to(tab);
        pages.show(&mut terminal, &ctx);
        let header = if tab == Domain::Processes { 2 } else { 1 };
        let title = &terminal.backend().buffer()[(2, header)];
        assert_eq!(title.bg, ratatui::style::Color::Reset);
        assert_ne!(title.bg, palette().panel);
        assert!(title.modifier.contains(Modifier::BOLD));
        assert!(title.modifier.contains(Modifier::UNDERLINED));
        assert_eq!(title.underline_color, crate::ui::theme::RULE);
        assert!(!pages.mouse(mouse(Down(Left), 1, header)));
        assert!(pages.mouse(mouse(Moved, 2, header)));
        pages.show(&mut terminal, &ctx);
        assert_ne!(pages.focus(), Focus::Header);
        assert!(pages.mouse(mouse(Down(Left), 2, header)));
        pages.show(&mut terminal, &ctx);
        if matches!(tab, Domain::Services | Domain::Startup) {
            let buf = terminal.backend().buffer();
            assert_eq!(buf[(2, 2)].symbol(), "a");
            assert_eq!(buf[(0, 3)].symbol(), "▎");
        }
        pages.handle(PageAction::Header, &ctx);
        pages.show(&mut terminal, &ctx);
        assert_eq!(pages.focus(), Focus::Header);
        assert!(footer_has(&pages, B::Sort), "{tab:?}");
        assert!(!footer_has(&pages, B::Filter), "{tab:?}");
        assert_eq!(
            terminal.backend().buffer()[(2, header)].bg,
            palette().accent
        );
        assert!(pages.handle(PageAction::Sort, &ctx).is_none());
        pages.handle(PageAction::Header, &ctx);
        pages.show(&mut terminal, &ctx);
        assert!(footer_has(&pages, B::Filter), "{tab:?}");
        assert!(!footer_has(&pages, B::Sort), "{tab:?}");
        let buf = terminal.backend().buffer();
        assert!((2..40).any(|x| buf[(x, header)].symbol() == "↓"), "{tab:?}");
        if matches!(tab, Domain::Services | Domain::Startup) {
            assert_eq!(buf[(2, 2)].symbol(), "b");
            assert_eq!(buf[(0, 2)].symbol(), "▎");
        }
    }
}

#[test]
fn performance_and_tables_share_a_blank_underlined_spacer() {
    let snapshot = crate::collect::Snapshot::default();
    let ctx = PageCtx::test(&snapshot);
    let mut pages = Pages::default();
    let mut terminal = test_terminal(100, 24);
    for tab in [Domain::Performance, Domain::Services] {
        pages.switch_to(tab);
        pages.show(&mut terminal, &ctx);
        for x in 15..100 {
            let cell = &terminal.backend().buffer()[(x, 3)];
            assert_eq!(cell.symbol(), " ");
            assert!(cell.modifier.contains(ratatui::style::Modifier::UNDERLINED));
            assert_eq!(cell.underline_color, crate::ui::theme::RULE);
        }
    }
}

#[test]
fn filter_suggestions_follow_the_editor_and_keep_selection_across_resizes() {
    use crate::{
        collect::Snapshot,
        ui::{Control, FilterAction::*, theme::palette},
    };
    let snapshot = Snapshot::default();
    let ctx = PageCtx::test(&snapshot);
    let mut pages = Pages::default();
    let mut wide = test_terminal(100, 24);
    let mut bottom = test_terminal(60, 14);
    let mut short = test_terminal(60, 13);
    pages.show(&mut wide, &ctx);
    for action in [Begin, Edit(TextEdit::Insert('m')), NextSuggestion] {
        pages.handle(PageAction::Filter(action), &ctx);
    }
    pages.show(&mut wide, &ctx);
    let buf = wide.backend().buffer();
    assert_eq!(buf[(27, 2)].fg, palette().accent);
    assert_eq!(buf[(33, 2)].fg, palette().secondary);
    assert_eq!(buf[(27, 2)].bg, palette().selection);
    assert!(wide.backend().to_string().contains("› memory> "));
    let click = |x, y| mouse(MouseEventKind::Down(Left), x, y);
    assert_eq!(pages.shortcut(click(28, 2)), Some(Control::Suggestion(1)));
    assert_eq!(pages.shortcut(click(28, 3)), Some(Control::Suggestion(2)));
    assert_eq!(pages.shortcut(click(28, 4)), Some(Control::Accept));
    pages.handle(PageAction::Filter(NextSuggestion), &ctx);
    pages.show(&mut wide, &ctx);
    assert_eq!(pages.shortcut(click(28, 1)), Some(Control::Suggestion(1)));
    assert_eq!(pages.shortcut(click(28, 3)), Some(Control::Suggestion(3)));
    assert!(wide.backend().to_string().contains("↑↓ 3/7  Tab"));
    pages.show(&mut short, &ctx);
    assert!(short.backend().to_string().contains("m▏emory<=  Tab ↑↓"));
    assert_eq!(pages.shortcut(click(28, 2)), Some(Control::Accept));
    pages.show(&mut bottom, &ctx);
    assert_eq!(pages.shortcut(click(2, 8)), Some(Control::Accept));
    assert_eq!(pages.shortcut(click(2, 9)), Some(Control::Suggestion(1)));
    assert_eq!(pages.shortcut(click(2, 11)), Some(Control::Suggestion(3)));
    pages.handle(PageAction::Filter(PreviousSuggestion), &ctx);
    pages.show(&mut bottom, &ctx);
    assert_eq!(pages.shortcut(click(2, 9)), Some(Control::Suggestion(0)));
    pages.handle(PageAction::Filter(PickSuggestion(0)), &ctx);
    pages.show(&mut bottom, &ctx);
    assert!(bottom.backend().to_string().contains("memory>=▏"));
    assert!(bottom.backend().to_string().contains("memory>=512MiB"));
}

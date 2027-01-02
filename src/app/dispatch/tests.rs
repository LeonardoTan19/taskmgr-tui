use super::*;
use crate::ui::testing::test_terminal;
use crate::{
    collect::SampleState,
    core::{Change, Domain, ProcessKey, ProcessRow, ProcessTarget},
    ui::{Dialog, PageCtx},
};

impl Pages {
    pub(crate) fn select_tab(&mut self, event: crossterm::event::MouseEvent) -> bool {
        let action = self
            .shortcut(event)
            .and_then(|c| crate::app::keymap::click(c, false, self));
        let Some(action @ Action::Select(_)) = action else {
            return false;
        };
        let mut state = State {
            pages: std::mem::take(self),
            ..Default::default()
        };
        if state.dispatch(action, false) == Effect::Settings {
            state
                .open_settings(Some("src/config/default.toml".as_ref()))
                .unwrap();
        }
        *self = state.pages;
        true
    }
}

fn lookup(state: &State, code: crossterm::event::KeyCode) -> Option<Action> {
    crate::app::keymap::map(code.into(), state.pending.is_some(), &state.pages)
}
#[test]
fn settings_lifecycle_preserves_tab_and_saves_after_dispatch() {
    use crossterm::event::KeyCode::*;
    let mut state = State::default();
    state.pages.active = Domain::Services;
    let path = std::env::temp_dir().join(format!("taskmgr-dispatch-{}.toml", std::process::id()));
    let action = lookup(&state, F(3)).unwrap();
    assert_eq!(state.dispatch(action, false), Effect::Settings);
    state.open_settings(Some(&path)).unwrap();
    for code in [Right, Enter, Char('q'), Esc] {
        let action = lookup(&state, code).unwrap();
        assert_eq!(state.dispatch(action, false), Effect::Redraw);
        assert!(state.pages.settings.is_some());
        assert_eq!(state.pages.active, Domain::Services);
    }
    let back = lookup(&state, Esc).unwrap();
    assert_eq!(state.dispatch(back, false), Effect::Redraw);
    assert!(state.pages.settings.is_none());
    assert_eq!(state.pages.active, Domain::Services);
    assert_eq!(
        lookup(&state, Tab),
        Some(Action::Select(crate::ui::Tab::Startup))
    );
    state.open_settings(Some(&path)).unwrap();
    for code in [Down, Enter, Right, Esc, Enter, Right] {
        let action = lookup(&state, code).unwrap();
        assert_eq!(state.dispatch(action, false), Effect::Redraw);
    }
    let action = lookup(&state, Enter).unwrap();
    assert!(!path.exists());
    assert_eq!(state.dispatch(action, false), Effect::Reload);
    assert_eq!(
        crate::config::Settings::load(Some(&path), true).theme,
        "amber"
    );
    std::fs::write(&path, "# external change").unwrap();
    for code in [Enter, Right, Enter] {
        let action = lookup(&state, code).unwrap();
        assert_eq!(state.dispatch(action, false), Effect::Redraw);
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "# external change");
    std::fs::remove_file(path).unwrap();
}

fn kill(state: &State) -> Action {
    lookup(state, crossterm::event::KeyCode::Char('x')).unwrap()
}

fn process(instance: u64) -> ProcessRow {
    let key = ProcessKey {
        pid: 100,
        start_time: 25,
    };
    ProcessRow {
        user: None,
        parent: None,
        key,
        name: format!("demo-{instance}"),
        cpu_percent: None,
        metrics: Default::default(),
        memory_bytes: 1,
        can_terminate: true,
        instance: Some(instance),
        exited: false,
    }
}

fn frame(instance: u64) -> Snapshot {
    let row = process(instance);
    Snapshot {
        processes: crate::collect::DomainView {
            data: Some(vec![row].into()),
            state: SampleState::Ready,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn draw(state: &mut State, snapshot: Snapshot, width: u16) {
    let mut term = test_terminal(width, 16);

    let ctx = PageCtx {
        confirm: state.pending.as_ref().map(Pending::dialog),
        termination: "请求终止",
        ..PageCtx::test(&snapshot)
    };
    state.pages.show(&mut term, &ctx);
    state.displayed = snapshot;
}

fn render_snapshot(state: &mut State, snapshot: &Snapshot, width: u16) -> String {
    state.displayed = snapshot.clone();
    let mut term = test_terminal(width, 12);
    state
        .pages
        .show(&mut term, &PageCtx::test(&state.displayed));
    term.backend().to_string()
}

fn displayed_target(state: &State) -> ProcessTarget {
    state
        .pages
        .processes
        .selected(&state.displayed)
        .unwrap()
        .target()
        .unwrap()
}

fn click_control(state: &mut State, expected: crate::ui::Control, readonly: bool) -> Effect {
    use crate::ui::testing::mouse;
    use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
    let control = (0..26)
        .flat_map(|y| (0..220).map(move |x| mouse(Down(Left), x, y)))
        .filter_map(|event| state.pages.shortcut(event))
        .find(|&control| control == expected)
        .unwrap();
    let action = crate::app::keymap::click(control, state.pending.is_some(), &state.pages).unwrap();
    state.dispatch(action, readonly)
}

#[test]
fn mouse_always_confirms_and_preserves_the_displayed_process() {
    use crate::{config::keys::Binding, ui::Control::*};
    let mut state = State {
        skip_confirmation: true,
        ..Default::default()
    };
    draw(&mut state, frame(1), 220);
    let original = displayed_target(&state);
    assert_eq!(
        click_control(&mut state, Key(Binding::Kill), false),
        Effect::Redraw
    );
    assert!(state.pending.is_some());
    draw(&mut state, frame(2), 80);
    assert_eq!(click_control(&mut state, Cancel, false), Effect::Redraw);
    assert!(state.pending.is_none());
    draw(&mut state, frame(1), 220);
    press(&mut state, crossterm::event::KeyCode::Home);
    draw(&mut state, frame(1), 220);
    assert_eq!(
        click_control(&mut state, Key(Binding::Kill), false),
        Effect::Redraw
    );
    draw(&mut state, frame(2), 10);
    assert!(!state.pages.confirm_visible());
    draw(&mut state, frame(2), 80);
    assert_eq!(
        click_control(&mut state, Accept, false),
        Effect::Submit(Request::Processes(vec![original]))
    );
    assert!(state.pending.is_none());
}

#[test]
fn readonly_cancel_and_stale_or_protected_targets_never_submit() {
    let mut state = State::default();
    draw(&mut state, frame(1), 80);
    assert!(matches!(
        state.dispatch(kill(&state), true),
        Effect::Notice(_)
    ));
    assert!(state.pending.is_none());
    state.dispatch(kill(&state), false);
    state.dispatch(Action::Cancel, false);
    assert!(state.pending.is_none());
    state.displayed.processes.state = SampleState::Stopped;
    assert!(matches!(
        state.dispatch(kill(&state), false),
        Effect::Notice(_)
    ));
    let mut state = State {
        skip_confirmation: true,
        ..Default::default()
    };
    draw(&mut state, frame(1), 80);
    assert!(matches!(
        state.dispatch(kill(&state), true),
        Effect::Notice(_)
    ));
    assert!(matches!(
        state.dispatch(kill(&state), false),
        Effect::Submit(Request::Processes(_))
    ));
    assert!(state.pending.is_none());
    let mut protected = frame(1);
    std::sync::Arc::make_mut(protected.processes.data.as_mut().unwrap())[0].can_terminate = false;
    draw(&mut state, protected, 80);
    assert!(matches!(
        state.dispatch(kill(&state), false),
        Effect::Notice(_)
    ));
}

fn family(n: u32) -> Snapshot {
    let mut snapshot = frame(1);
    let rows = std::sync::Arc::make_mut(snapshot.processes.data.as_mut().unwrap());
    for i in 1..=n {
        let mut child = rows[0].clone();
        child.key.pid += i;
        child.parent = Some(100);
        rows.push(child)
    }
    snapshot
}

fn press(state: &mut State, code: crossterm::event::KeyCode) -> Effect {
    let action = lookup(state, code).unwrap();
    state.dispatch(action, false)
}

#[test]
fn freezes_hidden_children_and_rejects_unverifiable_batches() {
    use crossterm::event::KeyCode::Char;
    let mut state = State::default();
    let original = family(1);
    let expected = original
        .processes
        .data
        .as_ref()
        .unwrap()
        .iter()
        .rev()
        .map(|r| r.target().unwrap())
        .collect();
    draw(&mut state, original.clone(), 80);
    for key in ['t', ' '] {
        press(&mut state, Char(key));
    }
    draw(&mut state, original, 80);
    press(&mut state, Char('X'));
    assert!(matches!(
        state.pending.as_ref().unwrap().dialog(),
        Dialog::Process(_, Some(2))
    ));
    draw(&mut state, family(2), 80);
    assert_eq!(
        press(&mut state, Char('y')),
        Effect::Submit(Request::Processes(expected))
    );
    let mut protected = family(1);
    std::sync::Arc::make_mut(protected.processes.data.as_mut().unwrap())[1].can_terminate = false;
    draw(&mut state, protected, 80);
    assert!(matches!(press(&mut state, Char('X')), Effect::Notice(_)));
    assert!(state.pending.is_none());
}

#[test]
fn filter_completion_stays_in_the_editor_until_applied() {
    use crossterm::event::KeyCode::*;
    let mut state = State::default();
    let data = family(1);
    draw(&mut state, data.clone(), 100);
    for key in [Char('f'), Char('p'), Down] {
        press(&mut state, key);
    }
    assert!(render_snapshot(&mut state, &data, 100).contains("p▏pid=  Tab ↑↓"));
    for key in [Up, Tab, Char('9')] {
        press(&mut state, key);
    }
    assert!(render_snapshot(&mut state, &data, 79).contains("pid=9▏"));
    assert!(state.pages.processes.selected(&state.displayed).is_some());
    press(&mut state, Enter);
    assert!(state.pages.processes.selected(&state.displayed).is_none());
}

#[test]
fn clicking_a_suggestion_fills_the_draft_without_applying_it() {
    use crate::ui::testing::mouse;
    use crossterm::event::{KeyCode::*, MouseButton, MouseEventKind};
    let mut state = State::default();
    let data = family(1);
    draw(&mut state, data.clone(), 60);
    press(&mut state, Char('f'));
    press(&mut state, Char('p'));
    draw(&mut state, data.clone(), 60);
    let event = mouse(MouseEventKind::Down(MouseButton::Left), 3, 13);
    let button = state.pages.shortcut(event).unwrap();
    let action = crate::app::keymap::click(button, false, &state.pages).unwrap();
    state.dispatch(action, false);
    assert!(render_snapshot(&mut state, &data, 60).contains("ppid=▏"));
    press(&mut state, Esc);
    press(&mut state, Char('f'));
    assert!(render_snapshot(&mut state, &data, 60).contains("▏pid="));
}

#[test]
fn filter_captures_global_and_destructive_shortcuts() {
    use crossterm::event::KeyCode::*;
    let mut state = State::default();
    draw(&mut state, family(1), 80);
    for key in ['f', 'q', 'X', 'x', 'r'] {
        assert_eq!(press(&mut state, Char(key)), Effect::Redraw);
    }
    assert!(state.pending.is_none());
    press(&mut state, Enter);
    assert!(state.pages.processes.selected(&state.displayed).is_none());
    press(&mut state, Esc);
    press(&mut state, Home);
    assert!(state.pages.processes.selected(&state.displayed).is_some());
}

#[test]
fn listing_actions_require_ready_data_and_visible_frozen_target() {
    use crossterm::event::KeyCode::Char;
    let mut state = State::default();
    for change in [
        Change::Service {
            name: "demo.service".into(),
            start: false,
        },
        Change::Startup {
            id: "demo.desktop".into(),
            enable: true,
            revision: 42,
        },
    ] {
        state.pages.active = change.domain();
        let mut snapshot = Snapshot::default();
        let view = if state.pages.active == Domain::Services {
            &mut snapshot.services
        } else {
            &mut snapshot.startup
        };
        view.state = SampleState::Ready;
        view.data = Some(
            vec![crate::core::Entry {
                name: "demo".into(),
                status: "".into(),
                detail: String::new(),
                change: Some(change.clone()),
            }]
            .into(),
        );
        draw(&mut state, snapshot.clone(), 80);
        use crate::{config::keys::Binding, ui::Control};
        let binding = if state.pages.active == Domain::Services {
            Binding::Service
        } else {
            Binding::Startup
        };
        state.skip_confirmation = true;
        assert_eq!(
            click_control(&mut state, Control::Key(binding), false),
            Effect::Redraw
        );
        draw(&mut state, Snapshot::default(), 80);
        assert_eq!(
            click_control(&mut state, Control::Accept, false),
            Effect::Submit(Request::Change(change.clone()))
        );
        state.skip_confirmation = false;
        draw(&mut state, snapshot.clone(), 80);
        let toggle = lookup(&state, Char(' ')).unwrap();
        assert!(matches!(state.dispatch(toggle, true), Effect::Notice(_)));
        assert!(state.pending.is_none());
        press(&mut state, Char(' '));
        draw(&mut state, Snapshot::default(), 10);
        assert_eq!(press(&mut state, Char('y')), Effect::Redraw);
        draw(&mut state, Snapshot::default(), 80);
        assert_eq!(
            press(&mut state, Char('y')),
            Effect::Submit(Request::Change(change))
        );
        snapshot.services.state = SampleState::Stopped;
        snapshot.startup.state = SampleState::Failed(crate::core::SourceError::Denied);
        draw(&mut state, snapshot, 80);
        assert!(matches!(press(&mut state, Char(' ')), Effect::Notice(_)));
        assert!(state.pending.is_none());
    }
}

#[test]
fn system_info_shares_performance_navigation_across_layouts() {
    use crate::{
        config::keys::Binding,
        ui::{Control, Route, testing::mouse},
    };
    use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
    crate::i18n::select("zh-CN");
    let mut state = State::default();
    state.pages.switch_to(Domain::Performance);
    for (width, height) in [(112, 26), (48, 12)] {
        let mut term = test_terminal(width, height);
        for target in [Domain::System, Domain::Performance] {
            state
                .pages
                .show(&mut term, &PageCtx::test(&state.displayed));
            click_control(&mut state, Control::Key(Binding::ToggleSystem), false);
            assert_eq!(state.pages.active, target);
        }
        assert!(state.pages.route(Route::Back));
        assert_eq!(state.pages.active, Domain::System);
        let mut small = test_terminal(27, 5);
        state
            .pages
            .show(&mut small, &PageCtx::read_only(&state.displayed));
        let buf = small.backend().buffer();
        let x = (0..27).find(|&x| buf[(x, 0)].symbol() == "进").unwrap();
        assert!(state.pages.select_tab(mouse(Down(Left), x, 0)));
        assert_eq!(state.pages.active, Domain::Processes);
        assert!(state.pages.switch_to(Domain::Performance));
    }
}

#[test]
fn tab_navigation_and_shared_tabs_keep_selection_and_filters() {
    crate::i18n::select("zh-CN");
    use crate::core::Entry;
    use crossterm::event::KeyCode::{Char, Enter, Esc};

    {
        use crossterm::event::KeyCode::{BackTab, Char, Down, Tab as Next};
        let mut state = State::default();
        let snapshot = family(2);
        draw(&mut state, snapshot.clone(), 80);
        press(&mut state, Down);
        let selected = displayed_target(&state);
        assert_eq!(selected.key.pid, 101);

        for (key, target) in [
            (Next, Domain::Performance),
            (Char('i'), Domain::System),
            (Next, Domain::Services),
            (Next, Domain::Startup),
            (Next, Domain::Network),
            (Next, Domain::History),
        ] {
            assert_eq!(press(&mut state, key), Effect::Redraw);
            assert_eq!(state.pages.active, target);
        }
        // Tab moves cleanly from History into Settings without trapping focus.
        assert_eq!(press(&mut state, Next), Effect::Settings);
        state
            .open_settings(Some("src/config/default.toml".as_ref()))
            .unwrap();
        for (key, target) in [(Next, Domain::Processes), (BackTab, Domain::History)] {
            if state.pages.settings.is_none() {
                assert_eq!(
                    press(&mut state, crossterm::event::KeyCode::F(3)),
                    Effect::Settings
                );
                state
                    .open_settings(Some("src/config/default.toml".as_ref()))
                    .unwrap();
            }
            assert_eq!(press(&mut state, key), Effect::Redraw);
            assert!(state.pages.settings.is_none());
            assert_eq!(state.pages.active, target);
            draw(&mut state, snapshot.clone(), 80);
            if target == Domain::Processes {
                assert_eq!(displayed_target(&state), selected);
            } else {
                assert_eq!(
                    lookup(&state, Char(' ')),
                    Some(crate::app::keymap::Action::Navigate(
                        crate::ui::PageAction::History(crate::ui::HistoryAction::FollowLatest)
                    ))
                );
            }
        }
    }

    let mut state = State::default();
    let mut snapshot = Snapshot::default();
    let change = Change::Service {
        name: "second.service".into(),
        start: true,
    };
    let rows = vec![
        Entry {
            name: "first".into(),
            status: "active".into(),
            detail: "other".into(),
            change: None,
        },
        Entry {
            name: "second".into(),
            status: "idle".into(),
            detail: "QR Demo".into(),
            change: None,
        },
    ];
    let startup = Change::Startup {
        id: "second.desktop".into(),
        enable: true,
        revision: 42,
    };
    for (view, action) in [
        (&mut snapshot.services, change.clone()),
        (&mut snapshot.startup, startup.clone()),
    ] {
        let mut entries = rows.clone();
        entries[1].change = Some(action);
        view.data = Some(entries.into());
        view.state = SampleState::Ready;
    }
    let render = |state: &mut State| render_snapshot(state, &snapshot, 100);
    for (tab, expected) in [(Domain::Services, &change), (Domain::Startup, &startup)] {
        state.pages.active = tab;
        assert!(render(&mut state).contains("f 过滤"));
        for c in "fqr d".chars() {
            assert_eq!(press(&mut state, Char(c)), Effect::Redraw);
        }
        assert!(state.pages.editing());
        assert!(render(&mut state).contains("Enter 应用"));
        press(&mut state, Enter);
        let filtered = render(&mut state);
        assert!(filtered.contains("second") && !filtered.contains("first"));
        press(&mut state, Char('f'));
        press(&mut state, Char('x'));
        press(&mut state, Esc);
        assert!(!render(&mut state).contains("first"));
        press(&mut state, Char(' '));
        assert!(matches!(&state.pending,Some(Pending::Change(target)) if target==expected));
        press(&mut state, Esc);
        press(&mut state, Esc);
        assert!(render(&mut state).contains("first"));
    }
}

#[test]
fn remapped_keys_drive_hints_header_filter_and_modal() {
    crate::i18n::select("zh-CN");
    use crate::config::keys::Keys;
    use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers};
    let config = r#"
        [global]
        help="F1"
        refresh=["Ctrl+r","F6"]
        reload="F8"
        [list]
        filter="/"
        clear="F4"
        [header]
        toggle="F2"
        sort="Enter"
        left="h"
        right="l"
        [processes]
        kill="Alt+k"
    "#
    .parse::<toml::Table>()
    .unwrap();
    let mut invalid = vec![];
    Keys::parse(Some(&toml::Value::Table(config)), &mut invalid).install();
    assert!(invalid.is_empty(), "{invalid:?}");
    let mut state = State::default();
    let snapshot = frame(1);
    let render = |state: &mut State| render_snapshot(state, &snapshot, 160);
    let text = render(&mut state);
    for label in ["/ 过滤", "F2 表头", "Alt+k 结束", "F1 帮助"] {
        assert!(text.contains(label), "{label} in {text}");
    }
    press(&mut state, F(1));
    render(&mut state);
    press(&mut state, End);
    let menu = render(&mut state);
    assert!(menu.contains("Ctrl+r/F6") && menu.contains("F8") && menu.contains("重载"));
    press(&mut state, Esc);
    for code in [Char('?'), Char('f'), Char('x'), Delete, Char('r'), F(5)] {
        assert_eq!(lookup(&state, code), None);
    }
    assert_eq!(press(&mut state, F(6)), Effect::Refresh);
    press(&mut state, F(2));
    let header = render(&mut state);
    assert!(
        header.contains("Enter 排序")
            && header.contains("h/l 选择列")
            && header.contains("F4 返回")
    );
    let kill = KeyEvent::new(Char('k'), KeyModifiers::ALT);
    let map = |state: &State, event| {
        crate::app::keymap::map(event, state.pending.is_some(), &state.pages)
    };
    assert_eq!(map(&state, kill), None);
    assert_eq!(lookup(&state, Char('X')), None);
    press(&mut state, F(4));
    press(&mut state, Char('/'));
    assert!(state.pages.editing());
    assert_eq!(map(&state, kill), None);
    assert_eq!(lookup(&state, F(8)), None);
    press(&mut state, Char('q'));
    press(&mut state, Enter);
    assert!(render(&mut state).contains("F4 清除"));
    press(&mut state, F(4));
    press(&mut state, Home);
    render(&mut state);
    state.dispatch(map(&state, kill).unwrap(), false);
    assert!(state.pending.is_some());
    assert_eq!(map(&state, kill), None);
    assert_eq!(lookup(&state, F(8)), Some(Action::Reload));
    assert_eq!(press(&mut state, Esc), Effect::Redraw);
    assert!(state.pending.is_none());
}

#[test]
fn sampled_target_stays_bound_through_redraw_and_command_execution() {
    use crate::{
        collect::{Sampler, Store},
        commands::{CommandDone, Executor},
        core::{SourceError, Termination},
        sources::{ProcessControl, ProcessDemand, ProcessSource},
    };
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    struct Fake(u64);
    impl ProcessSource for Fake {
        fn sample(&mut self, demand: ProcessDemand) -> Result<Vec<ProcessRow>, SourceError> {
            assert!(matches!(demand, ProcessDemand::List));
            Ok(vec![process(self.0)])
        }
    }
    impl ProcessControl for Fake {
        fn terminate(
            &mut self,
            target: &ProcessTarget,
            _: Instant,
        ) -> Result<Termination, SourceError> {
            Ok(if target.instance == self.0 {
                Termination::Exited
            } else {
                Termination::Skipped
            })
        }
    }

    let store = Arc::new(Store::default());
    let mut state = State::default();
    let render = |state: &mut State, instance| {
        Sampler::sample_once(&store, move || Fake(instance));
        let mut snapshot = std::mem::take(&mut state.displayed);
        assert!(store.update_frame(&mut snapshot, Domain::Processes, Duration::ZERO));
        draw(state, snapshot, 100);
    };
    render(&mut state, 1);
    let original = displayed_target(&state);
    assert_eq!(state.dispatch(kill(&state), false), Effect::Redraw);
    render(&mut state, 2);
    let replacement = &state.displayed.processes.data.as_ref().unwrap()[0];
    assert_eq!(replacement.key, original.key);
    assert_eq!(replacement.instance, Some(2));
    assert!(state.pages.processes.selected(&state.displayed).is_none());
    draw(&mut state, frame(2), 10);
    assert_eq!(state.dispatch(Action::Confirm, false), Effect::Redraw);
    draw(&mut state, frame(2), 80);
    let Effect::Submit(Request::Processes(targets)) = state.dispatch(Action::Confirm, false) else {
        panic!("confirmation must submit the original target");
    };
    assert!(state.pending.is_none());
    assert_eq!(state.dispatch(Action::Confirm, false), Effect::Redraw);
    let done = Executor::execute_processes(targets, || Fake(2));
    assert!(
        matches!(done, CommandDone::Processes(results) if results == [(original, Ok(Termination::Skipped))])
    );
}

#[test]
fn help_is_modal_and_runs_only_the_selected_action() {
    use crate::{config::keys::Binding as B, ui::Control::Key};
    use crossterm::event::KeyCode::*;
    let mut state = State {
        skip_confirmation: true,
        ..Default::default()
    };
    draw(&mut state, frame(1), 80);
    press(&mut state, Char('?'));
    draw(&mut state, frame(1), 80);
    assert_eq!(lookup(&state, Char('x')), None);
    assert_eq!(lookup(&state, Tab), None);
    assert_eq!(press(&mut state, Enter), Effect::Redraw);
    assert!(state.pages.editing());
    press(&mut state, Esc);
    draw(&mut state, frame(1), 80);
    click_control(&mut state, Key(B::Help), false);
    draw(&mut state, frame(1), 80);
    assert_eq!(
        click_control(&mut state, Key(B::KillTree), false),
        Effect::Redraw
    );
    assert!(state.pending.is_some());
    assert!(state.pages.help.is_none());
    assert_eq!(lookup(&state, Char('?')), None);

    {
        use crate::ui::Route;
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let key = |state: &State, code| {
            crate::app::keymap::map(
                KeyEvent::new(code, KeyModifiers::ALT),
                state.pending.is_some(),
                &state.pages,
            )
        };
        let mut state = State::default();
        state.pages.switch_to(Domain::Network);
        let back = key(&state, KeyCode::Left).unwrap();
        assert_eq!(back, Action::Route(Route::Back));
        state.dispatch(back, false);
        draw(&mut state, frame(1), 80);
        assert_eq!(state.pages.active, Domain::Processes);
        assert_eq!(
            key(&state, KeyCode::Right),
            Some(Action::Route(Route::Forward))
        );
        for code in [KeyCode::Char('f'), KeyCode::Char('?')] {
            state.dispatch(lookup(&state, code).unwrap(), false);
            draw(&mut state, frame(1), 80);
            assert_eq!(key(&state, KeyCode::Right), None);
            state.dispatch(lookup(&state, KeyCode::Esc).unwrap(), false);
        }
        state.dispatch(kill(&state), false);
        draw(&mut state, frame(1), 16);
        assert!(state.pending.is_some());
        assert_eq!(key(&state, KeyCode::Right), None);
        state.dispatch(Action::Cancel, false);
        state.dispatch(key(&state, KeyCode::Right).unwrap(), false);
        assert_eq!(state.pages.active, Domain::Network);
    }
}

#[test]
fn enter_inspects_and_escape_restores_selection_across_refresh() {
    use crossterm::event::KeyCode::{Down, Enter, Esc};
    let mut state = State::default();
    draw(&mut state, family(2), 80);
    press(&mut state, Down);
    let selected = displayed_target(&state);
    press(&mut state, Enter);
    assert!(state.pages.processes.inspecting());
    assert_eq!(state.pages.processes.inspection().0, Some(selected));
    let mut next = family(2);
    std::sync::Arc::make_mut(next.processes.data.as_mut().unwrap()).remove(0);
    draw(&mut state, next.clone(), 48);
    press(&mut state, Esc);
    draw(&mut state, next, 80);
    assert!(!state.pages.processes.inspecting());
    assert_eq!(displayed_target(&state), selected);
}

#[test]
fn inspector_confirms_only_the_displayed_process() {
    use crossterm::event::KeyCode::*;
    let mut state = State::default();
    draw(&mut state, family(2), 80);
    let target = displayed_target(&state);
    press(&mut state, Enter);
    draw(&mut state, family(2), 80);
    assert_eq!(lookup(&state, Char('X')), None);
    assert_eq!(press(&mut state, Char('x')), Effect::Redraw);
    draw(&mut state, family(2), 80);
    assert!(state.pages.confirm_visible());
    assert_eq!(
        press(&mut state, Char('y')),
        Effect::Submit(Request::Processes(vec![target]))
    );
}

mod process_safety;

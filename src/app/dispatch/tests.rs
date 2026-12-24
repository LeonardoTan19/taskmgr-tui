use super::*;
use crate::{
    collect::SampleState,
    core::{Change, ProcessKey, ProcessRow, ProcessTarget},
    ui::{Dialog, PageCtx, Tab},
};
use ratatui::{Terminal, backend::TestBackend};

fn lookup(state: &State, code: crossterm::event::KeyCode) -> Option<Action> {
    crate::app::keymap::map(code.into(), state.pending.is_some(), &state.pages)
}
#[test]
fn settings_preserve_monitoring_tab_and_capture_navigation() {
    use crossterm::event::KeyCode::*;
    let mut state = State::default();
    state.pages.active = crate::ui::Tab::Services;
    let path = std::env::temp_dir().join(format!("taskmgr-overlay-{}.toml", std::process::id()));
    let action = lookup(&state, F(3)).unwrap();
    assert_eq!(state.dispatch(action, false), Effect::Settings);
    state.open_settings(Some(&path)).unwrap();
    for code in [Tab, Enter, Char('q'), Esc] {
        let action = lookup(&state, code).unwrap();
        assert_eq!(state.dispatch(action, false), Effect::Redraw);
        assert!(state.pages.settings.is_some());
        assert_eq!(state.pages.active, crate::ui::Tab::Services);
    }
    let back = lookup(&state, Esc).unwrap();
    assert_eq!(state.dispatch(back, false), Effect::Redraw);
    assert!(state.pages.settings.is_none());
    assert_eq!(state.pages.active, crate::ui::Tab::Services);
    assert_eq!(
        lookup(&state, Tab),
        Some(Action::Route(crate::ui::Route::Next))
    );
}

fn kill(state: &State) -> Action {
    lookup(state, crossterm::event::KeyCode::Char('x')).unwrap()
}
#[test]
fn settings_write_only_after_dispatch_and_reload_only_on_success() {
    use crossterm::event::KeyCode::*;
    let path = std::env::temp_dir().join(format!("taskmgr-dispatch-{}.toml", std::process::id()));
    let mut state = State::default();
    state.open_settings(Some(&path)).unwrap();
    for code in [Right, Right, Right, Right, Down, Enter, Right] {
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
    let mut term = Terminal::new(TestBackend::new(width, 16)).unwrap();

    term.draw(|f| {
        state.pages.draw(
            f,
            &PageCtx {
                snapshot: &snapshot,
                confirm: state.pending.as_ref().map(Pending::dialog),
                message: None,
                readonly: false,
                recording: None,
                termination: "请求终止",
            },
        )
    })
    .unwrap();
    state.displayed = snapshot;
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
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let event = (0..16)
        .flat_map(|row| {
            (0..220).map(move |column| MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: crossterm::event::KeyModifiers::NONE,
            })
        })
        .find(|&event| state.pages.shortcut(event) == Some(expected))
        .unwrap();
    let control = state.pages.shortcut(event).unwrap();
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
    for readonly in [true, false] {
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
        let effect = click_control(&mut state, Accept, readonly);
        if readonly {
            assert!(matches!(effect, Effect::Notice(_)));
        } else {
            assert_eq!(effect, Effect::Submit(Request::Processes(vec![original])));
        }
        assert!(state.pending.is_none());
    }
}

#[test]
fn confirmation_uses_displayed_instance_even_after_same_second_reuse() {
    let mut state = State::default();
    draw(&mut state, frame(1), 80);
    let original = displayed_target(&state);
    let next = frame(2);
    assert_eq!(state.dispatch(kill(&state), false), Effect::Redraw);
    draw(&mut state, next.clone(), 10);
    assert_eq!(state.dispatch(Action::Confirm, false), Effect::Redraw);
    draw(&mut state, next, 80);
    assert_eq!(
        state.dispatch(Action::Confirm, false),
        Effect::Submit(Request::Processes(vec![original]))
    );
    assert!(state.pending.is_none());
    assert_eq!(state.dispatch(Action::Confirm, false), Effect::Redraw);
}

#[test]
fn switching_tabs_preserves_a_noninitial_process_selection() {
    use crossterm::event::KeyCode::{BackTab, Down, Tab as Next};
    let mut state = State::default();
    let snapshot = family(2);
    draw(&mut state, snapshot.clone(), 80);
    press(&mut state, Down);
    let selected_pid = |s: &State| s.pages.processes.selected(&s.displayed).unwrap().key.pid;
    assert_eq!(selected_pid(&state), 101);
    press(&mut state, Next);
    draw(&mut state, snapshot.clone(), 80);
    assert_eq!(state.pages.active, Tab::Performance);
    press(&mut state, BackTab);
    draw(&mut state, snapshot, 80);
    assert_eq!(state.pages.active, Tab::Processes);
    assert_eq!(selected_pid(&state), 101);
}

#[test]
fn confirmation_blocks_tab_switching() {
    let mut state = State::default();
    draw(&mut state, frame(1), 80);
    state.dispatch(kill(&state), false);
    assert!(state.pending.is_some());
    state.dispatch(Action::Route(crate::ui::Route::Next), false);
    assert_eq!(state.pages.active, Tab::Processes);
}

#[test]
fn readonly_cancel_and_stale_frame_never_submit() {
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
fn tabs_cycle_both_ways_and_network_and_sessions_are_read_only() {
    use crossterm::event::KeyCode;
    let mut state = State::default();
    for tab in [
        Tab::Performance,
        Tab::Services,
        Tab::Startup,
        Tab::Sessions,
        Tab::Network,
        Tab::Processes,
    ] {
        press(&mut state, KeyCode::Tab);
        assert_eq!(state.pages.active, tab);
    }
    press(&mut state, KeyCode::BackTab);
    assert_eq!(state.pages.active, Tab::Network);
    assert!(lookup(&state, KeyCode::Char(' ')).is_none());
    press(&mut state, KeyCode::BackTab);
    assert_eq!(state.pages.active, Tab::Sessions);
    assert!(lookup(&state, KeyCode::Char(' ')).is_none());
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
        let view = if state.pages.active == Tab::Services {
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
        let binding = if state.pages.active == Tab::Services {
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
fn shared_tabs_and_filters_keep_the_visible_target() {
    crate::i18n::select("zh-CN");
    use crate::core::Entry;
    use crossterm::event::KeyCode::{Char, Enter, Esc};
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
        (&mut snapshot.services, Some(change.clone())),
        (&mut snapshot.startup, Some(startup.clone())),
        (&mut snapshot.sessions, None),
    ] {
        let mut entries = rows.clone();
        entries[1].change = action;
        view.data = Some(entries.into());
        view.state = SampleState::Ready;
    }
    let render = |state: &mut State| {
        let mut term = Terminal::new(TestBackend::new(100, 12)).unwrap();
        term.draw(|frame| {
            state.pages.draw(
                frame,
                &PageCtx {
                    snapshot: &snapshot,
                    readonly: false,
                    confirm: None,
                    message: None,
                    recording: None,
                    termination: "",
                },
            )
        })
        .unwrap();
        state.displayed = snapshot.clone();
        term.backend().to_string()
    };
    for tab in crate::ui::Tab::ORDER {
        state.pages.active = tab;
        let text = render(&mut state);
        for label in [
            "进程",
            "性能",
            "服务",
            "启动项",
            "登录会话",
            "? 帮助",
            "q 退出",
        ] {
            assert!(text.contains(label), "{label} missing in {text}");
        }
        assert!(!text.contains("taskmgr-tui"));
        assert!(lookup(&state, Char('/')).is_none());
    }
    for (tab, expected) in [
        (Tab::Services, Some(&change)),
        (Tab::Startup, Some(&startup)),
        (Tab::Sessions, None),
    ] {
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
        if let Some(expected) = expected {
            press(&mut state, Char(' '));
            assert!(matches!(&state.pending,Some(Pending::Change(target)) if target==expected));
            press(&mut state, Esc);
        }
        press(&mut state, Esc);
        assert!(render(&mut state).contains("first"));
    }
}

#[test]
fn disabled_confirmation_still_validates_targets_and_readonly() {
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
        [processes]
        header="F2"
        sort="Enter"
        kill="Alt+k"
        left="h"
        right="l"
    "#
    .parse::<toml::Table>()
    .unwrap();
    let mut invalid = vec![];
    Keys::parse(Some(&toml::Value::Table(config)), &mut invalid).install();
    assert!(invalid.is_empty(), "{invalid:?}");
    let mut state = State::default();
    let snapshot = frame(1);
    let render = |state: &mut State| {
        let mut term = Terminal::new(TestBackend::new(160, 12)).unwrap();
        term.draw(|frame| {
            state.pages.draw(
                frame,
                &PageCtx {
                    snapshot: &snapshot,
                    readonly: false,
                    message: None,
                    confirm: None,
                    recording: None,
                    termination: "",
                },
            )
        })
        .unwrap();
        state.displayed = snapshot.clone();
        term.backend().to_string()
    };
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
        assert!(store.update_frame(&mut snapshot, Tab::Processes, Duration::ZERO));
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
    let Effect::Submit(Request::Processes(targets)) = state.dispatch(Action::Confirm, false) else {
        panic!("confirmation must submit the original target");
    };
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
}

#[test]
fn history_keys_are_isolated_from_editors_help_and_confirmation() {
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
    state.pages.switch_to(Tab::Network);
    let back = key(&state, KeyCode::Left).unwrap();
    assert_eq!(back, Action::Route(Route::Back));
    state.dispatch(back, false);
    draw(&mut state, frame(1), 80);
    assert_eq!(state.pages.active, Tab::Processes);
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
    assert_eq!(state.pages.active, Tab::Network);
}

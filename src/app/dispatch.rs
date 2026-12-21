use crate::i18n::tr;
use crate::{
    collect::{SampleState, Snapshot},
    commands::{CommandDone, Request, SubmitError},
    core::{Change, ProcessRow, ProcessTarget, Termination},
    ui::{Dialog, PageCtx, PageIntent, Pages},
};

use super::keymap::Action;

/// Input uses the last drawn snapshot before the next frame update. A pending
/// action additionally keeps its own row across an arbitrary number of frames.
#[derive(Default)]
pub(super) struct State {
    pub recording: Option<crate::record::Recorder>,
    pub pages: Pages,
    pub displayed: Snapshot,
    pub skip_confirmation: bool,
    pub pending: Option<Pending>,
}

pub(super) enum Pending {
    Change(Change),
    Process {
        root: ProcessRow,
        targets: Vec<ProcessTarget>,
        tree: bool,
    },
}

impl Pending {
    pub fn dialog(&self) -> Dialog<'_> {
        match self {
            Self::Process {
                root,
                tree,
                targets,
            } => Dialog::Process(root, tree.then_some(targets.len())),
            Self::Change(change) => Dialog::Change(change),
        }
    }
    fn request(self) -> Request {
        match self {
            Self::Process { targets, .. } => Request::Processes(targets),
            Self::Change(change) => Request::Change(change),
        }
    }
}

impl Request {
    pub(super) fn message(&self) -> String {
        match self {
            Self::Processes(targets) => msg!(
                "status.wait",
                pid = targets.last().expect("confirmed root").key.pid
            ),
            Self::Change(change) => msg!(
                "status.changing",
                action = crate::common::clean_name(&change.label())
            ),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Record { process: bool },
    Redraw,
    Quit,
    Reload,
    Language,
    Settings,
    Refresh,
    Notice(&'static str),
    Submit(Request),
}

impl State {
    fn prepare(&mut self, pending: Pending, clicked: bool) -> Effect {
        if self.skip_confirmation && !clicked {
            return Effect::Submit(pending.request());
        }
        self.pending = Some(pending);
        Effect::Redraw
    }
    pub fn dispatch(&mut self, action: Action, readonly: bool) -> Effect {
        let clicked = matches!(action, Action::Click(_));
        match action {
            Action::Record { process } => Effect::Record { process },
            Action::Reload => Effect::Reload,
            Action::Language => Effect::Language,
            Action::Settings => Effect::Settings,
            Action::SettingsClick(control) => {
                if self.pages.click_settings(control) {
                    Effect::Reload
                } else {
                    Effect::Redraw
                }
            }
            Action::SettingsKey(key) => {
                if self.pages.handle_settings(key) {
                    Effect::Reload
                } else {
                    Effect::Redraw
                }
            }
            Action::Quit => Effect::Quit,
            Action::Refresh => Effect::Refresh,
            Action::SwitchTab | Action::PreviousTab => {
                if self.pending.is_none() {
                    self.pages.active =
                        super::tabs::next(self.pages.active, action == Action::PreviousTab);
                }
                Effect::Redraw
            }
            Action::Cancel => {
                self.pending = None;
                Effect::Redraw
            }
            Action::Confirm => {
                if readonly {
                    self.pending = None;
                    return Effect::Notice(tr("error.readonly"));
                }
                if !self.pages.confirm_visible() {
                    return Effect::Redraw;
                }
                self.pending
                    .take()
                    .map_or(Effect::Redraw, |p| Effect::Submit(p.request()))
            }
            Action::Navigate(action) | Action::Click(action) => {
                if self.pending.is_some() {
                    return Effect::Redraw;
                }
                let ctx = PageCtx {
                    snapshot: &self.displayed,
                    readonly,
                    confirm: None,
                    message: None,
                    termination: "",
                };
                let Some(intent) = self.pages.handle(action, &ctx) else {
                    return Effect::Redraw;
                };
                if readonly {
                    return Effect::Notice(tr("error.readonly"));
                }
                let tree = match intent {
                    PageIntent::Terminate { tree } => tree,
                    PageIntent::Notice(text) => return Effect::Notice(text),
                    PageIntent::Change(change) => {
                        return self.prepare(Pending::Change(change), clicked);
                    }
                };
                if self.displayed.processes.state != SampleState::Ready {
                    return Effect::Notice(tr("process.wait"));
                }
                let page = &self.pages.processes;
                let Some(row) = page.selected(&self.displayed) else {
                    return Effect::Notice(tr("process.choose"));
                };
                let Some(targets) = page.targets(&self.displayed, tree) else {
                    return Effect::Notice(tr("process.denied"));
                };
                self.prepare(
                    Pending::Process {
                        root: row.clone(),
                        targets,
                        tree,
                    },
                    clicked,
                )
            }
        }
    }
}

pub(super) fn submission_message(message: String, result: Result<(), SubmitError>) -> String {
    match result {
        Ok(()) => message,
        Err(SubmitError::ReadOnly) => tr("error.readonly").into(),
        Err(SubmitError::Full) => tr("error.full").into(),
        Err(SubmitError::Closed) => tr("error.closed").into(),
    }
}

pub(super) fn result_message(done: CommandDone) -> String {
    let results = match done {
        CommandDone::Processes(results) => results,
        CommandDone::Changed(change, result) => {
            return match result {
                Ok(()) => msg!(
                    "status.done",
                    action = crate::common::clean_name(&change.label())
                ),
                Err(error) => msg!(
                    "status.failed",
                    error = error,
                    action = crate::common::clean_name(&change.label())
                ),
            };
        }
    };
    if results.len() != 1 {
        let (mut exited, mut skipped, mut cancelled, mut failed, mut timeout) = (0, 0, 0, 0, 0);
        for (_, result) in results {
            match result {
                Ok(Termination::Exited) => exited += 1,
                Ok(Termination::Skipped) => skipped += 1,
                Ok(Termination::Cancelled) => cancelled += 1,
                Err(crate::core::SourceError::Timeout) => timeout += 1,
                Err(_) => failed += 1,
            }
        }
        return msg!(
            "status.batch",
            exited = exited,
            skipped = skipped,
            cancelled = cancelled,
            failed = failed,
            timeout = timeout
        );
    }
    let (target, result) = results[0];
    let pid = target.key.pid;
    match result {
        Ok(Termination::Exited) => msg!("status.exited", pid = pid),
        Ok(Termination::Skipped) => msg!("status.skipped", pid = pid),
        Ok(Termination::Cancelled) => msg!("status.cancel", pid = pid),
        Err(error) => msg!("status.kill_error", pid = pid, error = error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::ProcessKey,
        ui::{PageCtx, Tab},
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
        let path =
            std::env::temp_dir().join(format!("taskmgr-overlay-{}.toml", std::process::id()));
        let action = lookup(&state, F(3)).unwrap();
        assert_eq!(state.dispatch(action, false), Effect::Settings);
        state.pages.open_settings(Some(&path)).unwrap();
        for code in [Tab, Enter, Char('q'), Esc] {
            let action = lookup(&state, code).unwrap();
            assert_eq!(state.dispatch(action, false), Effect::Redraw);
            assert!(state.pages.settings_open());
            assert_eq!(state.pages.active, crate::ui::Tab::Services);
        }
        let back = lookup(&state, Esc).unwrap();
        assert_eq!(state.dispatch(back, false), Effect::Redraw);
        assert!(!state.pages.settings_open());
        assert_eq!(state.pages.active, crate::ui::Tab::Services);
        assert_eq!(lookup(&state, Tab), Some(Action::SwitchTab));
    }

    fn kill(state: &State) -> Action {
        lookup(state, crossterm::event::KeyCode::Char('x')).unwrap()
    }
    fn frame(instance: u64) -> Snapshot {
        let key = ProcessKey {
            pid: 100,
            start_time: 25,
        };
        let row = ProcessRow {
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
        };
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
                    termination: "请求终止",
                },
            )
        })
        .unwrap();
        state.displayed = snapshot;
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
        let action =
            crate::app::keymap::click(control, state.pending.is_some(), &state.pages).unwrap();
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
        let original = state
            .pages
            .processes
            .selected(&state.displayed)
            .unwrap()
            .target()
            .unwrap();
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
        let original = state
            .pages
            .processes
            .selected(&state.displayed)
            .unwrap()
            .target()
            .unwrap();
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
        state.dispatch(Action::SwitchTab, false);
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
        std::sync::Arc::make_mut(protected.processes.data.as_mut().unwrap())[1].can_terminate =
            false;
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
    fn five_tabs_cycle_both_ways_and_sessions_are_read_only() {
        use crossterm::event::KeyCode;
        let mut state = State::default();
        for tab in [
            Tab::Performance,
            Tab::Services,
            Tab::Startup,
            Tab::Sessions,
            Tab::Processes,
        ] {
            press(&mut state, KeyCode::Tab);
            assert_eq!(state.pages.active, tab);
        }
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
                "Tab 切页",
                "r 刷新",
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
        std::sync::Arc::make_mut(protected.processes.data.as_mut().unwrap())[0].can_terminate =
            false;
        draw(&mut state, protected, 80);
        assert!(matches!(
            state.dispatch(kill(&state), false),
            Effect::Notice(_)
        ));
    }

    #[test]
    fn remapped_keys_drive_hints_header_filter_and_modal() {
        use crate::config::keys::Keys;
        use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers};
        let config = r#"
            [global]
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
                        termination: "",
                    },
                )
            })
            .unwrap();
            state.displayed = snapshot.clone();
            term.backend().to_string()
        };
        let text = render(&mut state);
        for label in ["/ 过滤", "F2 表头", "Alt+k 结束", "Ctrl+r 刷新", "F8 重载"] {
            assert!(text.contains(label), "{label} in {text}");
        }
        for code in [Char('f'), Char('x'), Delete, Char('r'), F(5)] {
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
}

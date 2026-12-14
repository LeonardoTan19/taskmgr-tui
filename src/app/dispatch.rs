use crate::i18n::tr;
use crate::{
    collect::{SampleState, Snapshot},
    commands::{CommandDone, Request, SubmitError},
    core::{Change, ProcessRow, ProcessTarget, Termination},
    ui::{Dialog, PageCtx, PageIntent, Pages},
};

use super::keymap::Action;

/// The displayed snapshot stays alive until its replacement is drawn. A pending
/// action additionally keeps its own row across an arbitrary number of frames.
#[derive(Default)]
pub(super) struct State {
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
    Redraw,
    Quit,
    Reload,
    Language,
    Refresh,
    Notice(&'static str),
    Submit(Request),
}

impl State {
    fn prepare(&mut self, pending: Pending) -> Effect {
        if self.skip_confirmation {
            return Effect::Submit(pending.request());
        }
        self.pending = Some(pending);
        Effect::Redraw
    }
    pub fn dispatch(&mut self, action: Action, readonly: bool) -> Effect {
        match action {
            Action::Reload => Effect::Reload,
            Action::Language => Effect::Language,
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
            Action::Navigate(action) => {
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
                        return self.prepare(Pending::Change(change));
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
                self.prepare(Pending::Process {
                    root: row.clone(),
                    targets,
                    tree,
                })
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

    fn kill(state: &State) -> Action {
        Action::Navigate(
            state
                .pages
                .binding(crossterm::event::KeyCode::Char('x'))
                .unwrap(),
        )
    }
    fn frame(instance: u64) -> Snapshot {
        let key = ProcessKey {
            pid: 100,
            start_time: 25,
        };
        let row = ProcessRow {
            parent: None,
            key,
            name: format!("demo-{instance}"),
            cpu_percent: None,
            memory_bytes: 1,
            target: Some(ProcessTarget { key, instance }),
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

    #[test]
    fn confirmation_uses_displayed_instance_even_after_same_second_reuse() {
        let mut state = State::default();
        draw(&mut state, frame(1), 80);
        let original = state
            .pages
            .processes
            .selected(&state.displayed)
            .unwrap()
            .target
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
    fn tab_switch_preserves_selection_and_is_blocked_by_confirmation() {
        let mut state = State::default();
        draw(&mut state, frame(1), 80);
        state.dispatch(Action::SwitchTab, false);
        assert!(state.pages.active == Tab::Performance);
        assert!(
            state
                .pages
                .binding(crossterm::event::KeyCode::Char('x'))
                .is_none()
        );
        assert!(state.pending.is_none());
        state.dispatch(Action::PreviousTab, false);
        state.dispatch(kill(&state), false);
        assert!(state.pending.is_some());
        state.dispatch(Action::SwitchTab, false);
        assert!(state.pages.active != Tab::Performance);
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
            child.target.as_mut().unwrap().key = child.key;
            rows.push(child)
        }
        snapshot
    }

    fn press(state: &mut State, code: crossterm::event::KeyCode) -> Effect {
        use crossterm::event::{KeyEvent, KeyModifiers};
        let action = crate::app::keymap::map(
            KeyEvent::new(code, KeyModifiers::NONE),
            state.pending.is_some(),
            &state.pages,
        )
        .unwrap();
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
            .map(|r| r.target.unwrap())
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
        std::sync::Arc::make_mut(protected.processes.data.as_mut().unwrap())[1].target = None;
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
        assert!(state.pages.binding(KeyCode::Char(' ')).is_none());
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
            let toggle = state.pages.binding(Char(' ')).unwrap();
            assert!(matches!(
                state.dispatch(Action::Navigate(toggle), true),
                Effect::Notice(_)
            ));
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
            assert!(state.pages.binding(Char('/')).is_none());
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
        std::sync::Arc::make_mut(protected.processes.data.as_mut().unwrap())[0].target = None;
        draw(&mut state, protected, 80);
        assert!(matches!(
            state.dispatch(kill(&state), false),
            Effect::Notice(_)
        ));
    }
}

use crate::{
    collect::{SampleState, Snapshot},
    commands::{CommandDone, SubmitError},
    core::{ProcessRow, ProcessTarget, Termination},
    ui::{PerformancePage, ProcessPage},
};

use super::keymap::Action;

/// The displayed snapshot stays alive until its replacement is drawn. A pending
/// action additionally keeps its own row across an arbitrary number of frames.
#[derive(Default)]
pub(super) struct State {
    pub page: ProcessPage,
    pub performance: PerformancePage,
    pub show_performance: bool,
    pub displayed: Snapshot,
    pub pending: Option<ProcessRow>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Redraw,
    Quit,
    Refresh,
    Notice(&'static str),
    Submit(ProcessTarget),
}

impl State {
    pub fn dispatch(&mut self, action: Action, readonly: bool) -> Effect {
        match action {
            Action::Quit => Effect::Quit,
            Action::Refresh => Effect::Refresh,
            Action::SwitchTab => {
                if self.pending.is_none() {
                    self.show_performance = !self.show_performance;
                }
                Effect::Redraw
            }
            Action::Navigate(movement) => {
                if self.show_performance {
                    self.performance.handle(movement);
                } else {
                    self.page.handle(movement);
                }
                Effect::Redraw
            }
            Action::Cancel => {
                self.pending = None;
                Effect::Redraw
            }
            Action::Terminate | Action::Confirm if self.show_performance => Effect::Redraw,
            Action::Terminate | Action::Confirm if readonly => {
                self.pending = None;
                Effect::Notice("只读模式，无法结束进程")
            }
            Action::Terminate => {
                if self.displayed.processes.state != SampleState::Ready {
                    return Effect::Notice("请等待进程列表刷新成功");
                }
                let Some(row) = self.page.selected(&self.displayed) else {
                    return Effect::Notice("请先选择进程");
                };
                if row.target.is_none() {
                    return Effect::Notice("目标受保护或无法可靠核验进程身份");
                }
                self.pending = Some(row.clone());
                Effect::Redraw
            }
            Action::Confirm => {
                if !self.page.confirm_visible() {
                    return Effect::Redraw;
                }
                match self.pending.take().and_then(|row| row.target) {
                    Some(target) => Effect::Submit(target),
                    None => Effect::Redraw,
                }
            }
        }
    }
}

pub(super) fn submission_message(pid: u32, result: Result<(), SubmitError>) -> String {
    match result {
        Ok(()) => format!("正在等待进程 {pid} 退出…"),
        Err(SubmitError::ReadOnly) => "只读模式，无法结束进程".into(),
        Err(SubmitError::Full) => "操作队列已满，请稍后重试".into(),
        Err(SubmitError::Closed) => "命令执行器已停止".into(),
    }
}

pub(super) fn result_message(done: CommandDone) -> String {
    let pid = done.target.key.pid;
    match done.result {
        Ok(Termination::Exited) => format!("进程 {pid} 已退出"),
        Ok(Termination::Skipped) => format!("进程 {pid} 已退出或身份已变，已跳过"),
        Ok(Termination::Cancelled) => format!("已取消结束进程 {pid}"),
        Err(error) => format!("结束进程 {pid} 失败：{error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::ProcessKey, ui::PageCtx};
    use ratatui::{Terminal, backend::TestBackend};

    fn frame(instance: u64) -> Snapshot {
        let key = ProcessKey {
            pid: 100,
            start_time: 25,
        };
        let row = ProcessRow {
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
        state.page.on_snapshot(&snapshot);
        term.draw(|f| {
            state.page.draw(
                f,
                &PageCtx {
                    snapshot: &snapshot,
                    confirm: state.pending.as_ref(),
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
            .page
            .selected(&state.displayed)
            .unwrap()
            .target
            .unwrap();
        let next = frame(2);
        assert_eq!(state.dispatch(Action::Terminate, false), Effect::Redraw);
        draw(&mut state, next.clone(), 10);
        assert_eq!(state.dispatch(Action::Confirm, false), Effect::Redraw);
        draw(&mut state, next, 80);
        assert_eq!(
            state.dispatch(Action::Confirm, false),
            Effect::Submit(original)
        );
        assert!(state.pending.is_none());
        assert_eq!(state.dispatch(Action::Confirm, false), Effect::Redraw);
    }

    #[test]
    fn tab_switch_preserves_selection_and_is_blocked_by_confirmation() {
        let mut state = State::default();
        draw(&mut state, frame(1), 80);
        state.dispatch(Action::SwitchTab, false);
        assert!(state.show_performance);
        state.dispatch(Action::Terminate, false);
        assert!(state.pending.is_none());
        state.dispatch(Action::SwitchTab, false);
        state.dispatch(Action::Terminate, false);
        assert!(state.pending.is_some());
        state.dispatch(Action::SwitchTab, false);
        assert!(!state.show_performance);
    }

    #[test]
    fn readonly_cancel_and_stale_frame_never_submit() {
        let mut state = State::default();
        draw(&mut state, frame(1), 80);
        assert!(matches!(
            state.dispatch(Action::Terminate, true),
            Effect::Notice(_)
        ));
        assert!(state.pending.is_none());
        state.dispatch(Action::Terminate, false);
        state.dispatch(Action::Cancel, false);
        assert!(state.pending.is_none());
        state.displayed.processes.state = SampleState::Stopped;
        assert!(matches!(
            state.dispatch(Action::Terminate, false),
            Effect::Notice(_)
        ));
    }
}

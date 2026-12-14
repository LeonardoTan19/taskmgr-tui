use std::{
    io,
    panic::{self, AssertUnwindSafe},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    collect::{SampleState, Sampler, Snapshot},
    commands::Executor,
    events::{self, Input},
    ui::PageCtx,
};
use ratatui::DefaultTerminal;

use super::{
    dispatch::{Effect, State, result_message, submission_message},
    keymap,
};

pub fn run(terminal: &mut DefaultTerminal, readonly: bool, termination: &str) -> io::Result<()> {
    let sampler = Sampler::start(Duration::from_secs(1))?;
    let executor = match Executor::start(readonly) {
        Ok(executor) => executor,
        Err(error) => {
            sampler.stop();
            return Err(error);
        }
    };
    // On unwind the UI is never resumed. Close both workers before the
    // terminal guard restores the screen and main reports the failure.
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        run_loop(terminal, &sampler, &executor, termination)
    }));
    executor.stop();
    sampler.stop();
    outcome.unwrap_or_else(|payload| panic::resume_unwind(payload))
}

fn changed(old: &Snapshot, new: &Snapshot) -> bool {
    old.state != new.state
        || match (&old.processes, &new.processes) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        }
}

fn run_loop(
    terminal: &mut DefaultTerminal,
    sampler: &Sampler,
    executor: &Executor,
    termination: &str,
) -> io::Result<()> {
    let mut state = State::default();
    let mut notice: Option<(String, Instant)> = None;
    let mut dirty = true;
    let mut displayed_age = None;
    loop {
        let now = Instant::now();
        if notice.as_ref().is_some_and(|(_, end)| *end <= now) {
            notice = None;
            dirty = true;
        }
        if let Some(done) = executor.try_result() {
            notice = Some((result_message(done), now + Duration::from_secs(4)));
            sampler.refresh_now();
            dirty = true;
        }

        let snapshot = sampler.frame_view();
        let age = match snapshot.state {
            SampleState::Stopped | SampleState::Failed(_) => snapshot
                .sampled_instant
                .map(|time| time.elapsed().as_secs()),
            _ => None,
        };
        if dirty || changed(&state.displayed, &snapshot) || age != displayed_age {
            state.page.on_snapshot(&snapshot);
            terminal.draw(|frame| {
                state.page.draw(
                    frame,
                    &PageCtx {
                        snapshot: &snapshot,
                        readonly: executor.is_readonly(),
                        message: notice.as_ref().map(|(text, _)| text.as_str()),
                        confirm: state.pending.as_ref(),
                        termination,
                    },
                )
            })?;
            state.displayed = snapshot;
            displayed_age = age;
            dirty = false;
        }

        let action = match events::next()? {
            Input::Tick => continue,
            Input::Resize => {
                dirty = true;
                continue;
            }
            Input::Key(key) => keymap::map(key, state.pending.is_some()),
        };
        let Some(action) = action else { continue };
        dirty = true;
        let message = match state.dispatch(action, executor.is_readonly()) {
            Effect::Quit => return Ok(()),
            Effect::Redraw => continue,
            Effect::Refresh => {
                sampler.refresh_now();
                "已请求刷新".to_owned()
            }
            Effect::Notice(text) => text.to_owned(),
            Effect::Submit(target) => submission_message(target.key.pid, executor.submit(target)),
        };
        notice = Some((message, Instant::now() + Duration::from_secs(3)));
    }
}

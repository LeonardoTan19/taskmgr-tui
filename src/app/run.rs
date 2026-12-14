use std::{
    io,
    panic::{self, AssertUnwindSafe},
    time::{Duration, Instant},
};

use crate::{
    collect::{SampleState, Sampler, SamplingPlan},
    commands::Executor,
    config::Settings,
    events::{self, Input},
    ui::PageCtx,
};
use ratatui::DefaultTerminal;

use super::{
    dispatch::{Effect, State, result_message, submission_message},
    keymap,
};

pub fn run(
    terminal: &mut DefaultTerminal,
    settings: Settings,
    termination: &str,
) -> io::Result<()> {
    let [system, processes, disks, networks, gpus] = settings.intervals;
    let sampler = Sampler::start(SamplingPlan {
        system,
        processes,
        disks,
        networks,
        gpus,
        history_points: settings.history_points,
    })?;
    let executor = match Executor::start(settings.readonly) {
        Ok(executor) => executor,
        Err(error) => {
            sampler.stop();
            return Err(error);
        }
    };
    // On unwind the UI is never resumed. Close both workers before the
    // terminal guard restores the screen and main reports the failure.
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        run_loop(terminal, &sampler, &executor, termination, settings.warning)
    }));
    executor.stop();
    sampler.stop();
    outcome.unwrap_or_else(|payload| panic::resume_unwind(payload))
}

fn run_loop(
    terminal: &mut DefaultTerminal,
    sampler: &Sampler,
    executor: &Executor,
    termination: &str,
    warning: Option<String>,
) -> io::Result<()> {
    let mut state = State::default();
    let mut notice = warning.map(|msg| (msg, Instant::now() + Duration::from_secs(6)));
    let started = Instant::now();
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

        let performance = state.show_performance;
        // Update stale ages and the moving time axis even if a source stops.
        let age = if performance
            || matches!(
                state.displayed.processes.state,
                SampleState::Stopped | SampleState::Failed(_)
            ) {
            Some(started.elapsed().as_secs())
        } else {
            None
        };
        let previous = (!dirty && age == displayed_age).then_some(&state.displayed);
        if let Some(snapshot) = sampler.frame_if_changed(previous, performance) {
            let ctx = PageCtx {
                snapshot: &snapshot,
                readonly: executor.is_readonly(),
                message: notice.as_ref().map(|(text, _)| text.as_str()),
                confirm: state.pending.as_ref(),
                termination,
            };
            if performance {
                terminal.draw(|frame| state.performance.draw(frame, &ctx))?;
            } else {
                state.page.on_snapshot(&snapshot);
                terminal.draw(|frame| state.page.draw(frame, &ctx))?;
            }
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
                if state.show_performance {
                    sampler.refresh_performance();
                } else {
                    sampler.refresh_now();
                }
                "已请求刷新".to_owned()
            }
            Effect::Notice(text) => text.to_owned(),
            Effect::Submit(target) => submission_message(target.key.pid, executor.submit(target)),
        };
        notice = Some((message, Instant::now() + Duration::from_secs(3)));
    }
}

use crate::i18n::tr;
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
    cli: &crate::cli::Cli,
    path: Option<&std::path::Path>,
    log: Option<&crate::logging::Log>,
) -> io::Result<()> {
    let [
        system,
        processes,
        disks,
        networks,
        gpus,
        services,
        startup,
        sessions,
    ] = settings.intervals;
    let sampler = Sampler::start(SamplingPlan {
        system,
        processes,
        disks,
        networks,
        gpus,
        services,
        startup,
        sessions,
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
        run_loop(terminal, &sampler, &executor, cli, path, log, settings)
    }));
    executor.stop();
    sampler.stop();
    outcome.unwrap_or_else(|payload| panic::resume_unwind(payload))
}

fn run_loop(
    terminal: &mut DefaultTerminal,
    sampler: &Sampler,
    executor: &Executor,
    cli: &crate::cli::Cli,
    path: Option<&std::path::Path>,
    log: Option<&crate::logging::Log>,
    mut settings: Settings,
) -> io::Result<()> {
    let mut state = State::default();
    apply_ui(&mut state, &settings);
    let invalid = settings.invalid.join(", ");
    let mut warnings = Vec::new();
    if let Some(key) = settings.warning {
        warnings.extend([tr(key), tr("config.safe")])
    }
    if !settings.invalid.is_empty() {
        warnings.extend([tr("config.invalid"), invalid.as_str()])
    }
    if log.is_none() {
        warnings.push(tr("config.log"))
    }
    let mut notice = (!warnings.is_empty()).then(|| {
        (
            warnings.join(" · "),
            Instant::now() + Duration::from_secs(6),
        )
    });
    let mut stopped = Vec::new();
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
            sampler.refresh(done.domain());
            notice = Some((result_message(done), now + Duration::from_secs(4)));
            dirty = true;
        }

        for name in sampler.stopped() {
            if !stopped.contains(&name) {
                stopped.push(name);
                notice = Some((
                    format!("{} · {name}", tr("health.down")),
                    now + Duration::from_secs(6),
                ));
                dirty = true;
            }
        }
        let performance = state.pages.active == crate::ui::Tab::Performance;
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
        if let Some(snapshot) = sampler.frame_if_changed(previous, state.pages.active) {
            let ctx = PageCtx {
                snapshot: &snapshot,
                readonly: executor.is_readonly(),
                message: notice.as_ref().map(|(text, _)| text.as_str()),
                confirm: state.pending.as_ref().map(|p| p.dialog()),
                termination: tr(if cfg!(windows) {
                    "dialog.force"
                } else {
                    "dialog.terminate"
                }),
            };
            terminal.draw(|frame| state.pages.draw(frame, &ctx))?;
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
            Input::Key(key) => keymap::map(key, state.pending.is_some(), &state.pages),
        };
        let Some(action) = action else { continue };
        dirty = true;
        let message = match state.dispatch(action, executor.is_readonly()) {
            Effect::Quit => return Ok(()),
            Effect::Redraw => continue,
            Effect::Language => {
                crate::i18n::select(if crate::i18n::locale() == "zh-CN" {
                    "en-US"
                } else {
                    "zh-CN"
                });
                tr("config.language").to_owned()
            }
            Effect::Reload => match settings.reload(path) {
                Err(reason) => {
                    tracing::warn!(reason, "configuration reload rejected");
                    format!("{} · {}", tr("config.failed"), tr(reason))
                }
                Ok(mut next) => {
                    next.apply_cli(cli);
                    executor.set_readonly(next.readonly);
                    state.pending = None;
                    sampler.configure(next.intervals, next.history_points);
                    apply_ui(&mut state, &next);
                    let restart = settings.log_dir != next.log_dir
                        || settings.retain_days != next.retain_days;
                    next.log_dir.clone_from(&settings.log_dir);
                    next.retain_days = settings.retain_days;
                    if let Some(log) = log {
                        log.apply(&next, path)
                    }
                    settings = next;
                    let invalid = settings.invalid.join(", ");
                    let mut result = vec![tr("config.ok")];
                    if !settings.invalid.is_empty() {
                        result.extend([tr("config.invalid"), invalid.as_str()])
                    }
                    if restart {
                        result.push(tr("config.restart"))
                    }
                    result.join(" · ")
                }
            },
            Effect::Refresh => {
                sampler.refresh(state.pages.active);
                tr("status.refreshed").to_owned()
            }
            Effect::Notice(text) => text.to_owned(),
            Effect::Submit(request) => {
                let message = request.message();
                submission_message(message, executor.submit(request))
            }
        };
        notice = Some((message, Instant::now() + Duration::from_secs(3)));
    }
}

fn apply_ui(state: &mut State, settings: &Settings) {
    state.skip_confirmation = !settings.confirm;
    state.pages.set_history_window(settings.history_window);
    crate::i18n::select(&settings.language);
    crate::ui::theme::select(&settings.theme);
    settings.keys.install();
}

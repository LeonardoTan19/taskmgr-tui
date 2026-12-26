use crate::i18n::tr;
use std::{
    io,
    panic::{self, AssertUnwindSafe},
    time::{Duration, Instant},
};

use crate::{
    collect::{Sampler, SamplingConfig},
    commands::Executor,
    config::Settings,
    events::{self, Input},
    ui::PageCtx,
};
use crossterm::event::MouseEventKind;
use ratatui::DefaultTerminal;

use super::{
    dispatch::{Effect, State},
    keymap,
    messages::{result_message, submission_message},
    settings::{apply_ui, reload},
};

pub fn run(
    terminal: &mut DefaultTerminal,
    settings: Settings,
    cli: &crate::cli::Cli,
    path: Option<&std::path::Path>,
    log: Option<&crate::logging::Log>,
) -> io::Result<()> {
    let sampler = Sampler::start(
        SamplingConfig {
            intervals: settings.intervals,
            background_multiplier: settings.background_multiplier,
        },
        settings.history_points,
    )?;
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
    let shutdown = executor.stop();
    sampler.stop();
    outcome.unwrap_or_else(|payload| panic::resume_unwind(payload))?;
    shutdown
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
    state.pages.set_process_mode(settings.process_view);
    let invalid = settings.invalid.join(", ");
    let mut warnings = Vec::new();
    if let Some(key) = settings.warning {
        warnings.extend([tr(key), tr("config.readonly_enforced")])
    }
    if !settings.invalid.is_empty() {
        warnings.extend([tr("config.invalid"), invalid.as_str()])
    }
    if log.is_none() {
        warnings.push(tr("config.log_init_failed"))
    }
    let mut notice = (!warnings.is_empty()).then(|| {
        (
            warnings.join(" · "),
            Instant::now() + Duration::from_secs(6),
        )
    });
    let mut stopped = Vec::new();
    let mut dirty = true;
    let mut displayed_recording = None;
    let mut displayed_age = None;
    let mut active = state.pages.active;
    let mut recording = false;
    let mut reloaded = false;
    let mut applications = None;
    let mut inspection = (None, false);
    let mut pending_input: Option<(&str, Instant)> = None;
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
                    format!("{} · {name}", tr("sampling.worker_stopped")),
                    now + Duration::from_secs(6),
                ));
                dirty = true;
            }
        }
        if state.recording.as_ref().is_some_and(|r| r.finished()) {
            notice = Some((state.stop_recording(), now + Duration::from_secs(6)));
            dirty = true;
        }
        let progress = state
            .recording
            .as_ref()
            .map(|r| r.start.elapsed().as_secs());
        dirty |= displayed_recording != progress;
        let want_apps =
            state.pages.active == crate::ui::Tab::Processes && state.pages.processes.applications();
        if want_apps != applications.is_some() {
            applications = want_apps
                .then(|| sampler.store().subscribe_applications())
                .flatten();
            if applications.is_some() {
                sampler.refresh(crate::ui::Tab::Processes);
            }
        }
        let switched = active != state.pages.active;
        let wanted = state.pages.processes.inspection();
        if switched || recording != progress.is_some() || reloaded || wanted != inspection {
            inspection = wanted;
            active = state.pages.active;
            recording = progress.is_some();
            sampler.configure(
                SamplingConfig {
                    intervals: settings.intervals,
                    background_multiplier: settings.background_multiplier,
                },
                settings.history_points,
                active,
                recording,
                switched,
                inspection,
            );
            if switched || reloaded {
                state.displayed = Default::default();
                dirty = true;
            }
            reloaded = false;
        }
        let changed = sampler.update_frame(&mut state.displayed, active, settings.history_window);
        let age = state.pages.status_age(&state.displayed);
        if changed || dirty || age != displayed_age || state.pages.prepare_chart_tick(now) {
            displayed_recording = progress;
            let recording = progress.map(|seconds| {
                format!(
                    "● REC {:02}:{:02}:{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                )
            });
            let ctx = PageCtx {
                snapshot: &state.displayed,
                readonly: executor.is_readonly(),
                recording: recording.as_deref(),
                message: notice.as_ref().map(|(text, _)| text.as_str()),
                confirm: state.pending.as_ref().map(|p| p.dialog()),
                sidebar_collapsed: false,
                termination: tr(if cfg!(windows) {
                    "processes.confirmation.force"
                } else {
                    "processes.confirmation.terminate"
                }),
            };
            let draw_start = Instant::now();
            let mut rendered = draw_start;
            terminal.draw(|frame| {
                state.pages.draw(frame, &ctx);
                rendered = Instant::now();
            })?;
            let done = Instant::now();
            let (kind, received) = pending_input.take().unwrap_or(("auto", done));
            tracing::trace!(
                target: "ui_frame",
                input = %kind,
                latency_us = done.duration_since(received).as_micros() as u64,
                render_us = rendered.duration_since(draw_start).as_micros() as u64,
                backend_us = done.duration_since(rendered).as_micros() as u64,
                "draw"
            );
            displayed_age = age;
            dirty = false;
        }

        let input = events::next()?;
        // Only accepted actions reach the next draw. Ignored events are
        // discarded before checking for background updates.
        let received = Instant::now();
        let action = match input {
            Input::Tick => continue,
            Input::Resize => {
                state.pages.clear_hover();
                dirty = true;
                continue;
            }
            Input::Mouse(event) => {
                if let Some(control) = state.pages.shortcut(event) {
                    keymap::click(control, state.pending.is_some(), &state.pages)
                } else if state.pending.is_some() && event.kind != MouseEventKind::Moved {
                    continue;
                } else {
                    if state.pages.mouse(event) {
                        dirty = true;
                        pending_input = Some((input.kind(), received));
                    }
                    continue;
                }
            }
            Input::Key(key) => keymap::map(key, state.pending.is_some(), &state.pages),
        };
        let Some(action) = action else { continue };
        state.pages.clear_hover();
        pending_input = Some((input.kind(), received));
        dirty = true;
        let message = match state.dispatch(action, executor.is_readonly()) {
            Effect::Quit => {
                executor.set_readonly(true);
                if let Some(mut recording) = state.recording.take() {
                    recording.stop()?;
                }
                return Ok(());
            }
            Effect::Record { process } => state.toggle_recording(process, sampler, &settings),
            Effect::Copy(text) => {
                use crossterm::clipboard::CopyToClipboard;
                if crossterm::execute!(std::io::stdout(), CopyToClipboard::to_clipboard_from(text))
                    .is_ok()
                {
                    tr("inspector.sent").to_owned()
                } else {
                    tr("inspector.failed").to_owned()
                }
            }
            Effect::Redraw => continue,
            Effect::Language => {
                let next = crate::i18n::next_locale();
                crate::i18n::select(next);
                msg!(
                    "app.language_changed",
                    language = crate::i18n::language_name(next)
                )
            }
            Effect::Settings => match state.open_settings(path) {
                Ok(()) => {
                    notice = None;
                    continue;
                }
                Err(reason) => tr(reason).to_owned(),
            },
            Effect::Reload => match reload(&mut state, &mut settings, cli, executor, path, log) {
                Ok(message) => {
                    reloaded = true;
                    message
                }
                Err(message) => message,
            },
            Effect::Refresh => {
                sampler.refresh(state.pages.active);
                tr("app.refresh_requested").to_owned()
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

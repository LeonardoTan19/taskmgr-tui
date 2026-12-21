use crate::i18n::tr;
use std::{
    io,
    panic::{self, AssertUnwindSafe},
    time::{Duration, Instant},
};

use crate::{
    collect::{SampleState, Sampler},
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
    let sampler = Sampler::start(settings.intervals, settings.history_points)?;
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
    state.pages.processes.set_mode(settings.process_view);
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
    let mut displayed_recording = None;
    let mut displayed_age = None;
    let mut active = state.pages.active;
    let mut recording = false;
    let mut reloaded = false;
    let mut applications = None;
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
                    format!("{} · {name}", tr("health.down")),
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
            .map(|r| (r.start.elapsed().as_secs(), r.samples()));
        dirty |= displayed_recording != progress;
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
        if switched || recording != progress.is_some() || reloaded {
            active = state.pages.active;
            recording = progress.is_some();
            sampler.configure(
                settings.intervals,
                settings.history_points,
                active,
                recording,
                switched,
            );
            if switched || reloaded {
                state.displayed = Default::default();
                dirty = true;
            }
            reloaded = false;
        }
        let changed = sampler.update_frame(&mut state.displayed, active, settings.history_window);
        if changed || dirty || age != displayed_age {
            displayed_recording = progress;
            let status = progress.map(|(seconds, count)| {
                let elapsed = format!(
                    "{:02}:{:02}:{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                );
                let mut text = msg!(
                    "record.progress",
                    elapsed = elapsed,
                    count = count,
                    key = crate::config::keys::Binding::Record.label()
                );
                if let Some((message, _)) = &notice {
                    text.push_str(" · ");
                    text.push_str(message);
                }
                text
            });
            let ctx = PageCtx {
                snapshot: &state.displayed,
                readonly: executor.is_readonly(),
                message: status
                    .as_deref()
                    .or_else(|| notice.as_ref().map(|(text, _)| text.as_str())),
                confirm: state.pending.as_ref().map(|p| p.dialog()),
                termination: tr(if cfg!(windows) {
                    "dialog.force"
                } else {
                    "dialog.terminate"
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
                dirty = true;
                continue;
            }
            Input::Mouse(event) => {
                if let Some(control) = state.pages.shortcut(event) {
                    keymap::click(control, state.pending.is_some(), &state.pages)
                } else if state.pending.is_some() {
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
            Effect::Redraw => continue,
            Effect::Language => {
                crate::i18n::select(if crate::i18n::locale() == "zh-CN" {
                    "en-US"
                } else {
                    "zh-CN"
                });
                tr("config.language").to_owned()
            }
            Effect::Settings => match state.pages.open_settings(path) {
                Ok(()) => {
                    notice = None;
                    continue;
                }
                Err(reason) => tr(reason).to_owned(),
            },
            Effect::Reload => match settings.reload(path) {
                Err(reason) => {
                    tracing::warn!(reason, "configuration reload rejected");
                    format!("{} · {}", tr("config.failed"), tr(reason))
                }
                Ok(mut next) => {
                    next.apply_cli(cli);
                    executor.set_readonly(next.readonly);
                    state.pending = None;
                    reloaded = true;
                    apply_ui(&mut state, &next);
                    if settings.process_view != next.process_view {
                        state.pages.processes.set_mode(next.process_view);
                    }
                    let restart = settings.log_dir != next.log_dir
                        || settings.retain_days != next.retain_days;
                    next.log_dir.clone_from(&settings.log_dir);
                    next.retain_days = settings.retain_days;
                    if let Some(log) = log {
                        log.apply(&next, path)
                    }
                    settings = next;
                    let invalid = settings.invalid.join(", ");
                    let mut result = vec![tr(if state.pages.settings_open() {
                        "settings.saved"
                    } else {
                        "config.ok"
                    })];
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

impl State {
    fn stop_recording(&mut self) -> String {
        let mut rec = self.recording.take().expect("active recording");
        match rec.stop() {
            Ok(()) => format!(
                "{} · {}",
                tr("record.saved"),
                crate::common::clean_name(&rec.path.to_string_lossy())
            ),
            Err(e) => format!("{} · {e}", tr("record.failed")),
        }
    }
    fn toggle_recording(
        &mut self,
        process: bool,
        sampler: &Sampler,
        settings: &Settings,
    ) -> String {
        if self.recording.is_some() {
            return self.stop_recording();
        }
        let target = if process {
            if self.displayed.processes.state != SampleState::Ready {
                return tr("process.wait").into();
            }
            let Some(row) = self.pages.processes.selected(&self.displayed) else {
                return tr("process.choose").into();
            };
            let Some(target) = crate::record::Target::bind(row) else {
                return tr("record.identity").into();
            };
            Some(target)
        } else {
            None
        };
        match crate::record::Recorder::start(
            sampler,
            settings,
            target,
            None,
            settings.record_interval,
            None,
        ) {
            Ok(rec) => {
                let message = format!(
                    "{} · {}",
                    tr("record.start"),
                    crate::common::clean_name(&rec.path.to_string_lossy())
                );
                self.recording = Some(rec);
                message
            }
            Err(e) => format!("{} · {e}", tr("record.failed")),
        }
    }
}

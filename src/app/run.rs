use crate::i18n::tr;
use std::{
    io,
    panic::{self, AssertUnwindSafe},
    time::{Duration, Instant},
};

use crate::{
    collect::{HistoryDemand, SampleFeed, SamplePayload, SampleSource, Sampler, SamplingConfig},
    commands::Executor,
    config::Settings,
    events::{self, Input},
    history::{self, HistoryConfig, HistoryService, RawEvent, RawSource},
    terminal::Session,
    ui::PageCtx,
};
use std::sync::atomic::Ordering;

fn to_history_config(settings: &Settings) -> HistoryConfig {
    let h = settings.history;
    HistoryConfig {
        enabled: h.enabled,
        interval_secs: h.interval_secs,
        recent_minutes: h.recent_minutes,
        retention_days: h.retention_days,
        max_size_mb: h.max_size_mb,
        downsample_after_days: h.downsample_after_days,
        process_limit: h.process_limit,
        record_processes: h.record_processes,
        record_disk: h.record_disk,
        record_network: h.record_network,
        record_gpu: h.record_gpu,
    }
}

fn to_history_demand(settings: &Settings) -> HistoryDemand {
    let h = settings.history;
    HistoryDemand {
        enabled: h.enabled,
        processes: h.record_processes,
        disk: h.record_disk,
        network: h.record_network,
        gpu: h.record_gpu,
    }
}

fn wall_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn spawn_history_ingest(
    feed: SampleFeed,
    ingest: history::IngestHandle,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    let origin = Instant::now();
    std::thread::Builder::new()
        .name("history-ingest".into())
        .spawn(move || {
            let mut last_dropped = 0u64;
            while let Ok(event) = feed.rx.recv() {
                let current_dropped = feed.dropped.load(Ordering::Relaxed);
                if current_dropped > last_dropped {
                    ingest.record_dropped(current_dropped - last_dropped);
                    last_dropped = current_dropped;
                }
                let cfg = ingest.config();
                if !cfg.enabled {
                    continue;
                }
                let mono_ms = event.mono.saturating_duration_since(origin).as_millis() as u64;
                let interval_ms = event.interval.as_millis() as u64;
                let (source, payload) = match (event.source, event.payload) {
                    (SampleSource::System, SamplePayload::System(s)) => {
                        (RawSource::System, history::collector::project_system(&s))
                    }
                    (SampleSource::Disks, SamplePayload::Disks(d)) if cfg.record_disk => {
                        (RawSource::Disks, history::collector::project_disks(&d))
                    }
                    (SampleSource::Networks, SamplePayload::Networks(n)) if cfg.record_network => (
                        RawSource::Networks,
                        history::collector::project_networks(&n),
                    ),
                    (SampleSource::Gpus, SamplePayload::Gpus(g)) if cfg.record_gpu => {
                        (RawSource::Gpus, history::collector::project_gpus(&g))
                    }
                    (SampleSource::Processes, SamplePayload::Processes(p))
                        if cfg.record_processes =>
                    {
                        (
                            RawSource::Processes,
                            history::collector::project_processes(&p, cfg),
                        )
                    }
                    _ => continue,
                };
                ingest.push_event(RawEvent {
                    source,
                    wall_ms: event.wall_ms,
                    mono_ms,
                    interval_ms,
                    payload,
                });
            }
        })
}
use crossterm::event::MouseEventKind;

use super::{
    dispatch::{Effect, State},
    keymap,
    messages::{result_message, submission_message},
    settings::{apply_ui, reload},
};

pub fn run(
    terminal: &mut Session,
    settings: Settings,
    cli: &crate::cli::Cli,
    path: Option<&std::path::Path>,
    log: Option<&crate::logging::Log>,
) -> io::Result<()> {
    let (sampler, feed) = Sampler::start_with_history(
        SamplingConfig {
            intervals: settings.intervals,
            background_multiplier: settings.background_multiplier,
        },
        settings.history_points,
        to_history_demand(&settings),
        512,
    )?;
    let history = HistoryService::start(to_history_config(&settings));
    let ingest_thread = spawn_history_ingest(feed, history.ingest_handle()).ok();
    let executor = match Executor::start(settings.readonly) {
        Ok(executor) => executor,
        Err(error) => {
            sampler.stop();
            if let Some(t) = ingest_thread {
                crate::common::join_until(t, Instant::now() + Duration::from_millis(250));
            }
            history.shutdown();
            return Err(error);
        }
    };
    // On unwind the UI is never resumed. Close both workers before the
    // terminal guard restores the screen and main reports the failure.
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        run_loop(
            terminal, &sampler, &executor, &history, cli, path, log, settings,
        )
    }));
    let shutdown = executor.stop();
    sampler.stop();
    if let Some(t) = ingest_thread {
        crate::common::join_until(t, Instant::now() + Duration::from_millis(250));
    }
    history.shutdown();
    outcome.unwrap_or_else(|payload| panic::resume_unwind(payload))?;
    shutdown
}

#[allow(clippy::too_many_arguments)]
fn run_loop(
    terminal: &mut Session,
    sampler: &Sampler,
    executor: &Executor,
    history: &HistoryService,
    cli: &crate::cli::Cli,
    path: Option<&std::path::Path>,
    log: Option<&crate::logging::Log>,
    mut settings: Settings,
) -> io::Result<()> {
    let mut state = State::default();
    apply_ui(&mut state, &settings);
    state.pages.set_process_mode(settings.process_view);
    state
        .pages
        .set_hide_unknown_connections(settings.hide_unknown_connections);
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
    let mut displayed_age = None;
    let mut active = state.pages.active;
    let mut reloaded = false;
    let mut applications = None;
    let mut inspection = (None, false);
    let mut pending_input: Option<(&str, Instant)> = None;
    let mut history_left_at: Option<Instant> = None;
    while !terminal.interrupted() {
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
        let want_apps = state.pages.active == crate::core::Domain::Processes
            && state.pages.processes.applications();
        if want_apps != applications.is_some() {
            applications = want_apps
                .then(|| sampler.store().subscribe_applications())
                .flatten();
            if applications.is_some() {
                sampler.refresh(crate::core::Domain::Processes);
            }
        }
        let prev_active = active;
        let switched = active != state.pages.active;
        let wanted = state.pages.processes.inspection();
        if switched || reloaded || wanted != inspection {
            inspection = wanted;
            active = state.pages.active;
            sampler.set_history_demand(to_history_demand(&settings));
            sampler.configure(
                SamplingConfig {
                    intervals: settings.intervals,
                    background_multiplier: settings.background_multiplier,
                },
                settings.history_points,
                active,
                switched,
                inspection,
            );
            if switched && active == crate::core::Domain::History {
                history_left_at = None;
                state.pages.history.mark_entered();
            } else if switched && prev_active == crate::core::Domain::History {
                history_left_at = Some(now);
            }
            if switched || reloaded {
                state.displayed = Default::default();
                dirty = true;
            }
            reloaded = false;
        }
        if active != crate::core::Domain::History
            && let Some(left_at) = history_left_at
            && now.duration_since(left_at) >= Duration::from_secs(2)
        {
            history_left_at = None;
            state.pages.history.release_cached_response();
            history.release_query_cache();
        }
        if let Some(settings_page) = state.pages.settings.as_mut() {
            settings_page.history_status = Some(history.status());
            settings_page.readonly = executor.is_readonly();
        }
        if active == crate::core::Domain::History {
            state.pages.history.set_status(history.status());
            if let Some(resp) = history.try_query_result()
                && state.pages.history.apply_response(resp)
            {
                dirty = true;
            }
            if let Some(req) = state.pages.history.take_query_request(wall_now_ms(), false) {
                let seq = history.request_query(req);
                state.pages.history.mark_query_sent(seq);
            }
        }
        let changed = sampler.update_frame(&mut state.displayed, active, settings.history_window);
        let age = state.pages.status_age(&state.displayed);
        if changed || dirty || age != displayed_age || state.pages.prepare_chart_tick(now) {
            let ctx = PageCtx {
                snapshot: &state.displayed,
                readonly: executor.is_readonly(),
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
            Effect::Quit => break,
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
            Effect::Settings => match state.open_settings(path) {
                Ok(()) => {
                    notice = None;
                    continue;
                }
                Err(reason) => tr(reason).to_owned(),
            },
            Effect::Reload => match reload(&mut state, &mut settings, cli, executor, path, log) {
                Ok(message) => {
                    history.reconfigure(to_history_config(&settings));
                    sampler.set_history_demand(to_history_demand(&settings));
                    reloaded = true;
                    message
                }
                Err(message) => message,
            },
            Effect::ClearHistory => match history.clear(executor.is_readonly()) {
                Ok(()) => {
                    state.pages.history.set_status(history.status());
                    state.pages.history.mark_entered();
                    if let Some(sp) = state.pages.settings.as_mut() {
                        sp.history_status = Some(history.status());
                    }
                    tr("history.clear_done").to_owned()
                }
                Err(err) => format!("{} · {err}", tr("history.clear_failed")),
            },
            Effect::Refresh => {
                if state.pages.active == crate::core::Domain::History {
                    state.pages.history.force_refresh();
                } else {
                    sampler.refresh(state.pages.active);
                }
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

    executor.set_readonly(true);
    terminal.stop_mouse();
    Ok(())
}

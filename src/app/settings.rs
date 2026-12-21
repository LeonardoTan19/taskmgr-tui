use super::dispatch::State;
use crate::{commands::Executor, config::Settings, i18n::tr};

pub(super) fn apply_ui(state: &mut State, settings: &Settings) {
    state.skip_confirmation = !settings.confirm;
    state.pages.set_history_window(settings.history_window);
    crate::i18n::select(&settings.language);
    crate::ui::theme::select(&settings.theme);
    settings.keys.install();
}

pub(super) fn reload(
    state: &mut State,
    settings: &mut Settings,
    cli: &crate::cli::Cli,
    executor: &Executor,
    path: Option<&std::path::Path>,
    log: Option<&crate::logging::Log>,
) -> Result<String, String> {
    match settings.reload(path) {
        Err(reason) => {
            tracing::warn!(reason, "configuration reload rejected");
            Err(format!("{} · {}", tr("config.failed"), tr(reason)))
        }
        Ok(mut next) => {
            next.apply_cli(cli);
            executor.set_readonly(next.readonly);
            state.pending = None;

            apply_ui(state, &next);
            if settings.process_view != next.process_view {
                state.pages.processes.set_mode(next.process_view);
            }
            let restart =
                settings.log_dir != next.log_dir || settings.retain_days != next.retain_days;
            next.log_dir.clone_from(&settings.log_dir);
            next.retain_days = settings.retain_days;
            if let Some(log) = log {
                log.apply(&next, path)
            }
            *settings = next;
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
            Ok(result.join(" · "))
        }
    }
}

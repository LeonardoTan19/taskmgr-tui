use super::dispatch::{Effect, State};
use crate::{commands::Executor, config::Settings, i18n::tr};
use crate::{
    config::editor::{CaptureError, Editor},
    ui::{SettingsIntent, SettingsPage},
};

pub(super) fn apply_ui(state: &mut State, settings: &Settings) {
    state.skip_confirmation = !settings.confirm;
    state.pages.set_history_window(settings.history_window);
    state.pages.processes.history_points = Some(settings.history_points);
    crate::i18n::select(&settings.language);
    crate::ui::theme::configure(&settings.theme, settings.heatmap);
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
            Err(format!("{} · {}", tr("config.reload_failed"), tr(reason)))
        }
        Ok(mut next) => {
            next.apply_cli(cli);
            executor.set_readonly(next.readonly);
            state.pending = None;

            apply_ui(state, &next);
            if settings.process_view != next.process_view {
                state.pages.set_process_mode(next.process_view);
            }
            if settings.hide_unknown_connections != next.hide_unknown_connections {
                state
                    .pages
                    .set_hide_unknown_connections(next.hide_unknown_connections);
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
            let mut result = vec![tr(if state.pages.settings.is_some() {
                "settings.saved"
            } else {
                "config.reload_success"
            })];
            if !settings.invalid.is_empty() {
                result.extend([tr("config.invalid"), invalid.as_str()])
            }
            if restart {
                result.push(tr("config.restart_required"))
            }
            Ok(result.join(" · "))
        }
    }
}

impl State {
    pub(super) fn open_settings(
        &mut self,
        path: Option<&std::path::Path>,
    ) -> Result<(), &'static str> {
        self.pages.settings = Some(SettingsPage::new(Editor::open(path)?));
        Ok(())
    }

    pub(super) fn settings_action(
        &mut self,
        input: impl FnOnce(&mut SettingsPage) -> SettingsIntent,
    ) -> Effect {
        let Some(page) = self.pages.settings.as_mut() else {
            return Effect::Redraw;
        };
        let intent = input(page);
        if matches!(intent, SettingsIntent::Close) {
            self.pages.settings = None;
        } else if matches!(intent, SettingsIntent::ClearHistory) {
            return Effect::ClearHistory;
        } else if save(page, intent) {
            return Effect::Reload;
        }
        Effect::Redraw
    }
}

pub(crate) fn save(page: &mut SettingsPage, intent: SettingsIntent) -> bool {
    let deleted = matches!(&intent, SettingsIntent::DeleteUnknown);
    let result = match intent {
        SettingsIntent::Save(group, row, value) => page
            .editor
            .save(group, row, &value)
            .map(|()| true)
            .map_err(CaptureError::Invalid),
        SettingsIntent::Capture(group, row, chord, mode) => {
            page.editor.capture(group, row, chord, mode).map(|()| true)
        }
        SettingsIntent::Reset(group, row) => page
            .editor
            .reset_shortcut(group, row)
            .map_err(CaptureError::Invalid),
        SettingsIntent::DeleteUnknown => {
            page.editor.delete_unknown().map_err(CaptureError::Invalid)
        }
        SettingsIntent::Stay | SettingsIntent::Close | SettingsIntent::ClearHistory => {
            return false;
        }
    };
    match result {
        Ok(true) => {
            if deleted {
                page.unknown_deleted();
            } else {
                page.saved();
            }
            true
        }
        Ok(false) => {
            if deleted {
                page.unknown_deleted();
            }
            false
        }
        Err(error) => {
            page.save_error(error);
            false
        }
    }
}

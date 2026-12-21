use crate::{
    collect::Snapshot,
    commands::Request,
    ui::{PageCtx, Pages},
};

use super::{confirmation::Pending, keymap::Action};

/// Input uses the last drawn snapshot before the next frame update. A pending
/// action additionally keeps its own row across an arbitrary number of frames.
#[derive(Default)]
pub(super) struct State {
    pub recording: Option<crate::record::Recorder>,
    pub pages: Pages,
    pub displayed: Snapshot,
    pub skip_confirmation: bool,
    pub pending: Option<Pending>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Record { process: bool },
    Redraw,
    Quit,
    Reload,
    Language,
    Settings,
    Refresh,
    Notice(&'static str),
    Submit(Request),
}

impl State {
    pub fn dispatch(&mut self, action: Action, readonly: bool) -> Effect {
        let clicked = matches!(action, Action::Click(_));
        match action {
            Action::Record { process } => Effect::Record { process },
            Action::Reload => Effect::Reload,
            Action::Language => Effect::Language,
            Action::Settings => Effect::Settings,
            Action::SettingsClick(control) => {
                if self.pages.click_settings(control) {
                    Effect::Reload
                } else {
                    Effect::Redraw
                }
            }
            Action::SettingsKey(key) => {
                if self.pages.handle_settings(key) {
                    Effect::Reload
                } else {
                    Effect::Redraw
                }
            }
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
            Action::Confirm => self.confirm(readonly),
            Action::Navigate(action) | Action::Click(action) => {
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
                self.handle_intent(intent, readonly, clicked)
            }
        }
    }
}

#[cfg(test)]
mod tests;

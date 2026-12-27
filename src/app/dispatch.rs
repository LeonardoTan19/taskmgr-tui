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
    Copy(String),
    Record { process: bool },
    Redraw,
    Quit,
    Reload,
    Settings,
    Refresh,
    Notice(&'static str),
    Submit(Request),
}

impl State {
    pub fn dispatch(&mut self, action: Action, readonly: bool) -> Effect {
        let clicked = matches!(action, Action::Click(_));
        if !matches!(action, Action::Help | Action::HelpMove(_)) {
            self.pages.help = None;
        }
        match action {
            Action::Select(_) | Action::Route(_) | Action::Navigate(_) | Action::Click(_)
                if self.pending.is_some() =>
            {
                Effect::Redraw
            }
            Action::Help => {
                self.pages.toggle_help();
                Effect::Redraw
            }
            Action::HelpMove(nav) => {
                if let Some(help) = &mut self.pages.help {
                    help.navigate(nav);
                }
                Effect::Redraw
            }
            Action::Record { process } => Effect::Record { process },
            Action::Reload => Effect::Reload,
            Action::Select(tab) => {
                let Some(domain) = tab.domain() else {
                    return Effect::Settings;
                };
                self.pages.switch_to(domain);
                Effect::Redraw
            }
            Action::SettingsClick(control) => self.settings_action(|page| page.control(control)),
            Action::SettingsKey(key, binding) => {
                self.settings_action(|page| page.input(key, binding))
            }
            Action::Quit => Effect::Quit,
            Action::Refresh => Effect::Refresh,
            Action::Route(route) => {
                self.pages.route(route);
                Effect::Redraw
            }
            Action::Cancel => {
                self.pending = None;
                Effect::Redraw
            }
            Action::Confirm => self.confirm(readonly),
            Action::Navigate(action) | Action::Click(action) => {
                let ctx = PageCtx {
                    snapshot: &self.displayed,
                    readonly,
                    confirm: None,
                    message: None,
                    recording: None,
                    sidebar_collapsed: false,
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

pub mod page;
pub(super) mod performance;
pub(super) mod processes;
mod services;
mod settings;
mod startup;
#[cfg(test)]
mod tests;
mod users;
pub use crate::core::Domain as Tab;

use page::{Page, PageAction, PageCtx, PageIntent};

#[derive(Default)]
pub struct Pages {
    pub processes: processes::ProcessPage,
    performance: performance::PerformancePage,
    services: services::ServicesPage,
    startup: startup::StartupPage,
    users: users::UsersPage,
    settings: Option<settings::SettingsPage>,
    pub active: Tab,
    entered: Option<Tab>,
}

macro_rules! dispatch {
    ($pages:ident $($borrow:ident)?, $method:ident $(, $arg:expr)*) => {
        match $pages.active {
            Tab::Processes => Page::$method(&$($borrow)? $pages.processes $(, $arg)*),
            Tab::Performance => Page::$method(&$($borrow)? $pages.performance $(, $arg)*),
            Tab::Services => Page::$method(&$($borrow)? $pages.services $(, $arg)*),
            Tab::Startup => Page::$method(&$($borrow)? $pages.startup $(, $arg)*),
            Tab::Sessions => Page::$method(&$($borrow)? $pages.users $(, $arg)*),
        }
    };
}

impl Pages {
    // Settings overlays the current page without changing the sampled domain.
    pub fn open_settings(&mut self, path: Option<&std::path::Path>) -> Result<(), &'static str> {
        let editor = crate::config::editor::Editor::open(path)?;
        self.settings = Some(settings::SettingsPage::new(editor));
        Ok(())
    }
    pub fn settings_open(&self) -> bool {
        self.settings.is_some()
    }
    /// Returns true when a saved change needs to be reloaded.
    pub fn handle_settings(&mut self, key: crossterm::event::KeyEvent) -> bool {
        let Some(page) = self.settings.as_mut() else {
            return false;
        };
        match page.handle(key) {
            settings::Outcome::Close => self.settings = None,
            settings::Outcome::Saved => return true,
            settings::Outcome::Stay => {}
        }
        false
    }

    pub fn set_history_window(&mut self, window: std::time::Duration) {
        self.performance.window = Some(window);
    }
    pub fn editing(&self) -> bool {
        dispatch!(self, editing)
    }
    pub fn confirm_visible(&self) -> bool {
        dispatch!(self, confirm_visible)
    }
    pub fn focus(&self) -> crate::config::keys::Focus {
        dispatch!(self, focus)
    }
    pub fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        dispatch!(self mut, handle, action, ctx)
    }
    pub fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        if let Some(page) = self.settings.as_mut() {
            page.draw(frame, ctx.message);
            return;
        }
        let enter = self.entered.replace(self.active) != Some(self.active);
        dispatch!(self mut, render, enter, frame, ctx)
    }
}

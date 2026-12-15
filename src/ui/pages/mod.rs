pub mod page;
pub(super) mod performance;
pub(super) mod processes;
mod services;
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
        let enter = self.entered.replace(self.active) != Some(self.active);
        dispatch!(self mut, render, enter, frame, ctx)
    }
}

mod network;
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
    network: network::NetworkPage,
    settings: Option<settings::SettingsPage>,
    pub active: Tab,
    entered: Option<Tab>,
    screen: ratatui::layout::Rect,
    readonly: bool,
}

macro_rules! dispatch {
    ($pages:ident $($borrow:ident)?, $method:ident $(, $arg:expr)*) => {
        match $pages.active {
            Tab::Processes => Page::$method(&$($borrow)? $pages.processes $(, $arg)*),
            Tab::Performance => Page::$method(&$($borrow)? $pages.performance $(, $arg)*),
            Tab::Services => Page::$method(&$($borrow)? $pages.services $(, $arg)*),
            Tab::Startup => Page::$method(&$($borrow)? $pages.startup $(, $arg)*),
            Tab::Network => Page::$method(&$($borrow)? $pages.network $(, $arg)*),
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
        let outcome = page.handle(key);
        self.finish_settings(outcome)
    }

    pub fn click_settings(&mut self, control: crate::ui::Control) -> bool {
        let Some(page) = self.settings.as_mut() else {
            return false;
        };
        let outcome = page.click(control);
        self.finish_settings(outcome)
    }

    fn finish_settings(&mut self, outcome: settings::Outcome) -> bool {
        match outcome {
            settings::Outcome::Close => self.settings = None,
            settings::Outcome::Saved => return true,
            settings::Outcome::Stay => {}
        }
        false
    }

    pub(crate) fn performance_age(&self, snapshot: &crate::collect::Snapshot) -> Option<u64> {
        if self.active == Tab::Performance && self.settings.is_none() && !self.screen.is_empty() {
            self.performance.status_age(snapshot)
        } else {
            None
        }
    }

    /// Called only when neither the snapshot, input nor the status has changed.
    pub(crate) fn prepare_chart_tick(&mut self, now: std::time::Instant) -> bool {
        self.performance.reuse_metric = self.active == Tab::Performance
            && self.settings.is_none()
            && self
                .performance
                .next_column
                .is_some_and(|deadline| now >= deadline);
        self.performance.reuse_metric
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
    fn accepts_mouse(&self) -> bool {
        !self.screen.is_empty() && !self.editing() && self.entered == Some(self.active)
    }

    pub(crate) fn shortcut(
        &self,
        event: crossterm::event::MouseEvent,
    ) -> Option<crate::ui::Control> {
        use crossterm::event::{MouseButton, MouseEventKind};
        if event.kind != MouseEventKind::Down(MouseButton::Left) {
            return None;
        }
        if let Some(page) = &self.settings {
            return page.shortcuts.at(event.column, event.row);
        }
        if self.entered != Some(self.active) || (self.screen.is_empty() && !self.confirm_visible())
        {
            return None;
        }
        let control = dispatch!(self, shortcut, event.column, event.row)?;
        let modal = self.editing() || self.confirm_visible();
        (modal != matches!(control, crate::ui::Control::Key(_))).then_some(control)
    }

    pub(crate) fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton::Left, MouseEventKind::*};
        if !matches!(
            event.kind,
            Down(Left) | Up(Left) | Drag(Left) | ScrollUp | ScrollDown
        ) {
            return false;
        }
        if let Some(page) = self.settings.as_mut() {
            return page.mouse(event);
        }
        if !self.screen.is_empty()
            && self.entered == Some(self.active)
            && dispatch!(self mut, advance_footer, event)
        {
            return true;
        }
        if !self.accepts_mouse() {
            return false;
        }
        if event.kind == Down(Left)
            && event.row == self.screen.y
            && let Some(tab) =
                crate::ui::widgets::chrome::tab_at(self.screen.width, self.readonly, event.column)
        {
            let changed = self.active != tab;
            self.active = tab;
            return changed;
        }
        dispatch!(self mut, mouse, event)
    }
    pub fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        if let Some(page) = self.settings.as_mut() {
            page.draw(frame, ctx.message);
            return;
        }
        let area = frame.area();
        self.screen = if super::layout::fits(area, self.active) && ctx.confirm.is_none() {
            area
        } else {
            Default::default()
        };
        self.readonly = ctx.readonly;
        let enter = self.entered.replace(self.active) != Some(self.active);
        dispatch!(self mut, render, enter, frame, ctx)
    }
}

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

macro_rules! register_pages {
    ($($tab:ident => $vis:vis $field:ident: $page:ident, $full:literal, $short:literal;)+) => {
        #[derive(Default)]
        pub struct Pages {
            $($vis $field: $field::$page,)+
            settings: Option<settings::SettingsPage>,
            pub active: Tab,
            entered: Option<Tab>,
            screen: ratatui::layout::Rect,
            readonly: bool,
        }

        impl Tab {
            pub const ORDER: [Self; [$(Self::$tab),+].len()] = [$(Self::$tab),+];

            pub(in crate::ui) fn labels(self) -> (&'static str, &'static str) {
                use crate::i18n::tr;
                match self {
                    $(Self::$tab => (tr($full), tr($short)),)+
                }
            }
        }

        impl Pages {
            fn current(&self) -> &dyn Page {
                match self.active { $(Tab::$tab => &self.$field,)+ }
            }
            fn current_mut(&mut self) -> &mut dyn Page {
                match self.active { $(Tab::$tab => &mut self.$field,)+ }
            }
        }
    };
}

register_pages! {
    Processes => pub processes: ProcessPage, "tab.processes", "tab.proc";
    Performance => performance: PerformancePage, "tab.performance", "tab.perf";
    Services => services: ServicesPage, "tab.services", "tab.svc";
    Startup => startup: StartupPage, "tab.startup", "tab.boot";
    Sessions => users: UsersPage, "tab.sessions", "tab.login";
    Network => network: NetworkPage, "tab.network", "tab.net";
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
        self.current().editing()
    }
    pub fn confirm_visible(&self) -> bool {
        self.current().confirm_visible()
    }
    pub fn focus(&self) -> crate::config::keys::Focus {
        self.current().focus()
    }
    pub fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        self.current_mut().handle(action, ctx)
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
        let control = self.current().shortcut(event.column, event.row)?;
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
            && self.current_mut().advance_footer(event)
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
        self.current_mut().mouse(event)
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
        self.current_mut().render(enter, frame, ctx)
    }
}

mod chrome;
mod listings;
pub mod page;
pub(super) mod performance;
pub(super) mod processes;
pub use crate::core::Domain as Tab;
use crossterm::event::KeyCode;
use page::{Page, PageAction, PageCtx, PageIntent};

#[derive(Default)]
pub struct Pages {
    pub processes: processes::ProcessPage,
    performance: performance::PerformancePage,
    listings: listings::Listings,
    pub active: Tab,
    entered: Option<Tab>,
}

impl Pages {
    pub fn set_history_window(&mut self, window: std::time::Duration) {
        self.performance.window = Some(window);
    }
    pub fn editing(&self) -> bool {
        match self.active {
            Tab::Processes => self.processes.editing.is_some(),
            Tab::Performance => false,
            tab => self.listings.get(tab).editing.is_some(),
        }
    }
    pub fn confirm_visible(&self) -> bool {
        match self.active {
            Tab::Processes => self.processes.confirm_visible(),
            Tab::Performance => false,
            tab => self.listings.get(tab).confirm_visible,
        }
    }
    pub fn binding(&self, key: KeyCode) -> Option<PageAction> {
        match self.active {
            Tab::Processes => self.processes.binding(key),
            Tab::Performance => self.performance.binding(key),
            tab => self.listings.get(tab).binding(key),
        }
    }
    fn current(&mut self) -> &mut dyn Page {
        match self.active {
            Tab::Processes => &mut self.processes,
            Tab::Performance => &mut self.performance,
            tab => self.listings.get_mut(tab),
        }
    }
    pub fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        self.current().handle(action, ctx)
    }
    pub fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        let enter = self.entered.replace(self.active) != Some(self.active);
        let page = self.current();
        if enter {
            page.on_enter(ctx)
        }
        page.on_snapshot(ctx);
        page.draw(frame, ctx);
    }
}

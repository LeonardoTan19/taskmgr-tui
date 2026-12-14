mod chrome;
mod listings;
pub mod page;
pub(super) mod performance;
pub(super) mod processes;
pub use crate::core::Domain as Tab;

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
    pub fn focus(&self) -> crate::config::keys::Focus {
        match self.active {
            Tab::Processes => self.processes.focus(),
            Tab::Performance => self.performance.focus(),
            tab => self.listings.get(tab).focus(),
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

#[test]
fn filter_editor_owns_the_entire_status_line() {
    use crate::{collect::Snapshot, ui::FilterAction};
    use ratatui::{Terminal, backend::TestBackend};
    crate::i18n::select("en-US");
    let mut snapshot = Snapshot::default();
    snapshot.processes.data = Some(Vec::new().into());
    let ctx = PageCtx {
        snapshot: &snapshot,
        readonly: false,
        confirm: None,
        termination: "",
        message: Some("accounts-daemon.service  Accounts Service"),
    };
    let mut pages = Pages::default();
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    for tab in [Tab::Processes, Tab::Services, Tab::Startup, Tab::Sessions] {
        pages.active = tab;
        let mut status = |pages: &mut Pages| {
            terminal.draw(|frame| pages.draw(frame, &ctx)).unwrap();
            let buf = terminal.backend().buffer();
            (0..80)
                .map(|x| buf[(x, 10)].symbol())
                .collect::<String>()
                .trim()
                .to_owned()
        };
        assert_eq!(status(&mut pages), ctx.message.unwrap());
        for (action, expected) in [
            (FilterAction::Begin, "Filter ▏"),
            (FilterAction::Input('a'), "Filter a▏"),
            (FilterAction::Erase, "Filter ▏"),
            (FilterAction::Cancel, ctx.message.unwrap()),
        ] {
            pages.handle(PageAction::Filter(action), &ctx);
            assert_eq!(status(&mut pages), expected, "{tab:?}");
        }
    }
}

mod apps;
mod inspector;
mod state;
mod tree;
mod view;
#[cfg(feature = "bench")]
pub use tree::{Sort as ProcessSort, View as ProcessView};

pub use state::{ProcessAction, ProcessPage};

#[cfg(test)]
mod tests;

use crate::ui::{Page, PageAction, PageCtx, PageIntent};

impl Page for ProcessPage {
    fn shortcut(&self, x: u16, y: u16) -> Option<crate::ui::Control> {
        self.shortcuts.at(x, y)
    }
    fn advance_footer(&mut self, event: crossterm::event::MouseEvent) -> bool {
        self.shortcuts.advance(event)
    }
    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        self.pointer(event)
    }
    fn editing(&self) -> bool {
        self.view.filter.draft.is_some()
    }
    fn confirm_visible(&self) -> bool {
        self.confirm_visible
    }

    fn on_snapshot(&mut self, ctx: &PageCtx<'_>) {
        self.on_snapshot(ctx.snapshot);
    }
    fn focus(&self) -> crate::config::keys::Focus {
        use crate::config::keys::Focus;
        if self.inspecting() {
            Focus::Inspector
        } else if self.header.is_some() {
            Focus::Header
        } else {
            Focus::Processes
        }
    }
    fn handle(&mut self, action: PageAction, _: &PageCtx<'_>) -> Option<PageIntent> {
        if let Some(page) = &self.inspector
            && action == PageAction::Processes(ProcessAction::Copy)
        {
            return page.copy().map(PageIntent::Copy);
        }
        match action {
            PageAction::Processes(a @ (ProcessAction::Kill | ProcessAction::KillTree)) => {
                Some(PageIntent::Terminate {
                    tree: a == ProcessAction::KillTree,
                })
            }
            _ => {
                self.handle(action);
                None
            }
        }
    }
    fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        self.draw(frame, ctx)
    }
}

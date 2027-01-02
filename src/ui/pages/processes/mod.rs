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
    fn input(&self) -> crate::ui::PageInput<'_> {
        if let Some(page) = &self.inspector {
            return crate::ui::PageInput {
                confirming: self.confirm_visible,
                ..page.input(&self.shortcuts)
            };
        }
        crate::ui::PageInput::table(
            &self.shortcuts,
            &self.table_input,
            crate::config::keys::Focus::Processes,
            self.view.filter.draft.is_some(),
            self.confirm_visible,
        )
    }
    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        self.pointer(event)
    }
    fn on_snapshot(&mut self, ctx: &PageCtx<'_>) {
        self.on_snapshot(ctx.snapshot);
    }
    fn handle(&mut self, action: PageAction, _: &PageCtx<'_>) -> Option<PageIntent> {
        if let Some(page) = &self.inspector
            && action == PageAction::Copy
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

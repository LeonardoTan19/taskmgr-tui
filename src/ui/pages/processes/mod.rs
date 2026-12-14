mod state;
mod tree;
mod view;

pub use state::{ProcessAction, ProcessPage};

#[cfg(test)]
mod tests;

use crate::ui::{Page, PageAction, PageCtx, PageIntent};
use crossterm::event::KeyCode;

impl Page for ProcessPage {
    fn on_snapshot(&mut self, ctx: &PageCtx<'_>) {
        self.on_snapshot(ctx.snapshot);
    }
    fn binding(&self, key: KeyCode) -> Option<PageAction> {
        use KeyCode::*;
        use ProcessAction::*;
        if self.editing.is_some() || key == Char('f') {
            return super::page::FilterAction::binding(key, self.editing.is_some());
        }
        let action = if self.header.is_some() {
            match key {
                KeyCode::Left => ProcessAction::Left,
                KeyCode::Right => ProcessAction::Right,
                Char(' ') => Sort,
                Esc | Char('s') => Clear,
                _ => return None,
            }
        } else {
            match key {
                Char('t') => Tree,
                Char('s') => Header,
                Char(' ') => Fold,
                Enter => Detail,
                Char('d') => Descendants,
                Esc => Clear,
                Delete | Char('x') => Kill,
                Char('X') => KillTree,
                _ => return None,
            }
        };
        Some(PageAction::Processes(action))
    }
    fn handle(&mut self, action: PageAction, _: &PageCtx<'_>) -> Option<PageIntent> {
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

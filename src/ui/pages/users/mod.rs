mod state;
mod view;

use crate::{
    config::keys::Focus,
    ui::{Page, PageAction, PageCtx, PageIntent},
};
pub(super) use state::UsersPage;

impl Page for UsersPage {
    fn focus(&self) -> Focus {
        Focus::Sessions
    }
    fn editing(&self) -> bool {
        self.list.filter.draft.is_some()
    }

    fn on_snapshot(&mut self, ctx: &PageCtx<'_>) {
        self.list.update(&ctx.snapshot.sessions);
    }
    fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        let view = &ctx.snapshot.sessions;

        self.list.handle(action, view);
        None
    }
    fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        self.draw_list(frame, ctx);
    }
}

mod ops;
mod state;
mod view;

use crate::{
    config::keys::Focus,
    ui::{Page, PageAction, PageCtx, PageIntent},
};
pub(super) use state::ServicesPage;

impl Page for ServicesPage {
    fn input(&self) -> crate::ui::PageInput<'_> {
        self.list.input(Focus::Services, self.confirm_visible)
    }
    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        self.list.mouse(event)
    }
    fn on_snapshot(&mut self, ctx: &PageCtx<'_>) {
        self.list.update(&ctx.snapshot.services);
    }
    fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent> {
        let view = &ctx.snapshot.services;
        if action == PageAction::Toggle {
            let target = self.action(view).map(|(change, _)| change);
            return Some(PageIntent::change(view.state, target));
        }

        self.list.handle(action, view);
        None
    }
    fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        self.draw_list(frame, ctx);
    }
}

use super::UsersPage;
use crate::ui::{PageCtx, Tab, widgets::entry_list::Columns};

const COLUMNS: Columns = Columns {
    tab: Tab::Sessions,
    labels: ["column.user", "column.terminal", "column.session"],
    status_width: 12,
};

impl UsersPage {
    pub(super) fn draw_list(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        let view = &ctx.snapshot.sessions;
        self.list.draw(frame, ctx, view, COLUMNS, None);
    }
}

use super::SessionsPage;
use crate::ui::{PageCtx, Tab, widgets::entry_list::Columns};

const COLUMNS: Columns = Columns {
    tab: Tab::Sessions,
    labels: [
        "table.columns.user",
        "sessions.columns.terminal",
        "sessions.columns.session",
    ],
    status_width: 12,
};

impl SessionsPage {
    pub(super) fn draw_list(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        let view = &ctx.snapshot.sessions;
        self.list.draw(frame, ctx, view, COLUMNS, &[], None);
    }
}

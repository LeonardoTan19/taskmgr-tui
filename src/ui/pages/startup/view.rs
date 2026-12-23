use super::StartupPage;
use crate::ui::{PageCtx, Tab, widgets::entry_list::Columns};
use crate::{config::keys::Binding, ui::widgets::dialog};

const COLUMNS: Columns = Columns {
    tab: Tab::Startup,
    labels: [
        "table.columns.name",
        "table.columns.status",
        "startup.columns.source",
    ],
    status_width: 12,
};

impl StartupPage {
    pub(super) fn draw_list(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        let view = &ctx.snapshot.startup;
        let hint = self.action(view).map(|(_, hint)| (Binding::Startup, hint));
        let footer = self.list.draw(frame, ctx, view, COLUMNS, hint);
        self.confirm_visible =
            dialog::confirm_change(frame, &mut self.list.shortcuts, footer, &ctx.confirm);
    }
}

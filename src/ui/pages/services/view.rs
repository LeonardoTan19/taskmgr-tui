use super::ServicesPage;
use crate::ui::{PageCtx, Tab, widgets::entry_list::Columns};
use crate::{config::keys::Binding, ui::widgets::dialog};

const COLUMNS: Columns = Columns {
    tab: Tab::Services,
    labels: [
        "services.columns.service",
        "table.columns.status",
        "services.columns.description",
    ],
    status_width: 21,
};

impl ServicesPage {
    pub(super) fn draw_list(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        let view = &ctx.snapshot.services;
        let hint = self
            .action(view)
            .filter(|_| !ctx.readonly && view.state == crate::collect::SampleState::Ready)
            .map(|(_, hint)| (Binding::Service, crate::i18n::tr(hint)));
        let footer = self
            .list
            .draw(frame, ctx, view, COLUMNS, hint.as_slice(), None);
        self.confirm_visible =
            dialog::confirm_change(frame, &mut self.list.shortcuts, footer, &ctx.confirm);
    }
}

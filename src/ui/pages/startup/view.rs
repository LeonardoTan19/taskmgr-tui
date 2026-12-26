use super::StartupPage;
use crate::ui::{PageCtx, Tab, widgets::entry_list::Columns};
use crate::{config::keys::Binding, ui::widgets::modal};

use crate::{
    collect::SampleState,
    common::clean_name,
    core::{Entry, EntryStatus},
    i18n::tr,
    ui::{
        layout,
        widgets::{footer::Footer, status_bar, tabs},
    },
};
use ratatui::{Frame, layout::Rect, text::Line, widgets::Paragraph};

const COLUMNS: Columns = Columns {
    tab: Tab::Startup,
    labels: [
        "table.columns.name",
        "table.columns.status",
        "startup.columns.source",
    ],
    status_width: 12,
};

fn missing(rows: &[Entry]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| match row.status {
            EntryStatus::Missing(e) => Some(format!("{}  {e}", clean_name(&row.name))),
            _ => None,
        })
        .collect()
}

impl StartupPage {
    pub(super) fn draw_list(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        use Binding as B;
        self.confirm_visible = false;
        if !layout::fits(frame.area(), Tab::Startup) {
            frame.render_widget(tr("confirmation.resize_or_cancel"), frame.area());
            return;
        }

        let view = &ctx.snapshot.startup;
        let rows = view.data.as_deref().map_or(&[][..], Vec::as_slice);
        let errors = missing(rows);
        if !self.details {
            let banner = (!errors.is_empty()).then(|| {
                format!(
                    "{} ({})  {}",
                    tr("startup.state.missing"),
                    errors.len(),
                    errors.join("  |  ")
                )
            });
            let mut actions = vec![];
            if !ctx.readonly
                && view.state == SampleState::Ready
                && let Some((_, hint)) = self.action(view)
            {
                actions.push((B::Startup, tr(hint)));
            }
            actions.push((B::StartupDetail, tr("actions.detail")));
            let footer = self.list.draw(frame, ctx, view, COLUMNS, &actions, banner);
            self.confirm_visible =
                modal::confirm_change(frame, &mut self.list.shortcuts, footer, &ctx.confirm);
            return;
        }
        let (position, count) = self.list.position();
        let [title, body, status, footer] =
            layout::page_regions(frame.area(), true, ctx.sidebar_collapsed);
        tabs::draw(
            frame,
            title,
            Tab::Startup,
            ctx,
            format!("  {position}/{count}"),
        );
        self.draw_details(frame, body, self.list.selected(view), ctx.readonly, &errors);
        Footer {
            status,
            keys: footer,
            warning: status_bar::health(view),
            toolbar: None,
        }
        .draw(
            frame,
            ctx,
            &mut self.list.shortcuts,
            || {
                format!(
                    "{}  {}/{}",
                    tr("startup.detail.context"),
                    self.offset + 1,
                    self.lines
                )
            },
            &[
                (B::Clear, tr("actions.back")),
                (B::PageUp, tr("actions.page")),
            ],
        );
    }

    fn draw_details(
        &mut self,
        frame: &mut Frame<'_>,
        body: Rect,
        row: Option<&Entry>,
        readonly: bool,
        errors: &[String],
    ) {
        let mut lines = Vec::new();
        let mut field = |label, value: &str| {
            let text = format!("{}  {}", tr(label), clean_name(value));
            crate::ui::text::wrap_field(&mut lines, Line::default(), &text, body.width.into());
        };
        if let Some(row) = row
            && let Some(info) = row.startup_info()
        {
            field("table.columns.name", &row.name);
            field("startup.columns.source", info.source);
            field("startup.columns.scope", info.scope);
            field("table.columns.status", row.status.label());
            if let Some(reason) = info.reason {
                field("startup.detail.readonly", tr(reason));
            } else if readonly {
                field("startup.detail.readonly", tr("commands.readonly"));
            }
            field("startup.detail.path", &row.detail);
            field(
                "startup.detail.command",
                if info.command.is_empty() {
                    "—"
                } else {
                    &info.command
                },
            );
            if !info.context.is_empty() {
                field("startup.detail.context", &info.context);
            }
        }
        for error in errors {
            field("startup.state.missing", error);
        }
        if lines.is_empty() {
            lines.push(tr("table.empty").into());
        }
        self.lines = lines.len();
        self.height = body.height.into();
        self.offset = self.offset.min(self.lines.saturating_sub(self.height));
        frame.render_widget(
            Paragraph::new(
                lines
                    .into_iter()
                    .skip(self.offset)
                    .take(self.height)
                    .collect::<Vec<_>>(),
            ),
            body,
        );
    }
}

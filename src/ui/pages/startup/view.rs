use super::StartupPage;
use crate::ui::{PageCtx, Tab, widgets::entry_list::Columns};
use crate::{config::keys::Binding, ui::widgets::dialog};

use crate::{
    collect::SampleState,
    common::clean_name,
    core::{Entry, EntryStatus},
    i18n::tr,
    ui::{
        layout,
        widgets::{chrome, status_bar},
    },
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Style, Stylize},
    text::Span,
    widgets::Paragraph,
};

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
        let selected = self.list.selected(view);
        let errors = missing(rows);
        let (position, count) = self.list.position();
        let warning = status_bar::health(view);
        let show_status = warning.is_some()
            || ctx.message.is_some()
            || self.list.filter.draft.is_some()
            || !self.list.filter.is_empty()
            || count == 0
            || self.details;
        let [title, mut body, status, footer] = layout::regions(frame.area(), show_status);
        chrome::tabs(
            frame,
            title,
            Tab::Startup,
            ctx,
            format!("  {position}/{count}"),
        );
        if self.details {
            self.draw_details(frame, body, selected, ctx.readonly, &errors);
            status_bar::draw(frame, status, ctx.message, warning, || {
                format!(
                    "{}  {}/{}",
                    tr("startup.detail.context"),
                    self.offset + 1,
                    self.lines
                )
            });
            self.list.shortcuts.draw(
                frame,
                footer,
                &[
                    (B::Clear, tr("actions.back")),
                    (B::PageUp, tr("actions.page")),
                ],
                ctx,
            );
            return;
        }
        if !errors.is_empty() {
            let warning = format!(
                "{} ({})  {}",
                tr("startup.state.missing"),
                errors.len(),
                errors.join("  |  ")
            );
            frame.render_widget(Paragraph::new(warning).yellow(), Rect { height: 1, ..body });
            body.y += 1;
            body.height -= 1;
        }
        self.list.draw_table(frame, body, rows, COLUMNS);
        if let Some(input) = &self.list.filter.draft {
            self.list.shortcuts.editor(frame, status, footer, input);
            return;
        }
        status_bar::draw(frame, status, ctx.message, warning, || {
            if !self.list.filter.is_empty() {
                return status_bar::filter(self.list.filter.text(), count);
            }
            tr("table.empty").into()
        });
        if ctx.confirm.is_none() {
            let mut hints = vec![
                (B::Filter, tr("actions.filter")),
                (B::StartupDetail, tr("actions.detail")),
            ];
            if !self.list.filter.is_empty() {
                hints.push((B::Clear, tr("actions.clear")));
            }
            if !ctx.readonly
                && view.state == SampleState::Ready
                && let Some((_, hint)) = self.action(view)
            {
                hints.insert(1, (B::Startup, tr(hint)));
            }
            hints.push((B::PageUp, tr("actions.page")));
            self.list.shortcuts.draw(frame, footer, &hints, ctx);
        }
        self.confirm_visible =
            dialog::confirm_change(frame, &mut self.list.shortcuts, Some(footer), &ctx.confirm);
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
            let mut part = String::new();
            let mut used = 0;
            for g in Span::raw(text).styled_graphemes(Style::default()) {
                let width = Span::raw(g.symbol).width();
                if used + width > body.width as usize {
                    lines.push(std::mem::take(&mut part));
                    used = 0;
                }
                part.push_str(g.symbol);
                used += width;
            }
            lines.push(part);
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
        frame.render_widget(Paragraph::new(lines[self.offset..].join("\n")), body);
    }
}

use crate::config::keys::Binding as B;
use crate::i18n::tr;
use std::time::{Duration, Instant};

use crate::ui::theme;
use crate::ui::{
    PageCtx, Tab, layout,
    widgets::{metric_card::draw_metric, status_bar, tabs},
};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout,
    },
    style::Stylize,
    widgets::{Block, List, ListItem, ListState},
};

use super::{PerformancePage, Window, metric};
impl PerformancePage {
    pub fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        self.next_column = None;
        let reuse = std::mem::take(&mut self.reuse_metric);
        let area = frame.area();
        if !layout::fits(area, Tab::Performance) {
            frame.render_widget(tr("app.terminal_too_small"), area);
            return;
        }
        self.update(ctx.snapshot);
        let now = Instant::now();
        let window = Window {
            origin: *self.origin.get_or_insert(now),
            now,
            span: self.window.unwrap_or(Duration::from_secs(60)),
        };
        let metric = match self.last_metric.take() {
            Some(mut cached) if reuse => {
                // Points are newest first. Expired peaks must also leave the y-axis scale.
                for curve in &mut cached.series {
                    let keep = curve
                        .values
                        .partition_point(|(t, _)| now.duration_since(*t) <= window.span);
                    curve.values.truncate(keep);
                }
                cached
            }
            _ => metric(ctx.snapshot, &self.rows[self.selected], window),
        };
        let [title, body, status, keys] =
            layout::page_regions(area, ctx.message.is_some() || metric.status.is_some());
        tabs::draw(frame, title, Tab::Performance, ctx, String::new());
        let columns = layout::sidebar(body);
        let [list, detail] = columns.unwrap_or_else(|| {
            // Leave room for the summary and at least four chart rows when possible.
            let rows = body
                .height
                .saturating_sub(metric.detail.lines().count() as u16 + 4);
            let height = (body.height / 3).min(rows).clamp(1, 5);
            Layout::vertical([Length(height), Fill(1)]).areas(body)
        });
        let height = usize::from(list.height);
        self.offset = crate::ui::widgets::selection::offset(
            self.offset,
            self.selected,
            self.rows.len(),
            height,
        );
        let items = self.rows.iter().skip(self.offset).take(height).map(|r| {
            let item = ListItem::new(r.label.as_str());
            if r.item.is_none() { item.bold() } else { item }
        });
        let mut menu = List::new(items)
            .highlight_style(theme::palette().selected_row())
            .highlight_symbol(theme::SELECTION_MARKER);
        let mut menu_area = list;
        if columns.is_some() {
            menu = menu.block(Block::new().borders(ratatui::widgets::Borders::RIGHT));
        } else if self.rows.len() > height {
            menu_area.width -= 1;
        }
        let mut state = ListState::default().with_selected(Some(self.selected - self.offset));
        frame.render_stateful_widget(menu, menu_area, &mut state);
        self.scroll.draw(frame, list, self.rows.len(), self.offset);
        self.next_column = draw_metric(frame, detail, &metric, window);
        status_bar::draw(
            frame,
            status,
            ctx.message,
            metric.status.clone(),
            String::new,
        );
        self.last_metric = Some(metric);
        self.shortcuts.draw(
            frame,
            keys,
            &[
                (
                    B::Toggle,
                    if self.rows[self.selected].count > 0 {
                        tr("actions.toggle")
                    } else {
                        ""
                    },
                ),
                (B::Left, tr("performance.actions.level")),
                (B::PageUp, tr("performance.actions.category")),
            ],
            ctx,
        );
    }
}

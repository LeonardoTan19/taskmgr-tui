use crate::config::keys::Binding as B;
use crate::i18n::tr;
use std::time::{Duration, Instant};

use crate::ui::{
    PageCtx, Tab, layout,
    widgets::{footer::Footer, metric_card::draw_metric, tabs},
};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout,
    },
};

use super::{Category, PerformancePage, Window, cpu, metric};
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
        let now = self.frozen_at.unwrap_or_else(Instant::now);
        let window = Window {
            origin: *self.origin.get_or_insert(now),
            now,
            span: self.window.unwrap_or(Duration::from_secs(60)),
        };
        // Only chart ticks reuse the same snapshot and menu rows.
        if reuse {
            for metric in self
                .metrics
                .values_mut()
                .chain(self.grid_metrics.values_mut())
            {
                metric.expire(window);
            }
        } else {
            self.metrics.clear();
            self.grid_metrics.clear();
        }
        let selected = &self.rows[self.selected];
        let metric = self
            .metrics
            .entry(self.selected)
            .or_insert_with(|| metric(ctx.snapshot, selected, window));
        let [title, body, status, keys] = layout::page_regions(
            area,
            ctx.message.is_some() || metric.status.is_some(),
            ctx.sidebar_collapsed,
        );
        tabs::draw_underlined_title(frame, title, Tab::Performance, ctx, String::new());
        let columns = layout::sidebar(body);
        let [list, detail] = columns.unwrap_or_else(|| {
            // Leave room for the summary and at least four chart rows when possible.
            let rows = body
                .height
                .saturating_sub(metric.detail.lines().count() as u16 + 4);
            let height = (body.height / 3).min(rows).clamp(1, 5);
            Layout::vertical([Length(height), Fill(1)]).areas(body)
        });
        let can_grid = selected.category == Category::Cpu
            && ctx
                .snapshot
                .system
                .data
                .as_ref()
                .is_some_and(|s| s.cores.len() > 1)
            && detail.width >= 22
            && detail.height >= 9;
        self.next_column = if self.cpu_grid && can_grid {
            cpu::draw_grid(
                frame,
                detail,
                &ctx.snapshot.system,
                selected.item.as_ref(),
                &mut self.grid_metrics,
                window,
            )
        } else {
            let detail = if selected.category == Category::Cpu && selected.item.is_none() {
                cpu::draw_stats(frame, detail, ctx.snapshot.system.data.as_deref())
            } else {
                detail
            };
            draw_metric(frame, detail, metric, window)
        };
        let warning = metric.status.clone();
        self.draw_menu(frame, list, columns.is_some(), ctx.snapshot, window);
        Footer {
            status,
            keys,
            warning,
            toolbar: layout::desktop(area).then_some(title),
        }
        .draw(
            frame,
            ctx,
            &mut self.shortcuts,
            String::new,
            &[
                (B::ToggleSystem, tr("tabs.system")),
                (
                    B::Toggle,
                    if self.rows[self.selected].count > 0 {
                        tr("actions.toggle")
                    } else {
                        ""
                    },
                ),
                (
                    B::CpuGrid,
                    if !can_grid {
                        ""
                    } else if self.cpu_grid {
                        tr("performance.actions.chart")
                    } else {
                        tr("performance.actions.grid")
                    },
                ),
                (B::Left, tr("performance.actions.level")),
                (B::PageUp, tr("performance.actions.category")),
            ],
        );
    }
}

use crate::config::keys::Binding as B;
use crate::i18n::tr;
use std::time::{Duration, Instant};

use crate::ui::theme::palette;
use crate::{
    common::bytes,
    ui::{
        PageCtx, Tab, layout,
        widgets::{chrome, status_bar},
    },
};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout, Rect,
    },
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, List, ListItem, ListState, Paragraph},
};

use super::{Metric, PerformancePage, Series, Unit, Window, metric, rate};
impl PerformancePage {
    pub fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        let area = frame.area();
        if !layout::fits(area, Tab::Performance) {
            frame.render_widget(tr("dialog.small"), area);
            return;
        }
        self.update(ctx.snapshot);
        let window = Window {
            now: Instant::now(),
            span: self.window.unwrap_or(Duration::from_secs(60)),
        };
        let metric = metric(ctx.snapshot, &self.rows[self.selected], window);
        let [title, body, status, keys] = layout::regions(area);
        chrome::tabs(frame, title, Tab::Performance, ctx.readonly, String::new());
        let [list, detail] = if body.width >= 68 {
            Layout::horizontal([Length(24), Fill(1)]).areas(body)
        } else {
            Layout::vertical([Length((body.height / 3).clamp(1, 5)), Fill(1)]).areas(body)
        };
        let height = usize::from(if list.height >= 3 {
            list.height - 2
        } else {
            list.height
        });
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
            .highlight_style(
                Style::new()
                    .bg(palette().selection)
                    .fg(palette().accent)
                    .bold(),
            )
            .highlight_symbol("› ");
        let mut viewport = list;
        let mut menu_area = list;
        if list.height >= 3 {
            let block = Block::bordered().title(tr("perf.title"));
            viewport = block.inner(list);
            viewport.width += 1; // Draw the track on the right border.
            menu = menu.block(block);
        } else if self.rows.len() > usize::from(list.height) {
            menu_area.width -= 1;
        }
        let mut state = ListState::default().with_selected(Some(self.selected - self.offset));
        frame.render_stateful_widget(menu, menu_area, &mut state);
        self.scroll
            .draw(frame, viewport, self.rows.len(), self.offset);
        draw_metric(frame, detail, &metric, window);
        status_bar::draw(frame, status, ctx.message, || metric.status);
        self.shortcuts.draw(
            frame,
            keys,
            &[
                (B::Toggle, tr("key.toggle")),
                (B::Left, tr("key.level")),
                (B::PageUp, tr("key.category")),
            ],
            true,
        );
    }
}

pub(super) fn draw_metric(frame: &mut Frame<'_>, area: Rect, metric: &Metric, window: Window) {
    let [summary, chart] = Layout::vertical([
        Length(((metric.detail.lines().count() + 2) as u16).min(area.height)),
        Fill(1),
    ])
    .areas(area);
    frame.render_widget(
        Paragraph::new(metric.detail.clone())
            .block(Block::bordered().title(tr("perf.current")))
            .fg(palette().accent),
        summary,
    );
    if metric.series.is_empty() || chart.height < 4 || chart.width < 18 {
        return;
    }
    // Keep the key outside the plot, including when the graph is short.
    let mut legend = Line::default();
    for series in &metric.series {
        legend.push_span(Span::styled(format!("●{} ", series.name), series.color));
    }
    if legend.width() + 10 <= chart.width as usize {
        legend.spans.insert(0, Span::raw(tr("perf.history")));
    }
    let block = Block::bordered().title(legend);
    let inner = block.inner(chart);
    frame.render_widget(block, chart);
    let max = match metric.unit {
        Unit::Percent => 100.,
        Unit::Bytes(capacity) if capacity > 0. => capacity,
        _ => {
            metric
                .series
                .iter()
                .flat_map(|s| &s.values)
                .map(|(_, v)| *v)
                .fold(1., f64::max)
                * 1.1
        }
    };
    let top = match metric.unit {
        Unit::Percent => "100%".into(),
        Unit::Bytes(_) => bytes(max as u64),
        Unit::Rate => rate(Some(max as u64)),
    };
    let [body, time] = Layout::vertical([Fill(1), Length(1)]).areas(inner);
    let label_width = if top.len() + 9 <= body.width as usize {
        top.len() as u16 + 1
    } else {
        0
    };
    let [labels, plot] = Layout::horizontal([Length(label_width), Fill(1)]).areas(body);
    if label_width > 0 {
        frame.render_widget(Line::from(top).dark_gray(), labels);
        if labels.height > 1 {
            frame.render_widget(
                Line::from("0").dark_gray(),
                Rect::new(labels.x, labels.bottom() - 1, labels.width, 1),
            );
        }
    }
    let [left, right] = Layout::horizontal([Fill(1), Length(4)]).areas(time);
    frame.render_widget(
        Line::from(format!("-{}s", window.span.as_secs_f64())).dark_gray(),
        left,
    );
    frame.render_widget(Line::from(tr("perf.now")).dark_gray(), right);
    draw_bars(frame, plot, &metric.series, window, max);
}

// A terminal cell has a single foreground color. Bin samples by display column,
// then paint only the exposed segment of each bar, from shortest to tallest.
pub(super) fn draw_bars(
    frame: &mut Frame<'_>,
    plot: Rect,
    series: &[Series],
    window: Window,
    max: f64,
) {
    if plot.is_empty() || series.is_empty() {
        return;
    }
    let width = usize::from(plot.width);
    let span = window.span.as_secs_f64();
    let mut columns = vec![None::<f64>; width * series.len()];
    for (i, curve) in series.iter().enumerate() {
        for &(t, value) in &curve.values {
            let age = window.now.saturating_duration_since(t).as_secs_f64();
            let x = ((1. - age / span) * (width - 1) as f64).round() as usize;
            let peak = &mut columns[x * series.len() + i];
            *peak = Some(peak.map_or(value, |prev| prev.max(value)));
        }
    }
    let buf = frame.buffer_mut();
    let mut bars = Vec::with_capacity(series.len());
    for (x, column) in columns.chunks_exact(series.len()).enumerate() {
        bars.clear();
        bars.extend(
            column
                .iter()
                .enumerate()
                .filter_map(|(i, v)| v.map(|v| (v, i))),
        );
        bars.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Keep the full height even if two boundaries fall in the same cell.
        let dots_for = |value: f64| {
            (value / max * plot.height as f64 * 4.)
                .round()
                .clamp(1., plot.height as f64 * 4.) as u32
        };
        let Some(&(peak, _)) = bars.last() else {
            continue;
        };
        let peak_dots = dots_for(peak);
        let mut filled = 0;
        for &(value, i) in &bars {
            let height = dots_for(value).div_ceil(4);
            for y in filled..height {
                let symbol = match peak_dots - y * 4 {
                    1 => '⣀',
                    2 => '⣤',
                    3 => '⣶',
                    _ => '⣿',
                };
                buf[(plot.x + x as u16, plot.bottom() - 1 - y as u16)]
                    .set_char(symbol)
                    .set_fg(series[i].color);
            }
            filled = height;
        }
    }
}

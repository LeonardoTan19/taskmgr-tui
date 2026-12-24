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
            layout::regions(area, ctx.message.is_some() || metric.status.is_some());
        chrome::tabs(frame, title, Tab::Performance, ctx, String::new());
        let side_by_side = body.width >= 68;
        let [list, detail] = if side_by_side {
            Layout::horizontal([Length(24), Fill(1)]).areas(body)
        } else {
            Layout::vertical([Length((body.height / 3).clamp(1, 5)), Fill(1)]).areas(body)
        };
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
            .highlight_style(
                Style::new()
                    .bg(palette().selection)
                    .fg(palette().accent)
                    .bold(),
            )
            .highlight_symbol("› ");
        let mut menu_area = list;
        if side_by_side {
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

pub(super) fn draw_metric(
    frame: &mut Frame<'_>,
    area: Rect,
    metric: &Metric,
    window: Window,
) -> Option<Instant> {
    let [summary, chart] = Layout::vertical([
        Length((metric.detail.lines().count() as u16).min(area.height)),
        Fill(1),
    ])
    .areas(area);
    frame.render_widget(
        Paragraph::new(metric.detail.clone()).fg(palette().accent),
        summary,
    );
    if metric.series.is_empty() || chart.height < 4 || chart.width < 18 {
        return None;
    }
    // Keep the key outside the plot, including when the graph is short.
    let mut legend = Line::default();
    for series in &metric.series {
        legend.push_span(Span::styled(format!("●{} ", series.name), series.color));
    }
    if legend.width() + 10 <= chart.width as usize {
        legend.spans.insert(0, Span::raw(tr("performance.history")));
    }
    let block = Block::new()
        .borders(ratatui::widgets::Borders::TOP)
        .title(legend);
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
    frame.render_widget(Line::from(tr("performance.now")).dark_gray(), right);
    draw_bars(frame, plot, &metric.series, window, max)
}

// A terminal cell has a single foreground color. Bin samples by display column,
// then paint only the exposed segment of each bar, from shortest to tallest.
pub(super) fn draw_bars(
    frame: &mut Frame<'_>,
    plot: Rect,
    series: &[Series],
    window: Window,
    max: f64,
) -> Option<Instant> {
    if plot.is_empty() || series.is_empty() || window.span.is_zero() {
        return None;
    }
    let width = usize::from(plot.width);
    // Anchor all samples to the same monotonic grid. Extra draws caused by
    // input must neither move the grid nor restart the column timer.
    let step =
        (window.span / u32::from(plot.width.saturating_sub(1).max(1))).max(Duration::from_nanos(1));
    let phase = window.now.duration_since(window.origin).as_nanos() % step.as_nanos();
    let phase = Duration::new(
        (phase / 1_000_000_000) as u64,
        (phase % 1_000_000_000) as u32,
    );
    let boundary = window.now - phase;
    let mut populated = false;
    let mut columns = vec![None::<(f64, f64)>; width * series.len()];
    for (i, curve) in series.iter().enumerate() {
        for &(t, value) in &curve.values {
            if t > window.now || window.now.duration_since(t) > window.span {
                continue;
            }
            let age = boundary.saturating_duration_since(t);
            let offset = age.as_nanos().div_ceil(step.as_nanos());
            let x = (width - 1).saturating_sub(offset as usize);
            populated = true;
            let (low, high) = columns[x * series.len() + i].get_or_insert((value, value));
            *low = low.min(value);
            *high = high.max(value);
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
                .filter_map(|(i, v)| v.map(|(low, high)| (high, low, i))),
        );
        bars.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Keep the full height even if two boundaries fall in the same cell.
        let dots_for = |value: f64| {
            (value / max * plot.height as f64 * 4.)
                .round()
                .clamp(1., plot.height as f64 * 4.) as u32
        };
        let Some(&(peak, _, _)) = bars.last() else {
            continue;
        };
        let peak_dots = dots_for(peak);
        let mut filled = 0;
        for &(high, low, i) in &bars {
            let height = dots_for(high).div_ceil(4);
            let low_dots = if low == high {
                peak_dots
            } else {
                dots_for(low)
            };
            for y in filled..height {
                let symbol = bar_cell(low_dots.saturating_sub(y * 4), peak_dots - y * 4);
                buf[(plot.x + x as u16, plot.bottom() - 1 - y as u16)]
                    .set_char(symbol)
                    .set_fg(series[i].color);
            }
            filled = height;
        }
    }
    if populated {
        boundary.checked_add(step)
    } else {
        None
    }
}

// Braille dots run from bottom to top as 7,3,2,1 on the left and
// 8,6,5,4 on the right. Equal extrema form the original solid bar.
fn bar_cell(low: u32, high: u32) -> char {
    const LEFT: [u32; 5] = [0, 0x40, 0x44, 0x46, 0x47];
    const RIGHT: [u32; 5] = [0, 0x80, 0xa0, 0xb0, 0xb8];
    char::from_u32(0x2800 | LEFT[low.min(4) as usize] | RIGHT[high.min(4) as usize]).unwrap()
}

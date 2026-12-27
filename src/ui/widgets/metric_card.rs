use crate::{
    common::bytes,
    i18n::tr,
    ui::{text::rate, theme, widgets::status_bar},
};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout, Rect,
    },
    style::{Color, Stylize},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use std::time::{Duration, Instant};

pub struct Metric {
    pub detail: String,
    pub readings: [String; 2],
    pub status: Option<status_bar::Status>,
    pub series: Vec<Series>,
    pub unit: Unit,
}
pub enum Unit {
    Percent,
    Bytes(f64),
    Rate,
    NetworkRate,
}
pub struct Series {
    pub color: Color,
    pub name: &'static str,
    /// Newest first, so the first sample in each column is its closing value.
    pub values: Vec<(Instant, Option<f64>)>,
}

#[derive(Clone, Copy)]
pub struct Window {
    pub origin: Instant,
    pub now: Instant,
    pub span: Duration,
}

impl Metric {
    pub fn expire(&mut self, window: Window) {
        // Points are newest first. Expired peaks must leave the y-axis scale.
        for curve in &mut self.series {
            let keep = curve
                .values
                .partition_point(|(t, _)| window.now.duration_since(*t) <= window.span);
            curve.values.truncate(keep);
        }
    }

    fn max(&self) -> f64 {
        match self.unit {
            Unit::Percent => 100.,
            Unit::Bytes(capacity) if capacity > 0. => capacity,
            _ => {
                self.series
                    .iter()
                    .flat_map(|s| &s.values)
                    .filter_map(|(_, v)| *v)
                    .fold(1., f64::max)
                    * 1.1
            }
        }
    }
}

pub fn draw_trend(
    frame: &mut Frame<'_>,
    plot: Rect,
    metric: &Metric,
    window: Window,
) -> Option<Instant> {
    draw_bars(frame, plot, &metric.series, window, metric.max())
}

fn network_plot(
    frame: &mut Frame<'_>,
    chart: Rect,
    mut legend: Line<'_>,
    top: String,
    window: Window,
) -> Rect {
    if legend.width() + 10 <= chart.width as usize {
        legend.spans.insert(0, Span::raw(tr("performance.history")));
    }
    let block = Block::new()
        .borders(ratatui::widgets::Borders::TOP)
        .title(legend);
    let inner = block.inner(chart);
    frame.render_widget(block, chart);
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
    plot
}

pub fn draw_metric(
    frame: &mut Frame<'_>,
    area: Rect,
    metric: &Metric,
    window: Window,
) -> Option<Instant> {
    let network = matches!(metric.unit, Unit::NetworkRate);
    let inset = u16::from(!network && area.width >= 44);
    let area = Rect::new(area.x + inset, area.y, area.width - 2 * inset, area.height);
    let [summary, chart] = Layout::vertical([
        Length((metric.detail.lines().count() as u16).min(area.height)),
        Fill(1),
    ])
    .areas(area);
    let detail = if network
        && metric
            .detail
            .lines()
            .nth(1)
            .is_some_and(|rates| Line::from(rates).width() > usize::from(area.width))
    {
        let [rx, tx] = &metric.readings;
        Paragraph::new(format!(
            "↓ {rx}
↑ {tx}"
        ))
    } else {
        Paragraph::new(metric.detail.as_str())
    };
    frame.render_widget(detail.bold().fg(theme::TEXT), summary);
    if metric.series.is_empty() || chart.height < 4 || chart.width < 18 {
        return None;
    }
    // Keep the key outside the plot, including when the graph is short.
    let mut legend = Line::default();
    for series in &metric.series {
        let label = if network {
            format!("●{} ", series.name)
        } else {
            format!("● {}  ", series.name)
        };
        legend.push_span(Span::raw(label).fg(series.color));
    }
    let max = metric.max();
    let top = match metric.unit {
        Unit::Percent => "100%".into(),
        Unit::Bytes(_) => bytes(max as u64),
        Unit::Rate | Unit::NetworkRate => rate(Some(max as u64)),
    };
    if network {
        let plot = network_plot(frame, chart, legend, top, window);
        return draw_bars(frame, plot, &metric.series, window, max);
    }
    let [mut key, plot, time] = Layout::vertical([Length(1), Fill(1), Length(1)]).areas(chart);
    let duration = format!("-{}s", window.span.as_secs_f64());
    // Move the scale between the time labels when the legend needs the whole key.
    let scale = if legend.width() + top.len() < key.width as usize {
        let width = top.len() as u16 + 1;
        key.width -= width;
        Rect::new(key.right(), key.y, width, 1)
    } else {
        let width = time.width.saturating_sub(duration.len() as u16 + 6);
        Rect::new(time.right() - 5 - width, time.y, width, 1)
    };
    let history = Span::raw(tr("performance.history").trim_start()).fg(theme::MUTED);
    if legend.width() + history.width() <= key.width as usize {
        legend.spans.insert(0, history);
    }
    frame.render_widget(legend, key);
    if scale.width as usize >= top.len() {
        frame.render_widget(Line::from(top).fg(theme::MUTED).right_aligned(), scale);
    }
    if !crossterm::style::Colored::ansi_color_disabled_memoized() {
        draw_grid(frame, plot);
    }
    let [left, right] = Layout::horizontal([Fill(1), Length(4)]).areas(time);
    frame.render_widget(Line::from(duration).fg(theme::MUTED), left);
    frame.render_widget(Line::from(tr("performance.now")).fg(theme::MUTED), right);
    draw_bars(frame, plot, &metric.series, window, max)
}

fn draw_grid(frame: &mut Frame<'_>, plot: Rect) {
    let buf = frame.buffer_mut();
    let dx = (plot.width / 8).max(6);
    let dy = (plot.height / 5).max(3);
    for y in 0..plot.height {
        for x in 0..plot.width {
            let symbol = match (x % dx == 0, y % dy == 0) {
                (true, true) => '┼',
                (true, false) => '│',
                (false, true) => '─',
                (false, false) => continue,
            };
            buf[(plot.x + x, plot.y + y)]
                .set_char(symbol)
                .set_fg(theme::RULE);
        }
    }
}

// A terminal cell has a single foreground color. Bin samples by display column,
// then paint only the exposed segment of each bar, from shortest to tallest.
fn draw_bars(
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
    let mut columns = vec![None::<(f64, f64, bool)>; width * series.len()];
    for (i, curve) in series.iter().enumerate() {
        let mut newer = None;
        let mut live_edge = true;
        for &(t, value) in &curve.values {
            if t > window.now || window.now.duration_since(t) > window.span {
                continue;
            }
            // A missing sample breaks both interpolation and the live-edge hold.
            let Some(value) = value else {
                newer = None;
                live_edge = false;
                continue;
            };
            let age = boundary.saturating_duration_since(t);
            let offset = age.as_nanos().div_ceil(step.as_nanos());
            let x = (width - 1).saturating_sub(offset as usize);
            populated = true;
            // Walk backwards from the live edge. Between occupied columns,
            // connect the older column's last sample to the newer one's first.
            if live_edge {
                newer = Some((width, value));
                live_edge = false;
            }
            if let Some((right, target)) = newer {
                for col in x + 1..right {
                    let fraction = (col - x) as f64 / (right - x) as f64;
                    let estimate = value + (target - value) * fraction;
                    columns[col * series.len() + i] = Some((estimate, estimate, true));
                }
            }
            newer = Some((x, value));
            let (low, high, _) = columns[x * series.len() + i].get_or_insert((value, value, false));
            *low = low.min(value);
            *high = high.max(value);
        }
    }
    if !populated {
        return None;
    }
    let buf = frame.buffer_mut();
    let mut bars = Vec::with_capacity(series.len());
    let dots = f64::from(plot.height) * 4.;
    let dots_for = |value: f64| (value / max * dots).round().clamp(1., dots) as u32;
    for (x, column) in columns.chunks_exact(series.len()).enumerate() {
        bars.clear();
        for (i, sample) in column.iter().enumerate() {
            if let Some((low, high, estimated)) = *sample {
                bars.push((high, low, i, estimated));
            }
        }
        // At equal heights a real sample takes precedence over an estimate.
        bars.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.3.cmp(&b.3)));
        let Some(&(peak, _, _, _)) = bars.last() else {
            continue;
        };
        // Keep the full height even if two boundaries fall in the same cell.
        let peak_dots = dots_for(peak);
        let mut filled = 0;
        for &(high, low, i, _) in &bars {
            let height = dots_for(high).div_ceil(4);
            let low_dots = if low == high {
                peak_dots
            } else {
                dots_for(low)
            };
            for y in filled..height {
                let symbol = bar_cell(low_dots.saturating_sub(y * 4), peak_dots - y * 4);
                let cell = &mut buf[(plot.x + x as u16, plot.bottom() - 1 - y as u16)];
                let color = series[i].color;
                cell.set_char(symbol).set_fg(color);
            }
            filled = height;
        }
    }
    boundary.checked_add(step)
}

// Braille dots run from bottom to top as 7,3,2,1 on the left and
// 8,6,5,4 on the right. Equal extrema form the original solid bar.
fn bar_cell(low: u32, high: u32) -> char {
    const LEFT: [u32; 5] = [0, 0x40, 0x44, 0x46, 0x47];
    const RIGHT: [u32; 5] = [0, 0x80, 0xa0, 0xb0, 0xb8];
    char::from_u32(0x2800 | LEFT[low.min(4) as usize] | RIGHT[high.min(4) as usize]).unwrap()
}

#[cfg(test)]
mod tests;

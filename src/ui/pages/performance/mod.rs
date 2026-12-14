//! Read-only performance explorer. Selection and scrolling are local to this page.
use crate::i18n::tr;
use std::time::{Duration, Instant};

use crate::ui::theme::palette;
use crate::{
    collect::{DomainView, SampleState},
    ui::{PageAction, PageCtx},
};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout, Rect,
    },
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, List, ListItem, ListState, Paragraph},
};

mod tree;
use tree::{Category, Item, Row};
pub use tree::{PerformanceAction, PerformancePage};

struct Metric {
    detail: String,
    status: (String, Color),
    series: Vec<Series>,
    unit: Unit,
}
enum Unit {
    Percent,
    Bytes,
    Rate,
}
struct Series {
    color: Color,
    name: &'static str,

    values: Vec<(Instant, f64)>,
}

impl PerformancePage {
    pub fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        let area = frame.area();
        if area.width < 22 || area.height < 5 {
            frame.render_widget(tr("dialog.small"), area);
            return;
        }
        self.update(ctx.snapshot);
        let window = Window {
            now: Instant::now(),
            span: self.window.unwrap_or(Duration::from_secs(60)),
        };
        let metric = metric(ctx.snapshot, &self.rows[self.selected], window);
        let [title, body, status, keys] =
            Layout::vertical([Length(1), Fill(1), Length(1), Length(1)]).areas(area);
        super::chrome::tabs(
            frame,
            title,
            super::Tab::Performance,
            ctx.readonly,
            String::new(),
        );
        let [list, detail] = if body.width >= 68 {
            Layout::horizontal([Length(24), Fill(1)]).areas(body)
        } else {
            Layout::vertical([Length((body.height / 3).clamp(1, 5)), Fill(1)]).areas(body)
        };
        let items = self.rows.iter().map(|r| {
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
        if list.height >= 3 {
            menu = menu.block(Block::bordered().title(tr("perf.title")));
        }
        let mut state = ListState::default()
            .with_offset(self.offset.min(self.selected))
            .with_selected(Some(self.selected));
        frame.render_stateful_widget(menu, list, &mut state);
        self.offset = state.offset();
        draw_metric(frame, detail, &metric, window);
        let text = ctx.message.unwrap_or(&metric.status.0);
        frame.render_widget(
            Paragraph::new(text).bg(palette().panel).fg(metric.status.1),
            status,
        );
        super::chrome::hints(
            frame,
            keys,
            &[tr("key.toggle"), tr("key.level"), tr("key.category")],
            true,
        );
    }
}

fn health<T>(domain: &DomainView<T>) -> (String, Color) {
    let age = domain.sampled_instant.map(|t| t.elapsed());
    let state = match domain.state {
        SampleState::Pending => tr("health.pending").to_owned(),
        SampleState::Ready => tr("health.ready").to_owned(),
        SampleState::Failed(error) => msg!("health.error", error = error),
        SampleState::Stopped => tr("health.stopped").to_owned(),
    };
    if !matches!(domain.state, SampleState::Ready)
        || age.is_some_and(|a| a > domain.interval.saturating_mul(3))
    {
        (
            format!(
                " {state}{}",
                age.map(|a| msg!("health.age", seconds = a.as_secs()))
                    .unwrap_or_default()
            ),
            Color::Yellow,
        )
    } else {
        (
            msg!(
                "health.period",
                state = state,
                interval = format!("{:?}", domain.interval)
            ),
            Color::Gray,
        )
    }
}
#[derive(Clone, Copy)]
struct Window {
    now: Instant,
    span: Duration,
}
fn series<T>(
    window: Window,
    d: &DomainView<T>,
    name: &'static str,
    color: Color,
    value: impl Fn(&T) -> Option<f64>,
) -> Series {
    Series {
        name,
        color,
        values: d
            .history
            .iter()
            .rev()
            .take_while(|(t, _)| window.now.saturating_duration_since(*t) <= window.span)
            .filter_map(|(t, v)| value(v).filter(|x| x.is_finite()).map(|v| (*t, v)))
            .collect(),
    }
}
fn pct(v: Option<f32>) -> String {
    v.filter(|x| x.is_finite())
        .map(|v| format!("{v:.1}%"))
        .unwrap_or_else(|| "—".into())
}
fn bytes(v: u64) -> String {
    let mut n = v as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if n < 1024. || unit == "EiB" {
            return format!("{n:.1} {unit}");
        }
        n /= 1024.;
    }
    String::new()
}
fn rate(v: Option<u64>) -> String {
    v.map(|v| format!("{}/s", bytes(v)))
        .unwrap_or_else(|| "—".into())
}
fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                '�'
            } else {
                c
            }
        })
        .collect()
}
// A group shows the highest observed value per metric, never a sum of
// potentially overlapping mount points or virtual interfaces.
fn peak<T: Ord>(values: impl Iterator<Item = Option<T>>) -> Option<T> {
    values.flatten().max()
}

fn metric(s: &crate::collect::Snapshot, row: &Row, window: Window) -> Metric {
    let d = &s.system;
    let item = row.item.as_ref();
    let id = match item {
        Some(Item::Device(id)) => Some(id.as_str()),
        _ => None,
    };
    match row.category {
        Category::Cpu => {
            let (name, i) = match item {
                Some(Item::Core(i)) => (msg!("perf.logical", i = i), Some(*i)),
                _ => (tr("perf.cpu").into(), None),
            };
            let value = |v: &crate::core::SystemInfo| match i {
                Some(i) => v.cores.get(i).copied().flatten(),
                None => v.cpu_percent,
            };
            Metric {
                detail: format!("{name}  {}", pct(d.data.as_deref().and_then(value))),
                status: health(d),
                series: vec![series(window, d, "CPU", palette().accent, |v| {
                    value(v).map(f64::from)
                })],
                unit: Unit::Percent,
            }
        }
        Category::Memory => {
            let mut curves = vec![];
            if item != Some(&Item::Swap) {
                curves.push(series(window, d, tr("perf.ram"), palette().accent, |v| {
                    Some(v.memory_used as f64)
                }))
            }
            if item != Some(&Item::Ram) {
                curves.push(series(
                    window,
                    d,
                    tr("perf.swap"),
                    palette().secondary,
                    |v| Some(v.swap_used as f64),
                ))
            }
            let detail = d
                .data
                .as_ref()
                .map(|v| {
                    let ram = msg!(
                        "perf.memory",
                        used = bytes(v.memory_used),
                        total = bytes(v.memory_total),
                        free = bytes(v.memory_available)
                    );
                    let swap = msg!(
                        "perf.swap_detail",
                        used = bytes(v.swap_used),
                        total = bytes(v.swap_total)
                    );
                    match item {
                        Some(Item::Ram) => ram,
                        Some(Item::Swap) => swap,
                        _ => format!("{ram}\n{swap}"),
                    }
                })
                .unwrap_or_else(|| tr("perf.no_memory").into());
            Metric {
                detail,
                status: health(d),
                series: curves,
                unit: Unit::Bytes,
            }
        }
        Category::Disk => {
            let d = &s.disks;
            let Some(rows) = d.data.as_ref().filter(|r| !r.is_empty()) else {
                return empty(tr("perf.disk"), d);
            };
            let selected = rows.iter().find(|v| Some(v.id.as_str()) == id);
            let read = |r: &[crate::core::DiskInfo]| {
                peak(
                    r.iter()
                        .filter(|v| id.is_none_or(|i| v.id == i))
                        .map(|v| v.read_bps),
                )
            };
            let write = |r: &[crate::core::DiskInfo]| {
                peak(
                    r.iter()
                        .filter(|v| id.is_none_or(|i| v.id == i))
                        .map(|v| v.write_bps),
                )
            };
            let name = if let Some(v) = selected.or_else(|| (rows.len() == 1).then(|| &rows[0])) {
                msg!(
                    "perf.capacity",
                    device = clean(&v.name),
                    used = bytes(v.total.saturating_sub(v.available)),
                    total = bytes(v.total),
                    free = bytes(v.available)
                )
            } else {
                msg!("perf.disks", count = rows.len())
            };
            Metric {
                detail: msg!(
                    "perf.io",
                    name = name,
                    read = rate(read(rows)),
                    write = rate(write(rows))
                ),
                status: health(d),
                series: vec![
                    series(window, d, tr("perf.read"), palette().accent, |r| {
                        read(r).map(|v| v as f64)
                    }),
                    series(window, d, tr("perf.write"), palette().secondary, |r| {
                        write(r).map(|v| v as f64)
                    }),
                ],
                unit: Unit::Rate,
            }
        }
        Category::Network => {
            let d = &s.networks;
            let Some(rows) = d.data.as_ref().filter(|r| !r.is_empty()) else {
                return empty(tr("perf.network"), d);
            };
            let rx = |r: &[crate::core::NetworkInfo]| {
                peak(
                    r.iter()
                        .filter(|v| id.is_none_or(|i| v.id == i))
                        .map(|v| v.rx_bps),
                )
            };
            let tx = |r: &[crate::core::NetworkInfo]| {
                peak(
                    r.iter()
                        .filter(|v| id.is_none_or(|i| v.id == i))
                        .map(|v| v.tx_bps),
                )
            };
            let name = rows.iter().find(|v| Some(v.id.as_str()) == id).map_or_else(
                || msg!("perf.interfaces", count = rows.len()),
                |v| clean(&v.name),
            );
            Metric {
                detail: msg!(
                    "perf.traffic",
                    name = name,
                    received = rate(rx(rows)),
                    sent = rate(tx(rows))
                ),
                status: health(d),
                series: vec![
                    series(window, d, tr("perf.receive"), palette().accent, |r| {
                        rx(r).map(|v| v as f64)
                    }),
                    series(window, d, tr("perf.send"), palette().secondary, |r| {
                        tx(r).map(|v| v as f64)
                    }),
                ],
                unit: Unit::Rate,
            }
        }
        Category::Gpu => {
            let d = &s.gpus;
            let Some(rows) = d.data.as_ref().filter(|r| !r.is_empty()) else {
                return empty("GPU", d);
            };
            let usage = |r: &[crate::core::GpuInfo]| {
                r.iter()
                    .filter(|v| id.is_none_or(|i| v.id == i))
                    .filter_map(|v| v.usage)
                    .filter(|x| x.is_finite())
                    .reduce(f32::max)
            };
            let detail = if let Some(v) = rows
                .iter()
                .find(|v| Some(v.id.as_str()) == id)
                .or_else(|| (rows.len() == 1).then(|| &rows[0]))
            {
                msg!(
                    "perf.vram",
                    device = clean(&v.name),
                    id = clean(&v.id),
                    usage = pct(v.usage),
                    used = v.memory_used.map(bytes).unwrap_or_else(|| "—".into()),
                    total = v.memory_total.map(bytes).unwrap_or_else(|| "—".into())
                )
            } else {
                msg!("perf.gpus", count = rows.len(), usage = pct(usage(rows)))
            };
            Metric {
                detail,
                status: health(d),
                series: vec![series(window, d, "GPU", palette().accent, |r| {
                    usage(r).map(f64::from)
                })],
                unit: Unit::Percent,
            }
        }
    }
}
fn empty<T>(name: &str, d: &DomainView<Vec<T>>) -> Metric {
    Metric {
        detail: if matches!(d.state, SampleState::Ready) {
            msg!("perf.missing", name = name)
        } else {
            msg!("perf.empty", name = name)
        },
        status: health(d),
        series: vec![],
        unit: Unit::Rate,
    }
}
fn draw_metric(frame: &mut Frame<'_>, area: Rect, metric: &Metric, window: Window) {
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
        Unit::Bytes => bytes(max as u64),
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
fn draw_bars(frame: &mut Frame<'_>, plot: Rect, series: &[Series], window: Window, max: f64) {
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

#[cfg(test)]
mod tests;

impl crate::ui::Page for PerformancePage {
    fn binding(&self, key: crossterm::event::KeyCode) -> Option<PageAction> {
        use crossterm::event::KeyCode;
        Some(PageAction::Performance(match key {
            KeyCode::Left => PerformanceAction::Left,
            KeyCode::Right => PerformanceAction::Right,
            KeyCode::Char(' ') | KeyCode::Enter => PerformanceAction::Toggle,
            _ => return None,
        }))
    }
    fn handle(&mut self, action: PageAction, _: &PageCtx<'_>) -> Option<crate::ui::PageIntent> {
        self.handle(action);
        None
    }
    fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        self.draw(frame, ctx)
    }
}

//! Read-only performance explorer. Selection and scrolling are local to this page.
use std::time::Instant;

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
    symbols::Marker,
    text::Line,
    widgets::{Axis, Block, Chart, Dataset, GraphType, List, ListItem, ListState, Paragraph},
};

const ACCENT: Color = Color::LightCyan;
const PANEL: Color = Color::Indexed(235);

#[derive(Default)]
pub struct PerformancePage {
    selected: usize,
    count: usize,
    groups: Vec<usize>,
}

struct Metric {
    label: String,
    detail: String,
    status: String,
    series: Vec<Series>,
    percent: bool,
}
struct Series {
    name: &'static str,
    start: Option<Instant>,
    values: Vec<(Instant, f64)>,
}

impl PerformancePage {
    pub fn handle(&mut self, action: PageAction) {
        let end = self.count.saturating_sub(1);
        self.selected = match action {
            PageAction::Up => self.selected.saturating_sub(1),
            PageAction::Down => self.selected.saturating_add(1).min(end),
            PageAction::PageUp => self
                .groups
                .iter()
                .rev()
                .copied()
                .find(|i| *i < self.selected)
                .unwrap_or(0),
            PageAction::PageDown => self
                .groups
                .iter()
                .copied()
                .find(|i| *i > self.selected)
                .unwrap_or(end),
            PageAction::Home => 0,
            PageAction::End => end,
        };
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        let area = frame.area();
        if area.width < 22 || area.height < 5 {
            frame.render_widget("请放大终端", area);
            return;
        }
        let snapshot = ctx.snapshot;
        let memory = 1 + snapshot.system.data.as_ref().map_or(0, |s| s.cores.len());
        let disk = memory + 1;
        let network = disk + snapshot.disks.data.as_ref().map_or(1, |v| v.len().max(1));
        let gpu = network
            + snapshot
                .networks
                .data
                .as_ref()
                .map_or(1, |v| v.len().max(1));
        self.groups = vec![0, memory, disk, network, gpu];
        self.count = gpu + snapshot.gpus.data.as_ref().map_or(1, |v| v.len().max(1));
        self.selected = self.selected.min(self.count.saturating_sub(1));
        let metrics = metrics(ctx, self.selected);
        let [title, body, status, keys] =
            Layout::vertical([Length(1), Fill(1), Length(1), Length(1)]).areas(area);
        let [heading, badge] = Layout::horizontal([Fill(1), Length(6)]).areas(title);
        frame.render_widget(
            Paragraph::new(" taskmgr-tui   性能   Tab 进程")
                .bg(PANEL)
                .fg(ACCENT)
                .bold(),
            heading,
        );
        frame.render_widget(
            Paragraph::new(if ctx.readonly { " 只读 " } else { " 监控 " })
                .bg(if ctx.readonly { Color::Yellow } else { ACCENT })
                .black()
                .bold(),
            badge,
        );
        let [list, detail] = if body.width >= 68 {
            Layout::horizontal([Length(24), Fill(1)]).areas(body)
        } else {
            Layout::vertical([Length((body.height / 3).clamp(1, 5)), Fill(1)]).areas(body)
        };
        let items: Vec<_> = metrics
            .iter()
            .map(|m| ListItem::new(m.label.clone()))
            .collect();
        frame.render_stateful_widget(
            List::new(items)
                .block(Block::bordered().title(" 性能类别 / 设备 "))
                .highlight_style(Style::new().bg(Color::Indexed(24)).fg(ACCENT).bold())
                .highlight_symbol("› "),
            list,
            &mut ListState::default().with_selected(Some(self.selected)),
        );
        if let Some(metric) = metrics.get(self.selected) {
            draw_metric(frame, detail, metric);
            let text = ctx.message.unwrap_or(&metric.status);
            frame.render_widget(
                Paragraph::new(text).bg(PANEL).fg(
                    if metric.status.contains("前") || metric.status.contains("失败") {
                        Color::Yellow
                    } else {
                        Color::Gray
                    },
                ),
                status,
            );
        }
        let hints = if keys.width >= 98 {
            " Tab 切换进程  ↑↓/jk 选择  PgUp/Dn 类别  Home/End 首尾  r/F5 刷新  q 退出"
        } else if keys.width >= 62 {
            " Tab 进程 ↑↓/jk PgUp/Dn Home/End r/F5 刷新 q 退出"
        } else {
            " Tab 进程 ↑↓/jk 选择 r/F5 刷新 q 退出"
        };
        frame.render_widget(Line::from(hints).fg(ACCENT), keys);
    }
}

fn health<T>(domain: &DomainView<T>) -> String {
    let age = domain.sampled_instant.map(|t| t.elapsed());
    let state = match domain.state {
        SampleState::Pending => "等待首次采样".to_owned(),
        SampleState::Ready => "采样正常".to_owned(),
        SampleState::Failed(error) => format!("采集失败：{error}"),
        SampleState::Stopped => "采样已停止".to_owned(),
    };
    if !matches!(domain.state, SampleState::Ready)
        || age.is_some_and(|a| a > domain.interval.saturating_mul(3))
    {
        format!(
            " {state}{}",
            age.map(|a| format!(" · 上次更新于 {} 秒前", a.as_secs()))
                .unwrap_or_default()
        )
    } else {
        format!(" {state} · 间隔 {:?}", domain.interval)
    }
}
fn series<T>(
    d: &DomainView<T>,
    enabled: bool,
    name: &'static str,
    value: impl Fn(&T) -> Option<f64>,
) -> Series {
    if !enabled {
        return Series {
            name,
            start: None,
            values: vec![],
        };
    }
    Series {
        name,
        start: d.history.front().map(|(t, _)| *t),
        values: d
            .history
            .iter()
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
fn metrics(ctx: &PageCtx<'_>, selected: usize) -> Vec<Metric> {
    let s = ctx.snapshot;
    let d = &s.system;
    let mut result = vec![Metric {
        label: "CPU · 整机".into(),
        detail: format!("CPU  {}", pct(d.data.as_ref().and_then(|v| v.cpu_percent))),
        status: health(d),
        series: vec![series(d, selected == 0, "CPU %", |v| {
            v.cpu_percent.map(f64::from)
        })],
        percent: true,
    }];
    if let Some(v) = &d.data {
        for (i, value) in v.cores.iter().enumerate() {
            result.push(Metric {
                label: format!("  核心 {i}"),
                detail: format!("逻辑核心 {i}  {}", pct(*value)),
                status: health(d),
                series: vec![series(d, result.len() == selected, "CPU %", |v| {
                    v.cores.get(i).copied().flatten().map(f64::from)
                })],
                percent: true,
            });
        }
    }
    result.push(Metric {
        label: "内存 / 交换区".into(),
        detail: d
            .data
            .as_ref()
            .map(|v| {
                format!(
                    "内存 {} / {}\n可用 {}\n交换区 {} / {}",
                    bytes(v.memory_used),
                    bytes(v.memory_total),
                    bytes(v.memory_available),
                    bytes(v.swap_used),
                    bytes(v.swap_total)
                )
            })
            .unwrap_or_else(|| "内存".into()),
        status: health(d),
        series: vec![
            series(d, result.len() == selected, "内存 B", |v| {
                Some(v.memory_used as f64)
            }),
            series(d, result.len() == selected, "交换 B", |v| {
                Some(v.swap_used as f64)
            }),
        ],
        percent: false,
    });
    let d = &s.disks;
    if let Some(values) = &d.data {
        for v in values.iter() {
            result.push(Metric {
                label: format!("磁盘 · {}", clean(&v.name)),
                detail: format!(
                    "{}\n容量 {} / {} · 可用 {}\n读取 {}  写入 {}",
                    clean(&v.name),
                    bytes(v.total.saturating_sub(v.available)),
                    bytes(v.total),
                    bytes(v.available),
                    rate(v.read_bps),
                    rate(v.write_bps)
                ),
                status: health(d),
                series: vec![
                    series(d, result.len() == selected, "读 B/s", |rows| {
                        rows.iter()
                            .find(|x| x.id == v.id)
                            .and_then(|x| x.read_bps)
                            .map(|v| v as f64)
                    }),
                    series(d, result.len() == selected, "写 B/s", |rows| {
                        rows.iter()
                            .find(|x| x.id == v.id)
                            .and_then(|x| x.write_bps)
                            .map(|v| v as f64)
                    }),
                ],
                percent: false,
            });
        }
    }
    if d.data.as_ref().is_none_or(|v| v.is_empty()) {
        result.push(empty("磁盘", d));
    }
    let d = &s.networks;
    if let Some(values) = &d.data {
        for v in values.iter() {
            result.push(Metric {
                label: format!("网络 · {}", clean(&v.name)),
                detail: format!(
                    "{}\n接收 {}  发送 {}",
                    clean(&v.name),
                    rate(v.rx_bps),
                    rate(v.tx_bps)
                ),
                status: health(d),
                series: vec![
                    series(d, result.len() == selected, "收 B/s", |rows| {
                        rows.iter()
                            .find(|x| x.id == v.id)
                            .and_then(|x| x.rx_bps)
                            .map(|v| v as f64)
                    }),
                    series(d, result.len() == selected, "发 B/s", |rows| {
                        rows.iter()
                            .find(|x| x.id == v.id)
                            .and_then(|x| x.tx_bps)
                            .map(|v| v as f64)
                    }),
                ],
                percent: false,
            });
        }
    }
    if d.data.as_ref().is_none_or(|v| v.is_empty()) {
        result.push(empty("网络", d));
    }
    let d = &s.gpus;
    if let Some(values) = &d.data {
        for v in values.iter() {
            result.push(Metric {
                label: format!("GPU · {}", clean(&v.name)),
                detail: format!(
                    "{}  {}  {}\n显存 {} / {}",
                    clean(&v.name),
                    clean(&v.id),
                    pct(v.usage),
                    v.memory_used.map(bytes).unwrap_or_else(|| "—".into()),
                    v.memory_total.map(bytes).unwrap_or_else(|| "—".into())
                ),
                status: health(d),
                series: vec![series(d, result.len() == selected, "GPU %", |rows| {
                    rows.iter()
                        .find(|x| x.id == v.id)
                        .and_then(|x| x.usage)
                        .map(f64::from)
                })],
                percent: true,
            });
        }
    }
    if d.data.as_ref().is_none_or(|v| v.is_empty()) {
        result.push(empty("GPU", d));
    }
    result
}
fn empty<T>(name: &str, d: &DomainView<Vec<T>>) -> Metric {
    Metric {
        label: name.into(),
        detail: if matches!(d.state, SampleState::Ready) {
            format!("{name} · 未发现设备")
        } else {
            format!("{name} · 暂无数据")
        },
        status: health(d),
        series: vec![],
        percent: false,
    }
}
fn draw_metric(frame: &mut Frame<'_>, area: Rect, metric: &Metric) {
    let [summary, chart] = Layout::vertical([
        Length(((metric.detail.lines().count() + 2) as u16).min(area.height)),
        Fill(1),
    ])
    .areas(area);
    frame.render_widget(
        Paragraph::new(metric.detail.clone())
            .block(Block::bordered().title(" 当前指标 "))
            .fg(ACCENT),
        summary,
    );
    if metric.series.is_empty() || chart.height < 4 || chart.width < 18 {
        return;
    }
    let now = Instant::now();
    let start = metric
        .series
        .iter()
        .filter_map(|s| s.start)
        .min()
        .unwrap_or(now);
    let span = now.saturating_duration_since(start).as_secs_f64().max(1.);
    let points: Vec<Vec<_>> = metric
        .series
        .iter()
        .map(|s| {
            s.values
                .iter()
                .map(|(t, v)| (t.saturating_duration_since(start).as_secs_f64(), *v))
                .collect()
        })
        .collect();
    let max = if metric.percent {
        100.
    } else {
        points.iter().flatten().map(|(_, v)| *v).fold(1., f64::max) * 1.1
    };
    let colors = [ACCENT, Color::LightMagenta];
    let datasets = metric
        .series
        .iter()
        .zip(&points)
        .enumerate()
        .map(|(i, (s, p))| {
            Dataset::default()
                .name(s.name)
                .marker(Marker::Braille)
                .graph_type(GraphType::Scatter)
                .style(Style::new().fg(colors[i % 2]))
                .data(p)
        })
        .collect();
    let top = if metric.percent {
        "100%".into()
    } else {
        let unit = if metric
            .series
            .iter()
            .any(|series| series.name.ends_with("/s"))
        {
            "/s"
        } else {
            ""
        };
        format!("{}{unit}", bytes(max as u64))
    };
    frame.render_widget(
        Chart::new(datasets)
            .block(Block::bordered().title(" 历史 · 实际采样时间 "))
            .x_axis(
                Axis::default()
                    .bounds([0., span])
                    .labels([format!("-{span:.0}s"), "现在".into()])
                    .style(Color::DarkGray),
            )
            .y_axis(
                Axis::default()
                    .bounds([0., max])
                    .labels(["0".to_owned(), top])
                    .style(Color::DarkGray),
            ),
        chart,
    );
}

#[cfg(test)]
mod tests;

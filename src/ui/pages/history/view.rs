use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Flex, Layout, Rect,
    },
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, HighlightSpacing, Paragraph, Row, Table},
};

use crate::{
    common::{bytes, clean_name, local_time},
    config::keys::Binding as B,
    history::{
        DetailScope, GapReason, Granularity, InstantSnapshot, IntervalStats, MetricKind, WriterMode,
    },
    i18n::tr,
    ui::{
        PageCtx, Tab, layout,
        text::{pct, rate},
        theme::{self, palette},
        widgets::{footer::Footer, scroll::ScrollArea, status_bar, tabs},
    },
};

use super::state::{DisplayProcessRow, HistoryPage};

fn fmt_time(ms: i64) -> String {
    if ms < 0 {
        return "—".into();
    }
    local_time((ms / 1000) as u64).unwrap_or_else(|| "—".into())
}

fn needs_date(start_ms: i64, end_ms: i64) -> bool {
    if end_ms.saturating_sub(start_ms) >= 86_400_000 {
        return true;
    }
    let a = fmt_time(start_ms);
    let b = fmt_time(end_ms);
    a.split_once(' ').map(|(d, _)| d) != b.split_once(' ').map(|(d, _)| d)
}

fn fmt_bound_time(ms: i64, include_date: bool) -> String {
    let full = fmt_time(ms);
    if include_date {
        // "YYYY-MM-DD HH:MM:SS" -> "MM-DD HH:MM"
        if full.len() >= 16 && full.is_ascii() {
            return full[5..16].to_owned();
        }
        full
    } else {
        full.rsplit_once(' ')
            .map_or(full.clone(), |(_, t)| t.to_owned())
    }
}

fn fmt_zoom(ms: i64) -> String {
    match ms {
        300_000 => "5m".into(),
        900_000 => "15m".into(),
        3_600_000 => "1h".into(),
        21_600_000 => "6h".into(),
        86_400_000 => "1d".into(),
        259_200_000 => "3d".into(),
        604_800_000 => "7d".into(),
        2_592_000_000 => "30d".into(),
        other => fmt_duration_ms(other.max(0) as u64),
    }
}

pub(super) fn fmt_duration_ms(ms: u64) -> String {
    if ms == 0 {
        return "0s".into();
    }
    if ms < 1_000 {
        return format!("{ms}ms");
    }
    let secs = (ms + 500) / 1_000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3_600 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else if secs < 86_400 {
        format!("{}h{:02}m", secs / 3_600, (secs % 3_600) / 60)
    } else {
        format!("{}d{:02}h", secs / 86_400, (secs % 86_400) / 3_600)
    }
}

fn metric_label(metric: MetricKind) -> &'static str {
    match metric {
        MetricKind::Cpu => "CPU",
        MetricKind::Memory => tr("history.metrics.memory"),
        MetricKind::Disk => tr("history.metrics.disk"),
        MetricKind::Network => tr("history.metrics.network"),
        MetricKind::Gpu => "GPU",
    }
}

fn gap_reason_label(reason: Option<GapReason>) -> Option<&'static str> {
    match reason {
        Some(GapReason::Sleep) => Some(tr("history.gap_reason.sleep")),
        Some(GapReason::NotRunning) => Some(tr("history.gap_reason.not_running")),
        Some(GapReason::Disabled) => Some(tr("history.gap_reason.disabled")),
        Some(GapReason::ClockJump) => Some(tr("history.gap_reason.clock_jump")),
        Some(GapReason::Unknown) | None => None,
    }
}

fn granularity_label(g: Option<Granularity>) -> &'static str {
    match g {
        Some(Granularity::Raw) => tr("history.tier.raw"),
        Some(Granularity::Short) => tr("history.tier.short"),
        Some(Granularity::Long) => tr("history.tier.long"),
        None => tr("history.gap"),
    }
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

/// Braille extrema bar matching `metric_card.rs`: left dots show average,
/// right dots show peak (equal heights form a solid Braille bar).
fn bar_cell(left: u32, right: u32) -> char {
    const LEFT: [u32; 5] = [0, 0x40, 0x44, 0x46, 0x47];
    const RIGHT: [u32; 5] = [0, 0x80, 0xa0, 0xb0, 0xb8];
    char::from_u32(0x2800 | LEFT[left.min(4) as usize] | RIGHT[right.min(4) as usize]).unwrap()
}

fn time_to_col(ms: i64, start_ms: i64, end_ms: i64, width: u16) -> Option<u16> {
    if width == 0 || ms < start_ms || ms > end_ms || end_ms <= start_ms {
        return None;
    }
    let ratio = (ms - start_ms) as f64 / (end_ms - start_ms) as f64;
    Some(((ratio * f64::from(width)).floor() as u16).min(width - 1))
}

fn sum_opt(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x + y),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

impl HistoryPage {
    pub(super) fn render(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        let [title, body, status, keys] =
            self.filter
                .regions(frame.area(), true, ctx.sidebar_collapsed);
        let zoom = fmt_zoom(self.zoom_ms());
        let follow = if self.follow {
            tr("history.follow")
        } else {
            tr("history.paused")
        };
        tabs::draw_underlined_title(
            frame,
            title,
            Tab::History,
            ctx,
            format!("  {zoom} · {follow}"),
        );

        let show_summary = body.height >= 12;
        let chart_height = (body.height / 3).clamp(5, 11);
        let [metrics_row, summary_row, chart_area, table_area] = Layout::vertical([
            Length(1),
            Length(u16::from(show_summary)),
            Length(chart_height),
            Fill(1),
        ])
        .areas(body);

        self.draw_metrics_bar(frame, metrics_row);
        if show_summary {
            self.draw_summary_strip(frame, summary_row);
        }
        self.draw_chart(frame, chart_area, show_summary);
        self.draw_processes(frame, table_area);
        self.draw_footer(frame, ctx, title, status, keys);
    }

    fn active_bucket_granularity(&self) -> Option<Granularity> {
        let resp = self.response.as_ref()?;
        if let DetailScope::Bucket { start_ms, end_ms } = resp.detail_scope {
            let mid = start_ms + (end_ms - start_ms) / 2;
            if let Some(b) = resp
                .chart
                .iter()
                .find(|b| mid >= b.start_ms && mid <= b.end_ms)
            {
                return b.granularity;
            }
        }
        resp.tier_label
    }

    fn draw_metrics_bar(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let p = palette();
        let mut x = area.x;
        let mut left_spans = Vec::new();
        for (i, metric) in MetricKind::ALL.into_iter().enumerate() {
            let label = format!(" {} ", metric_label(metric));
            let w = Span::raw(label.as_str()).width() as u16;
            let rect = Rect::new(x, area.y, w.min(area.right().saturating_sub(x)), 1);
            self.metric_areas[i] = (metric, rect);
            x = x.saturating_add(w + 1);
            let style = if metric == self.metric {
                p.focused().add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(theme::MUTED)
            };
            left_spans.push(Span::styled(label, style));
            left_spans.push(Span::raw(" "));
        }
        let left_line = Line::from(left_spans);
        let right_line = self.right_time_badge(p.accent);

        let right_w = right_line.width() as u16;
        let left_w = left_line.width() as u16;
        if right_w > 0 && area.width > left_w + right_w {
            let [l, r] = Layout::horizontal([Fill(1), Length(right_w)]).areas(area);
            frame.render_widget(Paragraph::new(left_line), l);
            frame.render_widget(right_line.right_aligned(), r);
        } else {
            frame.render_widget(Paragraph::new(left_line), area);
        }
    }

    fn active_is_partial(&self) -> bool {
        let Some(resp) = self.response.as_ref() else {
            return false;
        };
        if let Some(iv) = &resp.interval {
            iv.partial
        } else if let Some(snap) = &resp.snapshot {
            snap.partial
        } else {
            false
        }
    }

    fn right_time_badge(&self, accent: Color) -> Line<'static> {
        let (win_s, win_e) = self.window_bounds();
        let win_dated = needs_date(win_s, win_e);
        if let Some((rs, re)) = self.active_range() {
            let dated = needs_date(rs, re);
            let mut spans = vec![
                Span::raw(format!(
                    "[{}–{}]",
                    fmt_bound_time(rs, dated),
                    fmt_bound_time(re, dated)
                ))
                .fg(accent),
            ];
            if self.active_is_partial() {
                spans.push(Span::raw(format!(" · {}", tr("history.partial"))).yellow());
            }
            return Line::from(spans);
        }
        if let Some(rs) = self.range_start_ms {
            return Line::from(msg!(
                "history.range_start_pending",
                time = fmt_bound_time(rs, win_dated)
            ))
            .yellow();
        }
        if let Some(re) = self.range_end_ms {
            return Line::from(msg!(
                "history.range_end_pending",
                time = fmt_bound_time(re, win_dated)
            ))
            .yellow();
        }
        let Some(resp) = self.response.as_ref() else {
            return if let Some(cursor) = self.cursor_ms {
                Line::from(format!("{} · {}", fmt_time(cursor), tr("history.gap"))).fg(theme::MUTED)
            } else {
                Line::default()
            };
        };

        let mut spans: Vec<Span<'static>> = match resp.detail_scope {
            DetailScope::Bucket { start_ms, end_ms } => {
                let dated = needs_date(start_ms, end_ms);
                if let Some(iv) = &resp.interval {
                    let a = iv.actual_start_ms.unwrap_or(start_ms);
                    let b = iv.actual_end_ms.unwrap_or(end_ms);
                    let d = needs_date(a, b);
                    vec![
                        Span::raw(format!("{}–{}", fmt_bound_time(a, d), fmt_bound_time(b, d)))
                            .fg(theme::TEXT),
                    ]
                } else if let Some(snap) = &resp.snapshot {
                    let d = needs_date(snap.time_ms, snap.end_ms);
                    vec![
                        Span::raw(format!(
                            "{}–{}",
                            fmt_bound_time(snap.time_ms, d),
                            fmt_bound_time(snap.end_ms, d)
                        ))
                        .fg(theme::TEXT),
                    ]
                } else {
                    let gap_text = match gap_reason_label(resp.gap_reason) {
                        Some(reason) => format!("{} ({reason})", tr("history.gap")),
                        None => tr("history.gap").to_owned(),
                    };
                    vec![
                        Span::raw(format!(
                            "{}–{} · {gap_text}",
                            fmt_bound_time(start_ms, dated),
                            fmt_bound_time(end_ms, dated),
                        ))
                        .fg(theme::MUTED),
                    ]
                }
            }
            DetailScope::Window | DetailScope::Range => {
                if let Some(iv) = &resp.interval {
                    let a = iv.actual_start_ms.unwrap_or(resp.start_ms);
                    let b = iv.actual_end_ms.unwrap_or(resp.end_ms);
                    let d = needs_date(a, b);
                    vec![
                        Span::raw(format!("{}–{}", fmt_bound_time(a, d), fmt_bound_time(b, d)))
                            .fg(theme::TEXT),
                    ]
                } else if let Some(snap) = &resp.snapshot {
                    let d = needs_date(snap.time_ms, snap.end_ms);
                    vec![
                        Span::raw(format!(
                            "{}–{}",
                            fmt_bound_time(snap.time_ms, d),
                            fmt_bound_time(snap.end_ms, d)
                        ))
                        .fg(theme::TEXT),
                    ]
                } else {
                    Vec::new()
                }
            }
        };

        if self.active_is_partial() {
            if !spans.is_empty() {
                spans.push(Span::raw(" · ").fg(theme::MUTED));
            }
            spans.push(Span::raw(tr("history.partial")).yellow());
        }
        Line::from(spans)
    }

    fn draw_summary_strip(&self, frame: &mut Frame<'_>, area: Rect) {
        let p = palette();
        let Some(resp) = self.response.as_ref() else {
            return;
        };
        let line = if let Some(iv) = &resp.interval {
            summary_for_interval(iv, p.accent)
        } else if let Some(snap) = &resp.snapshot {
            summary_for_snapshot(snap, p.accent)
        } else if self.cursor_ms.is_some() {
            let text = match gap_reason_label(resp.gap_reason) {
                Some(reason) => format!(" {} · {reason}", tr("history.no_data_at_cursor")),
                None => format!(" {}", tr("history.no_data_at_cursor")),
            };
            Line::from(Span::raw(text).fg(theme::MUTED))
        } else {
            Line::default()
        };
        frame.render_widget(Paragraph::new(line), area);
    }

    fn draw_chart(&mut self, frame: &mut Frame<'_>, area: Rect, show_summary: bool) {
        let p = palette();
        let (start_ms, end_ms) = self.window_bounds();
        let resp = self.response.as_ref();
        let max_val = resp
            .and_then(|r| {
                r.max_scale.or_else(|| {
                    r.chart
                        .iter()
                        .filter_map(|b| b.max)
                        .reduce(f64::max)
                        .map(|m| (m * 1.1).max(1.0))
                })
            })
            .unwrap_or(100.0);

        let top_label = match self.metric {
            MetricKind::Cpu | MetricKind::Gpu => format!("{max_val:.0}%"),
            MetricKind::Memory => bytes(max_val as u64),
            MetricKind::Disk | MetricKind::Network => rate(Some(max_val as u64)),
        };
        let overlay_color = if p.accent == Color::LightMagenta {
            Color::LightCyan
        } else {
            Color::LightMagenta
        };
        let tier = self.active_bucket_granularity();
        let mut head_spans = vec![
            Span::styled(
                format!(" {} ", metric_label(self.metric)),
                Style::new().fg(p.accent).bold(),
            ),
            Span::raw(format!("· {} ", granularity_label(tier))).fg(theme::MUTED),
        ];
        if let Some(ov_label) = resp
            .and_then(|r| r.overlay_label.as_deref())
            .or_else(|| self.overlay.as_ref().map(|o| o.label()))
        {
            head_spans.push(
                Span::raw(format!("· {} {ov_label} ", tr("history.overlay_tag")))
                    .fg(overlay_color)
                    .bold(),
            );
        }
        if !show_summary {
            let compact_val = if let Some(iv) = resp.and_then(|r| r.interval.as_ref()) {
                match self.metric {
                    MetricKind::Cpu => match (iv.cpu_avg, iv.cpu_peak) {
                        (Some(a), Some(pk)) => Some(format!("{a:.1}/{pk:.1}%")),
                        _ => None,
                    },
                    MetricKind::Memory => iv.memory_peak.map(|v| bytes(v as u64)),
                    MetricKind::Disk => iv.disk_peak.map(|v| rate(Some(v as u64))),
                    MetricKind::Network => iv.network_peak.map(|v| rate(Some(v as u64))),
                    MetricKind::Gpu => iv.gpu_peak.map(|v| format!("{v:.1}%")),
                }
            } else if let Some(snap) = resp.and_then(|r| r.snapshot.as_ref()) {
                match self.metric {
                    MetricKind::Cpu => snap.cpu_avg.map(|v| pct(Some(v as f32))),
                    MetricKind::Memory => snap.memory_used.map(|v| bytes(v as u64)),
                    MetricKind::Disk => sum_opt(snap.disk_read_bps, snap.disk_write_bps)
                        .map(|v| rate(Some(v as u64))),
                    MetricKind::Network => sum_opt(snap.network_rx_bps, snap.network_tx_bps)
                        .map(|v| rate(Some(v as u64))),
                    MetricKind::Gpu => snap.gpu_avg.map(|v| pct(Some(v as f32))),
                }
            } else {
                None
            };
            if let Some(v) = compact_val {
                head_spans.push(Span::raw(format!("{v} ")).fg(theme::TEXT).bold());
            }
        }

        let chart_block = Block::new()
            .borders(Borders::TOP)
            .border_style(Style::new().fg(theme::RULE))
            .title_top(Line::from(head_spans).left_aligned())
            .title_top(
                Line::from(format!(" {top_label} "))
                    .fg(theme::MUTED)
                    .right_aligned(),
            );
        let inner = chart_block.inner(area);
        frame.render_widget(chart_block, area);

        let [plot, axis] = Layout::vertical([Fill(1), Length(1)]).areas(inner);
        self.chart_area = plot;
        let new_buckets = usize::from(plot.width.max(10));
        if new_buckets != self.plot_buckets {
            self.plot_buckets = new_buckets;
            self.dirty = true;
        }

        // Background grid matching `metric_card.rs`.
        if !crossterm::style::Colored::ansi_color_disabled_memoized() {
            draw_grid(frame, plot);
        }

        let buf = frame.buffer_mut();
        let range = self.active_range();
        let cursor_bucket = if !self.follow {
            self.cursor_ms
                .filter(|c| (start_ms..=end_ms).contains(c))
                .and_then(|c| self.bucket_bounds_for(c))
        } else {
            None
        };
        let anchor_col = if range.is_none() {
            self.range_start_ms
                .or_else(|| self.range_end_ms.map(|end| end.saturating_sub(1)))
                .and_then(|a| time_to_col(a, start_ms, end_ms, plot.width))
        } else {
            None
        };

        for x in 0..plot.width {
            let col_ms = self.chart_time_at(plot.x + x);
            let in_range = range.is_some_and(|(rs, re)| (rs..re).contains(&col_ms));
            let is_cursor = cursor_bucket.is_some_and(|(s, e)| (s..e).contains(&col_ms));
            let is_anchor = anchor_col == Some(x);
            let bg = if is_cursor {
                p.selection
            } else if is_anchor || in_range {
                theme::ROW_HIGHLIGHT
            } else {
                Color::Reset
            };
            if bg != Color::Reset {
                for y in 0..plot.height {
                    buf[(plot.x + x, plot.y + y)].set_bg(bg);
                }
            }
            if is_anchor && plot.height > 0 {
                let mark = if self.range_start_ms.is_some() {
                    '['
                } else {
                    ']'
                };
                buf[(plot.x + x, plot.y)]
                    .set_char(mark)
                    .set_fg(Color::Yellow);
            }
        }

        if let Some(resp) = resp
            && plot.height > 0
            && plot.width > 0
        {
            let buckets = &resp.chart;
            let dots = f64::from(plot.height) * 4.0;
            let dots_for = |val: f64| -> u32 {
                if val <= 0.0 {
                    0
                } else {
                    (val / max_val * dots).round().clamp(1.0, dots) as u32
                }
            };
            for x in 0..plot.width {
                let col_ms = self.chart_time_at(plot.x + x);
                let bi = buckets.partition_point(|b| b.end_ms <= col_ms);
                let Some(bucket) = buckets.get(bi) else {
                    continue;
                };
                if col_ms < bucket.start_ms || bucket.count == 0 {
                    continue; // Leave gap empty.
                }
                let max_v = bucket.max.or(bucket.avg).unwrap_or(0.0);
                let avg_v = bucket.avg.unwrap_or(max_v).min(max_v);
                let fg = if bucket.partial {
                    Color::Yellow
                } else {
                    p.accent
                };
                if max_v <= 0.0 {
                    // Valid measured zero is visually distinct from a gap.
                    buf[(plot.x + x, plot.bottom() - 1)]
                        .set_char('·')
                        .set_fg(fg);
                    continue;
                }
                let peak_dots = dots_for(max_v).max(1);
                let avg_dots = dots_for(avg_v).max(1).min(peak_dots);
                let rows = peak_dots.div_ceil(4).min(u32::from(plot.height));
                for y in 0..rows {
                    let left = avg_dots.saturating_sub(y * 4);
                    let right = peak_dots.saturating_sub(y * 4);
                    let ch = bar_cell(left, right);
                    buf[(plot.x + x, plot.bottom() - 1 - y as u16)]
                        .set_char(ch)
                        .set_fg(fg);
                }

                // Overlay selected process/program contribution in contrast color.
                if let Some(ov_val) = resp
                    .overlay_chart
                    .as_ref()
                    .and_then(|ov| ov.get(bi).copied().flatten())
                    && ov_val > 0.0
                {
                    let ov_dots = dots_for(ov_val).max(1);
                    let ov_rows = ov_dots.div_ceil(4).min(u32::from(plot.height));
                    for y in 0..ov_rows {
                        let cell = &mut buf[(plot.x + x, plot.bottom() - 1 - y as u16)];
                        if cell.symbol() == " "
                            || cell.symbol() == "│"
                            || cell.symbol() == "─"
                            || cell.symbol() == "┼"
                        {
                            let d = ov_dots.saturating_sub(y * 4);
                            cell.set_char(bar_cell(d, d));
                        }
                        cell.set_fg(overlay_color);
                    }
                }
            }
        }

        // Date-aware X-axis with left, optional middle, and right time ticks.
        let dated = needs_date(start_ms, end_ms);
        let left_t = fmt_bound_time(start_ms, dated);
        let right_t = fmt_bound_time(end_ms, dated);
        let mid_t = fmt_bound_time(start_ms + (end_ms - start_ms) / 2, dated);
        let right_w = Span::raw(right_t.as_str()).width() as u16 + 1;
        let left_w = Span::raw(left_t.as_str()).width() as u16 + 1;
        if axis.width >= left_w + right_w + Span::raw(mid_t.as_str()).width() as u16 + 4 {
            let [ax_l, ax_m, ax_r] =
                Layout::horizontal([Length(left_w), Fill(1), Length(right_w)]).areas(axis);
            frame.render_widget(Line::from(format!(" {left_t}")).fg(theme::MUTED), ax_l);
            frame.render_widget(Line::from(mid_t).fg(theme::MUTED).centered(), ax_m);
            frame.render_widget(Line::from(right_t).fg(theme::MUTED).right_aligned(), ax_r);
        } else {
            let [ax_l, ax_r] =
                Layout::horizontal([Fill(1), Length(right_w.min(axis.width))]).areas(axis);
            frame.render_widget(Line::from(format!(" {left_t}")).fg(theme::MUTED), ax_l);
            frame.render_widget(Line::from(right_t).fg(theme::MUTED).right_aligned(), ax_r);
        }
    }

    fn draw_processes(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let p = palette();
        let total_count = self.total_process_count();
        let (display_total, display_matched) = if self.group_by_name {
            (self.total_group_count(), self.matched_group_count())
        } else {
            (total_count, self.sorted_processes().len())
        };
        let filtered = !self.filter.is_empty();
        let group_tag = if self.group_by_name {
            format!(" · {}", tr("history.grouped"))
        } else {
            String::new()
        };

        let title = if display_total == 0 {
            format!(" {}{group_tag} ", tr("tabs.processes"))
        } else if filtered {
            format!(
                " {}{group_tag} ({display_matched}/{display_total}) ",
                tr("tabs.processes")
            )
        } else {
            format!(" {}{group_tag} ({display_total}) ", tr("tabs.processes"))
        };
        let block = Block::new()
            .borders(Borders::TOP)
            .border_style(Style::new().fg(theme::RULE))
            .title_top(Line::from(title).fg(theme::MUTED).bold().left_aligned());
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.table_area = inner;
        self.header_metric_areas.clear();
        self.name_col_x = None;
        let narrow = inner.width < 72;

        let interval = self.response.as_ref().and_then(|r| r.interval.as_ref());
        let rows_data = self.display_rows();

        if rows_data.is_empty() {
            self.scroll.draw_table(frame, Rect::default(), 0, 0);
            let msg = if !self.status.enabled {
                tr("history.disabled")
            } else if self.response.is_none() {
                tr("history.loading")
            } else if filtered && total_count > 0 {
                tr("processes.no_match")
            } else if self.response.as_ref().is_some_and(|r| {
                r.snapshot.is_some() || r.interval.as_ref().is_some_and(|i| i.covered_ms > 0)
            }) {
                tr("history.no_processes")
            } else {
                tr("history.no_data_at_cursor")
            };
            frame.render_widget(Paragraph::new(format!(" {msg}")).fg(theme::MUTED), inner);
            return;
        }

        let is_interval = interval.is_some();
        let header_style = Style::new().fg(p.accent).bold();
        let sort_col = |title: &str, active: bool| -> Cell<'static> {
            let text = if active {
                format!("{title}▼")
            } else {
                title.to_owned()
            };
            Cell::from(Line::from(text).right_aligned())
        };

        let show_gpu = !narrow && self.metric == MetricKind::Gpu;
        let header = if narrow {
            Row::new(vec![
                Cell::from(Line::from("PID").right_aligned()),
                Cell::from(tr("history.columns.name")),
                sort_col(metric_label(self.metric), true),
                Cell::from(Line::from(tr("history.columns.duration")).right_aligned()),
            ])
        } else {
            let mut cells = vec![
                Cell::from(Line::from("PID").right_aligned()),
                Cell::from(tr("history.columns.name")),
                sort_col(
                    if is_interval {
                        tr("history.columns.cpu_interval")
                    } else {
                        tr("history.columns.cpu")
                    },
                    self.metric == MetricKind::Cpu,
                ),
                sort_col(
                    tr("history.columns.memory"),
                    self.metric == MetricKind::Memory,
                ),
                sort_col(
                    if is_interval {
                        tr("history.columns.disk_total")
                    } else {
                        tr("history.columns.disk")
                    },
                    self.metric == MetricKind::Disk,
                ),
                sort_col(
                    if is_interval {
                        tr("history.columns.net_total")
                    } else {
                        tr("history.columns.net")
                    },
                    self.metric == MetricKind::Network,
                ),
            ];
            if show_gpu {
                cells.push(sort_col("GPU", true));
            }
            cells.push(Cell::from(
                Line::from(tr("history.columns.duration")).right_aligned(),
            ));
            Row::new(cells)
        }
        .style(header_style);

        let table_rows: Vec<Row<'_>> = rows_data
            .iter()
            .map(|entry| {
                let est = |v: String, partial: bool| {
                    if partial { format!("~{v}") } else { v }
                };
                let (
                    pid_str,
                    name,
                    cpu_avg,
                    cpu_peak,
                    memory_peak,
                    disk_bps,
                    disk_bytes_est,
                    network_bps,
                    network_bytes_est,
                    network_partial,
                    gpu_avg,
                    recorded_ms,
                    partial,
                    is_group,
                ) = match entry {
                    DisplayProcessRow::Instance { row: r, indented } => {
                        let pid = if r.exited {
                            format!("{}*", r.pid)
                        } else {
                            r.pid.to_string()
                        };
                        let label = clean_name(&r.name);
                        let name = if *indented {
                            format!("  {label}")
                        } else {
                            label.into_owned()
                        };
                        (
                            pid,
                            name,
                            r.cpu_avg,
                            r.cpu_peak,
                            r.memory_peak,
                            r.disk_bps,
                            r.disk_bytes_est,
                            r.network_bps,
                            r.network_bytes_est,
                            r.network_partial,
                            r.gpu_avg,
                            r.recorded_ms,
                            r.partial,
                            false,
                        )
                    }
                    DisplayProcessRow::Group {
                        name,
                        count,
                        expanded,
                        cpu_avg,
                        cpu_peak,
                        memory_peak,
                        disk_bps,
                        disk_bytes_est,
                        network_bps,
                        network_bytes_est,
                        network_partial,
                        gpu_avg,
                        recorded_ms,
                        partial,
                        all_exited,
                    } => {
                        let pid = if *all_exited {
                            format!("({count})*")
                        } else {
                            format!("({count})")
                        };
                        let marker = if *expanded { "▾ " } else { "▸ " };
                        (
                            pid,
                            format!("{marker}{name}"),
                            *cpu_avg,
                            *cpu_peak,
                            *memory_peak,
                            *disk_bps,
                            *disk_bytes_est,
                            *network_bps,
                            *network_bytes_est,
                            *network_partial,
                            *gpu_avg,
                            *recorded_ms,
                            *partial,
                            true,
                        )
                    }
                };

                let cpu_str = match (cpu_avg, cpu_peak) {
                    (Some(a), Some(pk)) if is_interval => format!("{a:.1}/{pk:.1}%"),
                    (Some(a), _) => pct(Some(a as f32)),
                    _ => "—".into(),
                };
                let mem_str = memory_peak.map_or_else(|| "—".into(), |m| bytes(m as u64));
                let disk_str = if is_interval {
                    est(bytes(disk_bytes_est), partial)
                } else {
                    disk_bps.map_or_else(|| "—".into(), |d| rate(Some(d as u64)))
                };
                let net_str = if is_interval {
                    est(bytes(network_bytes_est), partial || network_partial)
                } else {
                    network_bps.map_or_else(
                        || "—".into(),
                        |n| est(rate(Some(n as u64)), network_partial),
                    )
                };
                let gpu_str = gpu_avg.map_or_else(|| "—".into(), |g| pct(Some(g as f32)));
                let dur_str = fmt_duration_ms(recorded_ms);

                let row = if narrow {
                    let metric_val = match self.metric {
                        MetricKind::Cpu => cpu_str,
                        MetricKind::Memory => mem_str,
                        MetricKind::Disk => disk_str,
                        MetricKind::Network => net_str,
                        MetricKind::Gpu => gpu_str,
                    };
                    Row::new(vec![
                        Cell::from(Line::from(pid_str).right_aligned()),
                        Cell::from(name),
                        Cell::from(Line::from(metric_val).right_aligned()),
                        Cell::from(Line::from(dur_str).right_aligned()),
                    ])
                } else {
                    let mut cells = vec![
                        Cell::from(Line::from(pid_str).right_aligned()),
                        Cell::from(name),
                        Cell::from(Line::from(cpu_str).right_aligned()),
                        Cell::from(Line::from(mem_str).right_aligned()),
                        Cell::from(Line::from(disk_str).right_aligned()),
                        Cell::from(Line::from(net_str).right_aligned()),
                    ];
                    if show_gpu {
                        cells.push(Cell::from(Line::from(gpu_str).right_aligned()));
                    }
                    cells.push(Cell::from(Line::from(dur_str).right_aligned()));
                    Row::new(cells)
                };
                if is_group { row.bold() } else { row }
            })
            .collect();

        let widths = if narrow {
            vec![Length(8), Fill(1), Length(13), Length(8)]
        } else if show_gpu {
            vec![
                Length(8),
                Fill(1),
                Length(12),
                Length(10),
                Length(11),
                Length(11),
                Length(8),
                Length(8),
            ]
        } else {
            vec![
                Length(8),
                Fill(1),
                Length(12),
                Length(10),
                Length(11),
                Length(11),
                Length(8),
            ]
        };

        let table_rect = ScrollArea::table(inner, rows_data.len());
        let [_, cols_area] = Layout::horizontal([Length(2), Fill(1)]).areas(table_rect);
        let col_rects = Layout::horizontal(widths.clone())
            .flex(Flex::Start)
            .spacing(1)
            .split(cols_area);
        if let Some(name_rect) = col_rects.get(1) {
            self.name_col_x = Some(name_rect.x);
        }
        if !narrow {
            for (idx, metric) in [
                (2, MetricKind::Cpu),
                (3, MetricKind::Memory),
                (4, MetricKind::Disk),
                (5, MetricKind::Network),
            ] {
                if let Some(r) = col_rects.get(idx)
                    && !r.is_empty()
                {
                    self.header_metric_areas
                        .push((Rect::new(r.x, table_rect.y, r.width, 1), metric));
                }
            }
            if show_gpu
                && let Some(r) = col_rects.get(6)
                && !r.is_empty()
            {
                self.header_metric_areas
                    .push((Rect::new(r.x, table_rect.y, r.width, 1), MetricKind::Gpu));
            }
        }

        let table = Table::new(table_rows, widths)
            .header(header)
            .highlight_spacing(HighlightSpacing::Always)
            .highlight_symbol("▎ ".fg(p.accent))
            .row_highlight_style(Style::new().bg(theme::ROW_HIGHLIGHT));
        frame.render_stateful_widget(table, table_rect, &mut self.table_state);
        self.scroll
            .draw_table(frame, inner, rows_data.len(), self.table_state.offset());
        if let Some(header_row) = table_rect.rows().next() {
            frame
                .buffer_mut()
                .set_style(header_row, theme::RULE_UNDERLINE);
        }
    }

    fn draw_footer(
        &mut self,
        frame: &mut Frame<'_>,
        ctx: &PageCtx<'_>,
        title: Rect,
        status: Rect,
        keys: Rect,
    ) {
        let search = self.filter.draw_search(frame, ctx);
        if let Some(input) = &self.filter.draft {
            self.shortcuts
                .editor(frame, status, keys, &self.filter, input);
            self.shortcuts.editor_area = search.unwrap_or(status);
            self.filter.draw_suggestions(frame, &mut self.shortcuts);
            return;
        }
        let warning = match self.status.mode {
            WriterMode::ReadOnlyError => Some(status_bar::Status::Error(
                self.status
                    .last_error
                    .clone()
                    .unwrap_or_else(|| tr("history.status.write_error").to_owned()),
            )),
            WriterMode::QuotaPaused => Some(status_bar::Status::Warning(
                tr("history.status.quota_paused").to_owned(),
            )),
            _ if self.status.dropped_samples > 0 => Some(status_bar::Status::Warning(msg!(
                "history.status.dropped",
                count = self.status.dropped_samples
            ))),
            _ => None,
        };
        let filtered = !self.filter.is_empty();
        let matched = self.sorted_processes().len();
        let has_selected = matched > 0;
        let selected_group = self.selected_is_group();
        let filter_summary = filtered.then(|| status_bar::filter(self.filter.text(), matched));
        let actions = [
            (B::Filter, tr("actions.filter")),
            (
                B::HistoryInspect,
                if selected_group {
                    tr("actions.toggle")
                } else if has_selected {
                    tr("history.actions.inspect")
                } else {
                    ""
                },
            ),
            (
                B::HistoryGroup,
                tr(if self.group_by_name {
                    "history.actions.ungroup"
                } else {
                    "history.actions.group"
                }),
            ),
            (
                B::HistoryOverlay,
                if has_selected || self.overlay.is_some() {
                    tr(if self.overlay.is_some() {
                        "history.actions.clear_overlay"
                    } else {
                        "history.actions.overlay"
                    })
                } else {
                    ""
                },
            ),
            (B::HistoryLeft, tr("history.actions.cursor")),
            (B::HistoryPageLeft, tr("history.actions.cursor_fast")),
            (B::HistoryZoomIn, tr("history.actions.zoom")),
            (B::HistoryRangeStart, tr("history.actions.range")),
            (
                B::HistoryZoomSelection,
                if self.active_range().is_some() {
                    tr("history.actions.zoom_selection")
                } else {
                    ""
                },
            ),
            (B::HistoryMetric, tr("history.actions.metric")),
            (B::HistoryLatest, tr("history.actions.latest")),
            (
                B::Clear,
                if filtered {
                    tr("actions.clear")
                } else if self.has_range() {
                    tr("history.actions.clear_range")
                } else if !self.follow {
                    tr("history.actions.exit_cursor")
                } else {
                    ""
                },
            ),
        ];
        Footer {
            status,
            keys,
            warning,
            toolbar: layout::desktop(frame.area()).then_some(title),
        }
        .draw(
            frame,
            ctx,
            &mut self.shortcuts,
            || filter_summary.unwrap_or_default(),
            &actions,
        );
        if ctx.confirm.is_none()
            && let Some(rect) = search
        {
            self.shortcuts.add(rect, B::Filter);
        }
    }
}

fn summary_for_snapshot(snap: &InstantSnapshot, accent: Color) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];
    if let Some(cpu) = snap.cpu_avg {
        spans.push(Span::raw(format!("{} ", tr("history.summary.cpu"))).fg(theme::MUTED));
        spans.push(Span::raw(format!("{}  ", pct(Some(cpu as f32)))).fg(theme::TEXT));
    }
    if let Some(mem) = snap.memory_used {
        spans.push(Span::raw(format!("{} ", tr("history.summary.mem"))).fg(theme::MUTED));
        let text = if snap.memory_total > 0 {
            format!("{}/{}  ", bytes(mem as u64), bytes(snap.memory_total))
        } else {
            format!("{}  ", bytes(mem as u64))
        };
        spans.push(Span::raw(text).fg(theme::TEXT));
    }
    if let Some(disk) = sum_opt(snap.disk_read_bps, snap.disk_write_bps) {
        spans.push(Span::raw(format!("{} ", tr("history.summary.disk"))).fg(theme::MUTED));
        spans.push(Span::raw(format!("{}  ", rate(Some(disk as u64)))).fg(theme::TEXT));
    }
    if let Some(net) = sum_opt(snap.network_rx_bps, snap.network_tx_bps) {
        spans.push(Span::raw(format!("{} ", tr("history.summary.net"))).fg(theme::MUTED));
        spans.push(Span::raw(format!("{}  ", rate(Some(net as u64)))).fg(theme::TEXT));
    }
    if let Some(gpu) = snap.gpu_avg {
        spans.push(Span::raw(format!("{} ", tr("history.summary.gpu"))).fg(theme::MUTED));
        spans.push(Span::raw(format!("{}  ", pct(Some(gpu as f32)))).fg(accent));
    }
    Line::from(spans)
}

fn summary_for_interval(iv: &IntervalStats, accent: Color) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];
    if let (Some(avg), Some(pk)) = (iv.cpu_avg, iv.cpu_peak) {
        spans.push(Span::raw(format!("{} ", tr("history.summary.cpu"))).fg(theme::MUTED));
        spans.push(Span::raw(format!("{avg:.1}/{pk:.1}%  ")).fg(theme::TEXT));
    }
    if let Some(mem) = iv.memory_peak {
        spans.push(Span::raw(format!("{} ", tr("history.summary.mem"))).fg(theme::MUTED));
        spans.push(
            Span::raw(format!(
                "{} {}  ",
                tr("history.summary.peak"),
                bytes(mem as u64)
            ))
            .fg(theme::TEXT),
        );
    }
    if let Some(disk) = sum_opt(iv.disk_read_avg, iv.disk_write_avg) {
        spans.push(Span::raw(format!("{} ", tr("history.summary.disk"))).fg(theme::MUTED));
        spans.push(Span::raw(format!("{}  ", rate(Some(disk as u64)))).fg(theme::TEXT));
    }
    if let Some(net) = sum_opt(iv.network_rx_avg, iv.network_tx_avg) {
        spans.push(Span::raw(format!("{} ", tr("history.summary.net"))).fg(theme::MUTED));
        spans.push(Span::raw(format!("{}  ", rate(Some(net as u64)))).fg(theme::TEXT));
    }
    if let Some(gpu) = iv.gpu_peak {
        spans.push(Span::raw(format!("{} ", tr("history.summary.gpu"))).fg(theme::MUTED));
        spans.push(Span::raw(format!("{gpu:.1}%  ")).fg(accent));
    }
    Line::from(spans)
}

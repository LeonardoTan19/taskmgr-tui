use super::state::DiskReading;
use super::{Category, Item, Metric, PerformanceAction, PerformancePage, Row, Window, metric, pct};
use crate::{
    collect::Snapshot,
    ui::{
        PageAction, theme,
        widgets::{metric_card::draw_trend, selection, status_bar::Status},
    },
};
use crossterm::event::{MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{Block, Borders},
};
use std::time::Instant;

impl Category {
    pub(super) fn color(self) -> Color {
        match self {
            Self::Cpu => theme::palette().accent,
            Self::Memory => theme::palette().secondary,
            Self::Disk => Color::Rgb(150, 216, 113),
            Self::Network => Color::Rgb(255, 183, 108),
            Self::Gpu => Color::Rgb(234, 146, 210),
        }
    }
}

impl PerformancePage {
    // Headers occupy multiple lines. All devices occupy one.
    fn lines(&self, index: usize) -> std::ops::Range<usize> {
        let row = &self.rows[index];
        let headers = row.category as usize + usize::from(row.item.is_some());
        let start = index + headers * self.card_height.saturating_sub(1);
        let height = if row.item.is_none() {
            self.card_height
        } else {
            1
        };
        start..start + height
    }

    fn row_at(&self, y: usize) -> usize {
        // Only the five headers add lines, so at most 15 steps at any core count.
        let mut i = y.min(self.rows.len() - 1);
        while self.lines(i).start > y {
            i -= 1;
        }
        i
    }

    pub(super) fn menu_mouse(&mut self, event: MouseEvent) -> bool {
        if self.card_height == 0 || self.rows.is_empty() {
            return false;
        }
        let lines = self.lines(self.selected);
        let current = if event.kind == MouseEventKind::ScrollDown {
            lines.end - 1
        } else {
            lines.start
        };
        let Some(hit) = self.scroll.hit(event, current) else {
            return false;
        };
        self.offset = hit.offset;
        self.selected = self.row_at(hit.index);
        // Scrolling past part of a card should move focus to a fully visible row.
        if !hit.clicked {
            let lines = self.lines(self.selected);
            if lines.start < hit.offset {
                self.selected += 1;
            } else if lines.end > hit.offset + self.menu_height {
                self.selected -= 1;
            }
        }
        if hit.clicked && self.rows[self.selected].count > 0 {
            self.handle(PageAction::Performance(PerformanceAction::Toggle));
        }
        true
    }

    pub(super) fn draw_menu(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        side: bool,
        s: &Snapshot,
        window: Window,
    ) {
        let height = usize::from(area.height);
        let card_height = if side && area.width >= 21 && height >= 15 {
            (height / Category::ORDER.len()).min(4)
        } else {
            1
        };
        if self.card_height != card_height {
            // Anchor the same logical row when changing between cards and compact rows.
            let index = self.row_at(self.offset);
            self.card_height = card_height;
            self.offset = self.lines(index).start;
        }
        self.menu_height = height;
        self.cards.clear();
        let len = self.lines(self.rows.len() - 1).end;
        let selected = self.lines(self.selected);
        self.offset = selection::offset(
            self.offset.min(selected.start),
            selected.end - 1,
            len,
            height,
        );
        if side {
            frame.render_widget(
                Block::new()
                    .borders(Borders::RIGHT)
                    .border_style(Style::new().fg(theme::RULE)),
                area,
            );
        }
        let width = area.width - u16::from(side || len > height);
        let start = self.row_at(self.offset);
        let bottom = self.offset + height;
        for (index, row) in self.rows.iter().enumerate().skip(start) {
            let lines = self.lines(index);
            if lines.start >= bottom {
                break;
            }
            let top = lines.start.max(self.offset);
            let y = area.y + (top - self.offset) as u16;
            let visible = lines.end.min(bottom) - top;
            let rect = Rect::new(area.x, y, width, visible as u16);
            let selected = self.selected == index;
            if let Some(item) = &row.item {
                draw_child(frame, rect, row, item, selected, s);
            } else {
                self.cards.push((rect, index));
                let data = self
                    .metrics
                    .entry(index)
                    .or_insert_with(|| metric(s, row, window));
                let next = if visible < 3 {
                    draw_compact(frame, rect, row, data, window)
                } else {
                    draw_card(frame, rect, row, data, window)
                };
                self.next_column = self.next_column.into_iter().chain(next).min();
            }
            if selected {
                // Paint after the mini chart so selection covers its panel too.
                let buf = frame.buffer_mut();
                buf.set_style(rect, Style::new().bg(theme::palette().selection));
                for y in rect.top()..rect.bottom() {
                    buf[(rect.x, y)]
                        .set_symbol("▎")
                        .set_fg(row.category.color());
                }
            } else if visible < 3 {
                frame
                    .buffer_mut()
                    .set_style(rect, Style::new().bg(theme::palette().panel));
            }
        }
        // Without a scrollbar the divider is outside the interactive list.
        let scroll_area = if len > height {
            area
        } else {
            Rect { width, ..area }
        };
        self.scroll.draw(frame, scroll_area, len, self.offset);
    }
}

fn draw_child(
    frame: &mut Frame<'_>,
    rect: Rect,
    row: &Row,
    item: &Item,
    selected: bool,
    s: &Snapshot,
) {
    let color = row.category.color();
    let mut label = Line::from(vec!["  ".into(), row.label.as_str().into()]);
    if let Item::Core(index) = item
        && label.width() + 8 > usize::from(rect.width)
    {
        label = Line::from(format!("  #{index}"));
    }
    let width = label.width();
    if selected {
        label = label.bold().fg(color);
    }
    frame.render_widget(label, rect);
    // Read only the latest sample. Building chart history for every core is costly.
    let system = s.system.data.as_deref();
    let usage = match item {
        Item::Auxiliary => return,
        Item::Core(i) => system.and_then(|v| v.cores.get(*i).copied().flatten()),
        Item::Ram => system.and_then(|v| v.memory_percent()),
        Item::Swap => system.and_then(|v| v.swap_percent()),
        Item::Device(id) if row.category == Category::Gpu => s
            .gpus
            .data
            .as_ref()
            .and_then(|rows| rows.iter().find(|v| v.id == *id))
            .and_then(|v| v.usage),
        Item::Device(_) => match row.disk_reading {
            Some(DiskReading::Capacity(total)) => {
                let capacity = crate::common::bytes(total).replace(".0 ", " ");
                draw_reading(frame, rect, width, capacity, theme::TEXT);
                return;
            }
            Some(DiskReading::Usage(usage)) => usage,
            None => return,
        },
    }
    .filter(|v| v.is_finite());
    let Some((end, _)) = draw_reading(frame, rect, width, pct(usage), theme::TEXT) else {
        return;
    };
    let Some(usage) = usage else { return };
    // Reserve room for three-digit core indices and a full 100.0% reading.
    let cells = end.saturating_sub(8 + (width as u16).max(10)).min(10);
    if cells >= 3 {
        let filled = (usage.clamp(0., 100.) * f32::from(cells) / 100.).round() as u16;
        let bar = Line::from(vec![
            "━".repeat(filled.into()).fg(color),
            "─".repeat((cells - filled).into()).fg(theme::RULE),
        ]);
        frame.render_widget(bar, Rect::new(rect.x + end - 7 - cells, rect.y, cells, 1));
    }
}

fn draw_reading(
    frame: &mut Frame<'_>,
    rect: Rect,
    width: usize,
    mut text: String,
    color: Color,
) -> Option<(u16, usize)> {
    let end = rect.width.saturating_sub(1);
    let available = usize::from(end).saturating_sub(width + 1);
    if Line::from(text.as_str()).width() > available {
        text.retain(|c| c != ' ');
    }
    let line = Line::from(text);
    let cells = line.width();
    if cells > available {
        return None;
    }
    frame.render_widget(line.fg(color).right_aligned(), Rect { width: end, ..rect });
    Some((end, cells))
}

fn category_label(row: &Row, width: usize) -> Line<'_> {
    let mut label = Line::from(row.label.as_str());
    if label.width() > width {
        label = Line::from(format!(
            "{} {}",
            row.label.chars().next().unwrap_or(' '),
            row.category.title()
        ));
    }
    label
}

fn draw_compact(
    frame: &mut Frame<'_>,
    rect: Rect,
    row: &Row,
    data: &Metric,
    window: Window,
) -> Option<Instant> {
    let warning = matches!(data.status, Some(Status::Warning(_) | Status::Error(_)));
    let [first, second] = &data.readings;
    let rates = matches!(row.category, Category::Disk | Category::Network);
    let mut value = if rates && !second.is_empty() {
        format!("↓{first} ↑{second}")
    } else {
        first.clone()
    };
    if warning {
        value.insert_str(0, "! ");
    }
    let end = rect.width.saturating_sub(1);
    // Reserve a fixed reading width so changing digits do not rescale the trend.
    let reserve = if rates { 30 } else { 10 };
    let mut label = category_label(row, usize::from(end).saturating_sub(reserve + 2));
    label.spans.insert(0, "  ".into());
    let label_width = label.width();
    frame.render_widget(label.bold().fg(row.category.color()), rect);
    let color = if warning { Color::Yellow } else { theme::TEXT };
    let (_, cells) = draw_reading(frame, rect, label_width, value, color)?;
    let start = label_width + 1;
    let width = usize::from(end).saturating_sub(start + reserve.max(cells + 1));
    if width < 5 {
        return None;
    }
    draw_trend(
        frame,
        Rect::new(rect.x + start as u16, rect.y, width as u16, 1),
        data,
        window,
    )
}

fn draw_card(
    frame: &mut Frame<'_>,
    rect: Rect,
    row: &Row,
    data: &Metric,
    window: Window,
) -> Option<Instant> {
    // Leave 13 columns for either a category label or a directional rate.
    let plot = Rect::new(rect.x + 1, rect.y, rect.width - 15, 3);
    let text = Rect::new(plot.right() + 1, rect.y, 13, 3);
    let color = row.category.color();
    let warning = matches!(data.status, Some(Status::Warning(_) | Status::Error(_)));
    let label = category_label(row, text.width.into());
    frame.render_widget(label.bold().fg(color), text);
    if warning {
        frame.render_widget(
            "!".yellow().bold(),
            Rect::new(plot.right(), rect.y + 1, 1, 1),
        );
    }
    let directions = match row.category {
        Category::Disk | Category::Network => ["↓ ", "↑ "],
        _ => ["", ""],
    };
    let color = if warning { Color::Yellow } else { theme::TEXT };
    for ((value, prefix), area) in data
        .readings
        .iter()
        .zip(directions)
        .zip(text.rows().skip(1))
    {
        if value.is_empty() {
            continue;
        }
        let mut value = format!("{prefix}{value}");
        if Line::from(value.as_str()).width() > text.width as usize {
            value = value.replace(' ', "");
        }
        frame.render_widget(value.fg(color), area);
    }
    frame
        .buffer_mut()
        .set_style(plot, Style::new().bg(theme::palette().panel));
    draw_trend(frame, plot, data, window)
}

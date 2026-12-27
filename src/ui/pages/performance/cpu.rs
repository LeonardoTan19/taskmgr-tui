use super::*;
use ratatui::{layout::Rect, style::Stylize, text::Line, widgets::Paragraph};
pub(super) fn metric(
    d: &DomainView<crate::core::SystemInfo, crate::collect::history::SystemPoint>,
    item: Option<&Item>,
    window: Window,
) -> Metric {
    let (name, i) = match item {
        Some(Item::Core(i)) => (msg!("performance.cpu.logical_core", i = i), Some(*i)),
        _ => (tr("performance.cpu.total").into(), None),
    };
    let value = |v: &crate::core::SystemInfo| match i {
        Some(i) => v.cores.get(i).copied().flatten(),
        None => v.cpu_percent,
    };
    let usage = pct(d.data.as_deref().and_then(value));
    Metric {
        detail: format!("{name}  {usage}"),
        readings: [usage, String::new()],
        status: health(d),
        series: vec![series(
            window,
            d,
            Category::Cpu.title(),
            Category::Cpu.color(),
            |v| match i {
                Some(i) => v.cores.get(i)?.get(),
                None => v.cpu_percent.get(),
            },
        )],
        unit: Unit::Percent,
    }
}

pub(super) fn draw_stats(
    frame: &mut Frame<'_>,
    area: Rect,
    system: Option<&crate::core::SystemInfo>,
) -> Rect {
    let Some(system) =
        system.filter(|s| !s.cores.is_empty() && area.width >= 44 && area.height >= 15)
    else {
        return area;
    };
    let busiest = system
        .cores
        .iter()
        .enumerate()
        .filter_map(|(index, value)| value.filter(|v| v.is_finite()).map(|v| (index, v)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, v)| format!("#{index}  {}", pct(Some(v))))
        .unwrap_or_else(|| "—".into());
    let width = ((area.width - 2) / 3).min(24);
    for (i, (label, value)) in [
        (tr("performance.cpu.usage"), pct(system.cpu_percent)),
        (
            tr("performance.cpu.logical"),
            system.cores.len().to_string(),
        ),
        (tr("performance.cpu.busiest"), busiest),
    ]
    .into_iter()
    .enumerate()
    {
        let cell = Rect::new(area.x + 1 + i as u16 * width, area.bottom() - 2, width, 2);
        let lines = vec![
            Line::from(label).fg(crate::ui::theme::MUTED),
            Line::from(value).bold(),
        ];
        frame.render_widget(Paragraph::new(lines), cell);
    }
    Rect {
        height: area.height - 3,
        ..area
    }
}

pub(super) fn draw_grid(
    frame: &mut Frame<'_>,
    area: Rect,
    system: &DomainView<crate::core::SystemInfo, crate::collect::history::SystemPoint>,
    selected: Option<&Item>,
    cache: &mut std::collections::HashMap<usize, Metric>,
    window: Window,
) -> Option<Instant> {
    use crate::ui::{theme, widgets::metric_card::draw_trend};
    let count = system.data.as_ref()?.cores.len();
    let focus = match selected {
        Some(Item::Core(i)) => Some(*i),
        _ => None,
    };
    // Leave a row for the visible range, then at least three plot rows per core.
    let cols = (area.width as usize / 14).min(8).min(count);
    let rows = ((area.height as usize - 1) / 4)
        .min(8)
        .min(count.div_ceil(cols));
    let capacity = rows * cols;
    let first = focus.unwrap_or(0) / capacity * capacity;
    let end = (first + capacity).min(count);
    let title = format!(
        " {}  #{}–{} / {}   {}s",
        tr("performance.cpu.logical"),
        first,
        end - 1,
        count,
        window.span.as_secs_f64()
    );
    let title = Line::from(title);
    let title = if title.width() > usize::from(area.width) {
        Line::from(format!(
            " #{}–{} / {}  {}s",
            first,
            end - 1,
            count,
            window.span.as_secs_f64()
        ))
    } else {
        title
    };
    frame.render_widget(title.bold(), area);
    let mut next = None;
    for index in first..end {
        let col = (index - first) % cols;
        let row = (index - first) / cols;
        let x = |i| area.x + (i * area.width as usize / cols) as u16;
        let y = |i| area.y + 1 + (i * (area.height as usize - 1) / rows) as u16;
        let cell = Rect::new(
            x(col) + 1,
            y(row),
            x(col + 1) - x(col) - 1,
            y(row + 1) - y(row),
        );
        let data = cache
            .entry(index)
            .or_insert_with(|| metric(system, Some(&Item::Core(index)), window));
        let active = focus == Some(index);
        let label = format!("{}#{index}", if active { "▎" } else { " " });
        frame.render_widget(Line::from(label).bold(), cell);
        frame.render_widget(Line::from(data.readings[0].as_str()).right_aligned(), cell);
        let plot = Rect::new(cell.x, cell.y + 1, cell.width, cell.height - 1);
        let bg = if active {
            theme::palette().selection
        } else {
            theme::palette().panel
        };
        frame
            .buffer_mut()
            .set_style(cell, ratatui::style::Style::new().bg(bg));
        next = next
            .into_iter()
            .chain(draw_trend(frame, plot, data, window))
            .min();
    }
    next
}

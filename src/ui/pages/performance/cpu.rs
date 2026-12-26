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

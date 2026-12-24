use crate::i18n::tr;
use crate::ui::Tab;
use crate::ui::theme::palette;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};

fn read_badge(width: usize, readonly: bool) -> Option<&'static str> {
    readonly.then_some(if width < 24 {
        tr("app.readonly_badge").trim()
    } else {
        tr("app.readonly_badge")
    })
}

fn tab_labels(
    width: usize,
    readonly: bool,
    active: Tab,
) -> [(Tab, Span<'static>); Tab::ORDER.len()] {
    let badge = read_badge(width, readonly);
    let labels = Tab::ORDER.map(Tab::labels);
    let badge_width = badge.map_or(0, |badge| Span::raw(badge).width());
    let needed = labels
        .iter()
        .map(|(full, _)| Span::raw(*full).width() + 1)
        .sum::<usize>()
        + badge_width;
    let compact = labels
        .iter()
        .map(|(_, short)| Span::raw(*short).width() + 1)
        .sum::<usize>()
        + badge_width
        > width;
    std::array::from_fn(|index| {
        let tab = Tab::ORDER[index];
        let (full, short) = labels[index];
        if compact {
            return match index {
                0 => (active.adjacent(true), Span::raw("‹ ")),
                1 => (active, Span::raw(format!(" {} ", active.labels().1))),
                2 => (active.adjacent(false), Span::raw(" ›")),
                _ => (active, Span::raw("")),
            };
        }
        let label = if width < needed {
            format!(" {short}")
        } else if width < needed + labels.len() {
            format!(" {full}")
        } else {
            format!(" {full} ")
        };
        (tab, Span::raw(label))
    })
}

pub fn tab_at(width: u16, readonly: bool, active: Tab, column: u16) -> Option<(Tab, Rect)> {
    let mut end = 0;
    tab_labels(width.into(), readonly, active)
        .into_iter()
        .find_map(|(tab, span)| {
            let start = end;
            end = (end + span.width()).min(usize::from(width));
            (usize::from(column) < end)
                .then_some((tab, Rect::new(start as u16, 0, (end - start) as u16, 1)))
        })
}

pub fn width(width: u16, ctx: &crate::ui::PageCtx<'_>) -> u16 {
    width.saturating_sub(Span::raw(record_badge(width, ctx)).width() as u16)
}

fn record_badge<'a>(width: u16, ctx: &crate::ui::PageCtx<'a>) -> &'a str {
    match ctx.recording {
        Some(_) if width < 26 => "● REC",
        Some(text) => text,
        None => "",
    }
}

pub fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    active: Tab,
    ctx: &crate::ui::PageCtx<'_>,
    info: String,
) {
    let mut line = Line::default();
    let readonly = ctx.readonly;
    let recording = record_badge(area.width, ctx);
    let width = usize::from(width(area.width, ctx));
    let badge = read_badge(width, readonly);
    let badge_width = badge.map_or(0, |badge| Span::raw(badge).width());
    for (tab, span) in tab_labels(width, readonly, active) {
        line.push_span(if tab == active {
            span.style(palette().focused())
        } else {
            span.gray()
        });
    }
    let free = width.saturating_sub(line.width() + badge_width);
    let info = Span::raw(info);
    let padding = if info.width() < free {
        let pad = free - info.width();
        line.push_span(info);
        pad
    } else {
        free
    };
    line.push_span(" ".repeat(padding));
    line.push_span(recording.red().bold());
    if let Some(badge) = badge {
        line.push_span(Span::raw(badge).black().bg(Color::Yellow).bold());
    }
    frame.render_widget(Paragraph::new(line).bg(palette().panel), area);
}

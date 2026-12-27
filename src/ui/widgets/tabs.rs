use crate::i18n::tr;
use crate::ui::{
    PageCtx, Tab, layout,
    theme::{self, palette},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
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
    let active = active.main_tab();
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

fn rail_items(area: Rect) -> impl Iterator<Item = (Tab, Rect)> {
    Tab::ORDER.into_iter().enumerate().map(move |(i, tab)| {
        (
            tab,
            Rect::new(area.x + 1, area.y + i as u16 * 2, area.width - 2, 1),
        )
    })
}

pub fn toggle_button(rail: Rect) -> Rect {
    Rect::new(rail.x + 1, rail.y - 2, 3, 1)
}

pub fn settings_button(rail: Rect) -> Rect {
    Rect::new(rail.x + 1, rail.bottom() - 2, rail.width - 2, 1)
}

pub fn search_box(screen: Rect, ctx: &PageCtx<'_>) -> Rect {
    let (available, _) = split_recording(screen.width, ctx);
    let right = available.saturating_sub(
        2 + read_badge(screen.width.into(), ctx.readonly)
            .map_or(0, |s| Span::raw(s).width() as u16),
    );
    let width = (screen.width / 2).min(50).min(right.saturating_sub(22));
    let x = ((screen.width - width) / 2).min(right.saturating_sub(width));
    Rect::new(screen.x + x, screen.y, width, 1)
}

pub fn search(
    frame: &mut Frame<'_>,
    area: Rect,
    value: &str,
    draft: Option<&super::editor::TextInput>,
) {
    use super::editor::{Keep, clip};
    let width = area.width.saturating_sub(4).into();
    let text = if let Some(input) = draft {
        input.render(width)
    } else if value.is_empty() {
        let key = crate::config::keys::Binding::Filter.label();
        clip(format!("{}  [{key}]", tr("app.search")), width, Keep::Start)
    } else {
        clip(value.into(), width, Keep::Start)
    };
    let line = Line::from(vec![" ⌕  ".fg(palette().accent), Span::raw(text)]);
    frame.render_widget(
        Paragraph::new(line)
            .bg(palette().selection)
            .fg(if draft.is_some() || !value.is_empty() {
                theme::TEXT
            } else {
                theme::MUTED
            }),
        area,
    );
}

pub fn tab_at(
    area: Rect,
    readonly: bool,
    active: Tab,
    column: u16,
    row: u16,
) -> Option<(Tab, Rect)> {
    if area.height > 1 {
        return rail_items(area).find(|(_, r)| r.contains((column, row).into()));
    }
    let mut end = area.x;
    tab_labels(area.width.into(), readonly, active)
        .into_iter()
        .find_map(|(tab, span)| {
            let start = end;
            end = start.saturating_add(span.width() as u16).min(area.right());
            (column < end).then_some((tab, Rect::new(start, area.y, end - start, 1)))
        })
}

pub fn area(screen: Rect, ctx: &PageCtx<'_>) -> Rect {
    if let Some(rail) = layout::navigation(screen, ctx.sidebar_collapsed) {
        return rail;
    }
    if !layout::fits(screen, Tab::Processes) {
        return Rect::default();
    }
    let (width, _) = split_recording(screen.width, ctx);
    Rect::new(screen.x, screen.y, width, 1)
}

fn split_recording<'a>(width: u16, ctx: &PageCtx<'a>) -> (u16, &'a str) {
    let badge = match ctx.recording {
        Some(_) if width < 26 => "● REC",
        Some(text) => text,
        None => "",
    };
    (width.saturating_sub(Span::raw(badge).width() as u16), badge)
}

pub fn draw_underlined_title(
    frame: &mut Frame<'_>,
    title: Rect,
    active: Tab,
    ctx: &PageCtx<'_>,
    info: String,
) {
    if let Some(heading) = title.rows().next() {
        draw(frame, heading, active, ctx, info);
        // Compact layouts share the last title row with the navigation.
        let rule = title.rows().nth(1).unwrap_or(heading);
        frame.buffer_mut().set_style(rule, theme::RULE_UNDERLINE);
    }
}

pub fn draw(frame: &mut Frame<'_>, area: Rect, active: Tab, ctx: &PageCtx<'_>, info: String) {
    let active = active.main_tab();
    if let Some(rail) = layout::navigation(frame.area(), ctx.sidebar_collapsed) {
        draw_rail(frame, rail, active, ctx, area, info);
        return;
    }
    let mut line = Line::default();
    let readonly = ctx.readonly;
    let (width, recording) = split_recording(area.width, ctx);
    let width = usize::from(width);
    let active = active.main_tab();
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

fn draw_rail(
    frame: &mut Frame<'_>,
    rail: Rect,
    active: Tab,
    ctx: &PageCtx<'_>,
    title: Rect,
    info: String,
) {
    let p = palette();
    let screen = frame.area();
    let top = Rect {
        height: 2,
        ..screen
    };
    let chrome = Style::new().bg(p.panel).fg(theme::TEXT);
    let buf = frame.buffer_mut();
    buf.set_style(rail, chrome);
    buf.set_style(top, chrome);
    buf.set_style(title, Style::new().bg(theme::CONTENT).fg(theme::TEXT));
    frame.render_widget(
        Line::from(vec!["      ".into(), tr("app.name").bold()]),
        top,
    );
    let toggle = if ctx.sidebar_collapsed {
        " » "
    } else {
        " « "
    };
    frame.render_widget(
        toggle.fg(p.accent).bg(p.selection).bold(),
        toggle_button(rail),
    );
    let mut badges = Line::default();
    if let Some(rec) = ctx.recording {
        badges.push_span(rec.light_red().bold());
    }
    if ctx.readonly {
        badges.push_span(tr("app.readonly_badge").yellow());
    }
    badges.push_span(" ");
    frame.render_widget(badges.right_aligned(), top);
    for (tab, rect) in rail_items(rail) {
        let label = tab.labels().0;
        let icon = match tab {
            Tab::Processes => "▤",
            Tab::Performance => "∿",
            Tab::Services => "≡",
            Tab::Startup => "↗",
            Tab::Sessions => "♙",
            Tab::Network => "⇄",
            Tab::System => "ⓘ",
        };
        let text = if ctx.sidebar_collapsed {
            format!("{icon} ")
        } else if rect.width >= 18 {
            format!(" {icon}  {label}")
        } else {
            format!(" {label}")
        };
        let mut line = if active == tab {
            Line::from("▎".fg(p.accent)).bg(p.selection).bold()
        } else {
            Line::from(" ")
        };
        line.push_span(text);
        frame.render_widget(line, rect);
    }
    let settings = if ctx.sidebar_collapsed {
        Line::from(" ⚙ ")
    } else {
        let prefix = if rail.width >= 20 { "  ⚙  " } else { "  " };
        Line::from(format!("{prefix}{}", tr("settings.title")))
    };
    frame.render_widget(settings, settings_button(rail));
    let heading = Line::from(vec![
        "  ".into(),
        active.labels().0.bold(),
        info.fg(theme::MUTED),
    ]);
    frame.render_widget(heading, title);
    if let Some(rule) = title.rows().nth(1) {
        frame.render_widget("─".repeat(rule.width.into()).fg(theme::RULE), rule);
    }
}

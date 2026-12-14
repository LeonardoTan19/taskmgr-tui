use super::Tab;
use crate::i18n::tr;
use crate::ui::theme::palette;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};

pub fn tabs(frame: &mut Frame<'_>, area: Rect, active: Tab, readonly: bool, info: String) {
    let mut line = Line::default();
    let width = area.width as usize;
    let badge = if readonly {
        tr("tab.read")
    } else if matches!(active, Tab::Sessions | Tab::Performance) {
        tr("tab.view")
    } else {
        tr("tab.write")
    };
    let labels = Tab::ORDER.map(|tab| match tab {
        Tab::Processes => (tr("tab.processes"), tr("tab.proc")),
        Tab::Performance => (tr("tab.performance"), tr("tab.perf")),
        Tab::Services => (tr("tab.services"), tr("tab.svc")),
        Tab::Startup => (tr("tab.startup"), tr("tab.boot")),
        Tab::Sessions => (tr("tab.sessions"), tr("tab.login")),
    });
    let badge_width = Span::raw(badge).width();
    let needed = labels
        .iter()
        .map(|(full, _)| Span::raw(*full).width() + 1)
        .sum::<usize>()
        + badge_width;
    for (tab, (full, short)) in Tab::ORDER.into_iter().zip(labels) {
        let label = if width < needed {
            format!(" {short}")
        } else if width < needed + 5 {
            format!(" {full}")
        } else {
            format!(" {full} ")
        };
        let span = Span::raw(label);
        line.push_span(if tab == active {
            span.black().bg(palette().accent).bold()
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
    line.push_span(
        Span::raw(badge)
            .black()
            .bg(if readonly {
                Color::Yellow
            } else {
                palette().accent
            })
            .bold(),
    );
    frame.render_widget(Paragraph::new(line).bg(palette().panel), area);
}

pub fn hints(frame: &mut Frame<'_>, area: Rect, actions: &[&str], navigation: bool) {
    let mut line = Line::default();
    let common = [
        tr("key.tabs"),
        tr("key.select"),
        tr("key.refresh"),
        tr("key.quit"),
        tr("key.reload"),
        tr("key.language"),
    ];
    let width = area.width as usize;
    let common = if width >= 96 {
        &common[..]
    } else {
        &common[..4]
    };
    let common_width = common
        .iter()
        .map(|s| Line::from(*s).width() + 1)
        .sum::<usize>();
    // Align global shortcuts on the right. Prioritize local actions in narrow terminals.
    let reserve = if navigation && width >= 64 {
        common_width
    } else {
        0
    };
    for (items, limit) in [(actions, width - reserve), (common, width)] {
        for hint in items {
            let Some((key, label)) = hint.split_once(' ') else {
                continue;
            };
            if line.width() + Line::from(*hint).width() + 1 > limit {
                continue;
            }
            line.push_span(" ");
            line.push_span(
                Span::raw(crate::config::keys::label(key))
                    .fg(palette().accent)
                    .bold(),
            );
            line.push_span(format!(" {label}"));
        }
        if !navigation {
            break;
        }
        if reserve > 0 && limit < width {
            line.push_span(" ".repeat(limit - line.width()));
        }
    }
    frame.render_widget(Paragraph::new(line).bg(palette().panel).gray(), area);
}

pub fn editor(frame: &mut Frame<'_>, status: Rect, keys: Rect, input: &str) {
    frame.render_widget(
        Paragraph::new(msg!("filter.edit", input = input))
            .bg(palette().panel)
            .fg(palette().accent),
        status,
    );
    hints(frame, keys, &[tr("key.apply"), tr("key.cancel")], false);
}

use super::{panel, shortcuts::Shortcuts};
use crate::{common::clean_name, i18n::tr, ui::Dialog};
use crate::{
    core::ProcessRow,
    ui::theme::{MUTED, palette},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::Line,
    widgets::{Block, Paragraph},
};

/// Confirmation is only actionable when the entire target label fits.
pub fn confirm_change(
    frame: &mut Frame<'_>,
    shortcuts: &mut Shortcuts,
    footer: Option<Rect>,
    dialog: &Option<Dialog<'_>>,
) -> bool {
    let (Some(footer), Some(Dialog::Change(change))) = (footer, dialog) else {
        return false;
    };
    let label = change.label();
    let area = frame.area();
    let line = Line::from(clean_name(&label)).yellow();
    if line.width() + 4 > area.width as usize {
        frame.render_widget(tr("confirmation.resize_or_cancel"), footer);
        return false;
    }
    confirmation(frame, shortcuts, tr("confirmation.title"), vec![line]);
    true
}

fn confirmation(
    frame: &mut Frame<'_>,
    shortcuts: &mut Shortcuts,
    title: &'static str,
    mut lines: Vec<Line<'_>>,
) {
    let screen = frame.area();
    if screen.is_empty() {
        return;
    }
    let accept = Line::from(tr("confirmation.accept"));
    let cancel = Line::from(tr("confirmation.cancel"));
    let button_width = u16::try_from(accept.width() + 3 + cancel.width()).unwrap_or(u16::MAX);
    let content_width = lines
        .iter()
        .map(Line::width)
        .max()
        .unwrap_or(0)
        .max(usize::from(button_width))
        .max(Line::from(title).width());
    let width = u16::try_from(content_width.saturating_add(4))
        .unwrap_or(u16::MAX)
        .min(screen.width);
    let needed_height = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_add(3);
    let bordered = screen.height >= needed_height && width >= button_width.saturating_add(2);
    let (height, shown) = if bordered {
        (needed_height, lines.len())
    } else {
        let shown = lines
            .len()
            .min(usize::from(screen.height.saturating_sub(1)));
        let height = u16::try_from(shown + 1)
            .unwrap_or(u16::MAX)
            .min(screen.height);
        (height, shown)
    };
    lines.truncate(shown);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    draw_confirmation(frame, shortcuts, area, title, lines, bordered);
}

fn draw_confirmation(
    frame: &mut Frame<'_>,
    shortcuts: &mut Shortcuts,
    area: Rect,
    title: &'static str,
    lines: Vec<Line<'_>>,
    bordered: bool,
) {
    let block = if bordered {
        Block::bordered()
            .border_style(Color::Yellow)
            .title(Line::from(title).yellow())
    } else {
        Block::default()
    }
    .bg(palette().panel)
    .white();
    let inner = panel::overlay(frame, area, block);
    if inner.is_empty() {
        return;
    }
    let text_height = inner.height.saturating_sub(1);
    if text_height > 0 {
        frame.render_widget(
            Paragraph::new(lines).centered(),
            Rect::new(inner.x, inner.y, inner.width, text_height),
        );
    }
    if inner.height >= 2 {
        shortcuts.confirmation(
            frame,
            Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1),
        );
    }
}

pub fn confirm_clear_history(frame: &mut Frame<'_>, shortcuts: &mut Shortcuts) {
    let lines = vec![Line::from(tr("history.clear_confirm")).yellow().bold()];
    confirmation(frame, shortcuts, tr("history.clear_title"), lines);
}

pub fn confirm_unknown_keys(frame: &mut Frame<'_>, shortcuts: &mut Shortcuts, keys: &[String]) {
    let mut lines = vec![
        Line::from(msg!("settings.unknown.prompt", count = keys.len()))
            .yellow()
            .bold(),
    ];
    lines.extend(keys.iter().take(5).map(|key| Line::from(clean_name(key))));
    confirmation(frame, shortcuts, tr("settings.unknown.title"), lines);
}

pub fn confirm_process(
    frame: &mut Frame<'_>,
    target: &ProcessRow,
    termination: &str,
    count: Option<usize>,
    shortcuts: &mut Shortcuts,
) {
    let lines = vec![
        Line::from(if count.is_some() {
            msg!("processes.confirmation.tree", termination = termination)
        } else {
            msg!("processes.confirmation.process", termination = termination)
        })
        .yellow()
        .bold(),
        Line::from(clean_name(&target.name)).bold(),
        Line::from(match count {
            Some(n) => msg!(
                "processes.confirmation.tree_summary",
                pid = target.key.pid,
                n = n
            ),
            None => format!("PID {}", target.key.pid),
        }),
        Line::from(tr("processes.confirmation.unsaved_warning")).fg(MUTED),
    ];
    confirmation(frame, shortcuts, tr("confirmation.title"), lines);
}

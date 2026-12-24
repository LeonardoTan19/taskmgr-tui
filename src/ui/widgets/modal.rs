use super::shortcuts::Shortcuts;
use crate::{common::clean_name, i18n::tr, ui::Dialog};
use crate::{
    core::ProcessRow,
    ui::theme::{MUTED, palette},
};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout, Rect,
    },
    style::{Color, Stylize},
    text::Line,
    widgets::{Block, Clear, Paragraph},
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
    let line = Line::from(clean_name(&label));
    if line.width() + 4 > area.width as usize {
        frame.render_widget(tr("confirmation.resize_or_cancel"), footer);
        return false;
    }
    let [_, popup, _] = Layout::vertical([Fill(1), Length(5), Fill(1)]).areas(area);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(vec![line])
            .centered()
            .block(Block::bordered().title(tr("confirmation.title")).yellow()),
        popup,
    );
    shortcuts.confirmation(
        frame,
        Rect::new(popup.x + 1, popup.y + 3, popup.width - 2, 1),
    );
    true
}

pub fn confirm_process(
    frame: &mut Frame<'_>,
    target: &ProcessRow,
    termination: &str,
    count: Option<usize>,
    shortcuts: &mut Shortcuts,
) {
    let area = frame.area().centered(Length(54), Length(7));
    let panel = if area.height >= 7 && area.width >= 26 {
        Block::bordered().border_style(Color::Yellow)
    } else {
        Block::default()
    }
    .bg(palette().panel)
    .white();
    let inner = panel.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(panel, area);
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
    frame.render_widget(Paragraph::new(lines).centered(), inner);
    shortcuts.confirmation(frame, Rect::new(inner.x, inner.y + 4, inner.width, 1));
}

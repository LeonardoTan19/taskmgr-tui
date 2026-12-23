use crate::{common::clean_name, i18n::tr, ui::Dialog};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout, Rect,
    },
    style::Stylize,
    text::Line,
    widgets::{Block, Clear, Paragraph},
};

/// Confirmation is only actionable when the entire target label fits.
pub fn confirm_change(
    frame: &mut Frame<'_>,
    shortcuts: &mut super::chrome::Shortcuts,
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

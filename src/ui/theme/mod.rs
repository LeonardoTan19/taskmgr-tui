mod palette;
pub use palette::{Palette, palette, select};

use ratatui::style::{Color, Style};

pub(super) const MUTED: Color = Color::Indexed(250);
pub(super) const SELECTION_MARKER: &str = "› ";

impl Palette {
    pub(super) fn focused(self) -> Style {
        Style::new().black().bg(self.accent).bold()
    }

    pub(super) fn selected_row(self) -> Style {
        Style::new().fg(self.accent).bg(self.selection).bold()
    }
}

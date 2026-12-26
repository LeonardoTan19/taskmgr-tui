mod palette;
pub use palette::{Palette, configure, palette};

use ratatui::style::{Color, Style};

pub(super) const MUTED: Color = Color::Indexed(250);
pub(super) const CONTENT: Color = Color::Rgb(41, 41, 41);
pub(super) const ROW_HOVER: Color = Color::Rgb(50, 50, 50);
pub(super) const ROW_SELECTED: Color = Color::Rgb(55, 55, 55);
pub(super) const TEXT: Color = Color::Rgb(244, 244, 244);
pub(super) const RULE: Color = Color::Rgb(76, 76, 76);
pub(super) const SELECTION_MARKER: &str = "› ";

impl Palette {
    /// A fixed scale keeps each process the same color when the list is filtered.
    pub(super) fn resource(self, percent: Option<f32>, selected: bool) -> Style {
        let Some(value) = percent.filter(|v| self.heatmap && v.is_finite()) else {
            return Style::new();
        };
        let level = [0.1, 0.5, 1., 2., 5., 10., 25., 50.].partition_point(|&limit| value >= limit);
        let intensity =
            [0, 15, 29, 43, 57, 71, 85, 100, 115][level] + if selected { 16 } else { 0 };
        let (r, g, b) = match self.accent {
            Color::LightYellow => (55 + intensity, 45 + intensity / 2, 26),
            Color::LightMagenta => (48 + intensity / 2, 32 + intensity / 3, 63 + intensity),
            _ => (19, 49 + intensity / 2, 69 + intensity),
        };
        Style::new().bg(Color::Rgb(r, g, b)).fg(TEXT)
    }

    pub(super) fn focused(self) -> Style {
        Style::new().black().bg(self.accent).bold()
    }

    pub(super) fn selected_row(self) -> Style {
        Style::new().fg(self.accent).bg(self.selection).bold()
    }
}

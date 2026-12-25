use ratatui::style::Color;
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Palette {
    pub accent: Color,
    pub secondary: Color,
    pub panel: Color,
    pub hover: Color,
    pub selection: Color,
    pub heatmap: bool,
}
const DEFAULT: Palette = Palette {
    accent: Color::Rgb(96, 205, 255),
    secondary: Color::Rgb(190, 166, 255),
    panel: Color::Rgb(32, 32, 32),
    hover: Color::Rgb(56, 56, 56),
    selection: Color::Rgb(64, 67, 71),
    heatmap: true,
};
thread_local! {static ACTIVE:Cell<Palette>=const{Cell::new(DEFAULT)};}
pub fn palette() -> Palette {
    ACTIVE.get()
}
pub fn configure(name: &str, heatmap: bool) {
    ACTIVE.set(match name {
        "amber" => Palette {
            accent: Color::LightYellow,
            secondary: Color::LightBlue,
            panel: Color::Indexed(235),
            hover: Color::Indexed(58),
            selection: Color::Indexed(94),
            heatmap,
        },
        "violet" => Palette {
            accent: Color::LightMagenta,
            secondary: Color::LightGreen,
            panel: Color::Indexed(53),
            hover: Color::Indexed(60),
            selection: Color::Indexed(54),
            heatmap,
        },
        _ => Palette { heatmap, ..DEFAULT },
    })
}

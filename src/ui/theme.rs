use ratatui::style::Color;
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Palette {
    pub accent: Color,
    pub secondary: Color,
    pub panel: Color,
    pub hover: Color,
    pub selection: Color,
}
const DEFAULT: Palette = Palette {
    accent: Color::LightCyan,
    secondary: Color::LightMagenta,
    panel: Color::Indexed(235),
    hover: Color::Indexed(23),
    selection: Color::Indexed(24),
};
thread_local! {static ACTIVE:Cell<Palette>=const{Cell::new(DEFAULT)};}
pub fn palette() -> Palette {
    ACTIVE.get()
}
pub fn select(name: &str) {
    ACTIVE.set(match name {
        "amber" => Palette {
            accent: Color::LightYellow,
            secondary: Color::LightBlue,
            panel: Color::Indexed(235),
            hover: Color::Indexed(58),
            selection: Color::Indexed(94),
        },
        "violet" => Palette {
            accent: Color::LightMagenta,
            secondary: Color::LightGreen,
            panel: Color::Indexed(53),
            hover: Color::Indexed(60),
            selection: Color::Indexed(54),
        },
        _ => DEFAULT,
    })
}

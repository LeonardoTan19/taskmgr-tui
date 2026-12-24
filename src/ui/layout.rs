use ratatui::layout::{
    Constraint::{Fill, Length},
    Layout, Rect,
};

/// Tab bar, page body, status and key hints.
pub(super) fn regions(area: Rect, status: bool) -> [Rect; 4] {
    Layout::vertical([Length(1), Fill(1), Length(u16::from(status)), Length(1)]).areas(area)
}

/// Rendering and pointer routing must agree when only the resize notice fits.
pub(super) fn fits(area: Rect, tab: super::Tab) -> bool {
    let (width, height) = match tab {
        super::Tab::Processes | super::Tab::Performance => (22, 5),
        _ => (26, 6),
    };
    area.width >= width && area.height >= height
}

use ratatui::layout::{
    Constraint::{Fill, Length},
    Layout, Rect,
};

/// Tab bar, page body, status and key hints.
pub(super) fn regions(area: Rect) -> [Rect; 4] {
    Layout::vertical([Length(1), Fill(1), Length(1), Length(1)]).areas(area)
}

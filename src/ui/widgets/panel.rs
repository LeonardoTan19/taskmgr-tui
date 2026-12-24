use ratatui::{
    Frame,
    layout::Rect,
    text::Span,
    widgets::{Block, Clear},
};

/// Clear both cells of a wide character when an overlay splits it.
pub fn overlay(frame: &mut Frame<'_>, area: Rect, block: Block<'_>) -> Rect {
    let screen = frame.area();
    let area = area.intersection(screen);
    if area.is_empty() {
        return area;
    }
    let buf = frame.buffer_mut();
    for y in area.top()..area.bottom() {
        if area.left() > screen.left() {
            let cell = &mut buf[(area.left() - 1, y)];
            if Span::raw(cell.symbol()).width() > 1 {
                cell.reset();
            }
        }
        if area.right() < screen.right()
            && Span::raw(buf[(area.right() - 1, y)].symbol()).width() > 1
        {
            buf[(area.right(), y)].reset();
        }
    }
    frame.render_widget(Clear, area);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

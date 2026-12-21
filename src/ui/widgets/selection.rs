use crate::ui::PageAction;

/// Preserve the viewport when possible and keep the selected row in bounds.
pub fn offset(previous: usize, cursor: usize, len: usize, height: usize) -> usize {
    previous
        .min(cursor)
        .max((cursor + 1).saturating_sub(height))
        .min(len.saturating_sub(height))
}

/// Keep the cursor when the selected item disappears. The first relative
/// movement reselects that row. Home and End always jump directly.
pub fn navigate(
    action: PageAction,
    cursor: usize,
    selected: bool,
    len: usize,
    height: usize,
) -> Option<usize> {
    let last = len.saturating_sub(1);
    let step = height.max(1);
    let index = match action {
        PageAction::Home => 0,
        PageAction::End => last,
        PageAction::Up => cursor.saturating_sub(usize::from(selected)),
        PageAction::Down => cursor.saturating_add(usize::from(selected)),
        PageAction::PageUp => cursor.saturating_sub(if selected { step } else { 0 }),
        PageAction::PageDown => cursor.saturating_add(if selected { step } else { 0 }),
        _ => return None,
    };
    Some(index.min(last))
}

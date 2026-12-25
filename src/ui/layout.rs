use ratatui::layout::{
    Constraint::{Fill, Length},
    Layout, Rect,
};

/// Tab bar, page body, status and key hints.
pub(super) fn regions(area: Rect, status: bool) -> [Rect; 4] {
    Layout::vertical([Length(1), Fill(1), Length(u16::from(status)), Length(1)]).areas(area)
}

/// The navigation and the content share one breakpoint for drawing and hit testing.
pub(super) fn navigation(screen: Rect) -> Option<Rect> {
    if screen.width < 80 || screen.height < 18 {
        return None;
    }
    let width = if screen.width >= 108 { 20 } else { 15 };
    Some(Rect::new(screen.x, screen.y + 2, width, screen.height - 2))
}

pub(super) fn page_regions(screen: Rect, status: bool) -> [Rect; 4] {
    let Some(nav) = navigation(screen) else {
        return regions(screen, status);
    };
    let content = Rect::new(nav.right(), nav.y, screen.width - nav.width, nav.height);
    let [title, body, status, footer] = Layout::vertical([
        Length(if screen.height >= 22 { 2 } else { 1 }),
        Fill(1),
        Length(u16::from(status)),
        Length(1),
    ])
    .areas(content);
    [title, body, status, footer]
}

/// Rendering and pointer routing must agree when only the resize notice fits.
pub(super) fn fits(area: Rect, tab: super::Tab) -> bool {
    let (width, height) = match tab {
        super::Tab::Processes | super::Tab::Performance => (22, 5),
        _ => (26, 6),
    };
    area.width >= width && area.height >= height
}

/// Keep 44 columns for details and grow the sidebar on wide terminals.
pub(super) fn sidebar(body: Rect) -> Option<[Rect; 2]> {
    let width = body
        .width
        .saturating_sub(44)
        .min((body.width / 4).clamp(24, 32));
    (width >= 18).then(|| Layout::horizontal([Length(width), Fill(1)]).areas(body))
}

#[test]
fn sidebar_preserves_detail_width_and_caps_growth() {
    for (width, expected) in [(61, None), (62, Some(18)), (68, Some(24)), (160, Some(32))] {
        let panes = sidebar(Rect::new(0, 1, width, 20));
        assert_eq!(panes.map(|[side, _]| side.width), expected);
        if let Some([side, detail]) = panes {
            assert!(detail.width >= 44);
            assert_eq!(side.right(), detail.left());
            assert_eq!(detail.right(), width);
        }
    }
}

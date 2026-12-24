//! Resolve controls in display order. Hover and left-click share the same target.
use super::{PageAction, Pages, Tab};
use crate::ui::{Control, widgets::chrome};
use crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind::*};
use ratatui::layout::Rect;

enum Target {
    Control(Control),
    Tab(Tab),
    Body,
}

impl Pages {
    fn target(&self, x: u16, y: u16) -> Option<(Rect, Target)> {
        if let Some(settings) = &self.settings {
            if let Some((area, button)) = settings.shortcuts.button(x, y) {
                return Some((area, Target::Control(button)));
            }
            return settings.body_at(x, y).map(|area| (area, Target::Body));
        }
        let input = self.current().input();
        if self.entered != Some(self.active) || (self.screen.is_empty() && !input.confirming) {
            return None;
        }
        if let Some(help) = &self.help {
            return help
                .target(x, y)
                .map(|(area, button)| (area, Target::Control(button)));
        }
        let modal = input.editing || input.confirming;
        if let Some((area, button)) = input.shortcuts.button(x, y) {
            return (modal != matches!(button, Control::Key(_)))
                .then_some((area, Target::Control(button)));
        }
        if modal {
            return None;
        }
        if y == self.screen.y {
            return chrome::tab_at(self.tabs_width, self.readonly, self.active, x)
                .map(|(tab, area)| (area, Target::Tab(tab)));
        }
        input.body(x, y).map(|area| (area, Target::Body))
    }

    pub(crate) fn shortcut(&self, event: MouseEvent) -> Option<Control> {
        if event.kind == Down(Left)
            && let Some((_, Target::Control(control))) = self.target(event.column, event.row)
        {
            return Some(control);
        }
        None
    }

    fn hover_target(&self) -> Option<Rect> {
        let (x, y) = self.pointer?;
        let (area, _) = self.target(x, y)?;
        (!area.is_empty()).then_some(area)
    }

    pub(crate) fn clear_hover(&mut self) {
        self.pointer = None;
    }

    pub(super) fn paint_hover(&mut self, frame: &mut ratatui::Frame<'_>) {
        use ratatui::style::{Color, Modifier};
        // Resolve again after layout or live data changes under a stationary pointer.
        self.hovered = self.hover_target();
        let Some(area) = self.hovered else {
            return;
        };
        let colors = crate::ui::theme::palette();
        let area = area.intersection(frame.area());
        let buffer = frame.buffer_mut();
        let monochrome = crossterm::style::Colored::ansi_color_disabled_memoized();
        for pos in area.positions() {
            let cell = &mut buffer[pos];
            if monochrome {
                // Avoid color escape sequences resetting reverse video under NO_COLOR.
                cell.fg = Color::Reset;
                cell.bg = Color::Reset;
                cell.modifier.insert(Modifier::REVERSED);
            } else if cell.bg == Color::Reset || cell.bg == colors.panel {
                cell.bg = colors.hover;
            } else {
                cell.modifier.insert(Modifier::UNDERLINED);
            }
        }
    }

    pub(crate) fn mouse(&mut self, event: MouseEvent) -> bool {
        if event.kind == Moved {
            self.pointer = Some((event.column, event.row));
            return self.hover_target() != self.hovered;
        }
        if !matches!(
            event.kind,
            Down(Left) | Up(Left) | Drag(Left) | ScrollUp | ScrollDown
        ) {
            return false;
        }
        if event.kind == Down(Left) {
            match self.target(event.column, event.row) {
                Some((_, Target::Tab(tab))) => {
                    let changed = self.active != tab;
                    self.switch_to(tab);
                    self.clear_hover();
                    return changed;
                }
                Some((_, Target::Body)) => {}
                _ => return false,
            }
        }
        let changed = if let Some(page) = &mut self.settings {
            page.mouse(event)
        } else if let Some(help) = &mut self.help {
            match event.kind {
                ScrollUp => help.navigate(PageAction::Up),
                ScrollDown => help.navigate(PageAction::Down),
                _ => return false,
            }
            true
        } else if self.screen.is_empty() || self.editing() || self.entered != Some(self.active) {
            false
        } else {
            self.current_mut().mouse(event)
        };
        if changed && matches!(event.kind, Down(Left) | Drag(Left)) {
            self.clear_hover();
        }
        changed
    }
}

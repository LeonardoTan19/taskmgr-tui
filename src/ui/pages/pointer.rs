//! Resolve controls in display order. Hover and left-click share the same target.
use super::{Domain, InputLayer, Pages, Tab, page::PageAction};
use crate::ui::{Control, theme, widgets::tabs};
use crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind, MouseEventKind::*};
use ratatui::layout::Rect;

enum Target {
    Control(Control),
    Tab(Domain),
    ToggleSidebar,
    Body,
}

impl Pages {
    fn target(&self, x: u16, y: u16, kind: MouseEventKind) -> Option<(Rect, Target)> {
        let layer = self.input_layer(self.confirming);
        if self.entered != Some(self.tab()) {
            return None;
        }
        let navigable = matches!(
            layer,
            InputLayer::Page | InputLayer::Settings(Some(crate::config::keys::Focus::Settings))
        );
        if navigable && self.tab_bar.contains((x, y).into()) {
            let (tab, area) = match kind {
                ScrollUp | ScrollDown => (self.tab().adjacent(kind == ScrollUp), self.tab_bar),
                _ => tabs::tab_at(self.tab_bar, self.readonly, self.tab().main_tab(), x, y)?,
            };
            let target = match tab.domain() {
                Some(domain) => Target::Tab(domain),
                None if self.settings.is_some() => return None,
                None => Target::Control(Control::Key(crate::config::keys::Binding::Settings)),
            };
            return Some((area, target));
        }
        if matches!(kind, ScrollUp | ScrollDown) {
            return None;
        }
        if navigable && self.tab_bar.height > 1 {
            let toggle = tabs::toggle_button(self.tab_bar);
            if toggle.contains((x, y).into()) {
                return Some((toggle, Target::ToggleSidebar));
            }
        }
        if !self.body_visible && !self.confirm_visible() {
            return None;
        }
        if let InputLayer::Settings(_) = layer {
            let settings = self.settings.as_ref()?;
            if let Some((area, button)) = settings.shortcuts.button(x, y) {
                return Some((area, Target::Control(button)));
            }
            return settings.body_at(x, y).map(|area| (area, Target::Body));
        }
        let input = self.current().input();
        if let InputLayer::Help(_) = layer {
            return self
                .help
                .as_ref()?
                .target(x, y)
                .map(|(area, button)| (area, Target::Control(button)));
        }
        let modal = matches!(layer, InputLayer::Filter | InputLayer::Confirmation);
        if let Some((area, button)) = input.shortcuts.button(x, y) {
            return (modal != matches!(button, Control::Key(_)))
                .then_some((area, Target::Control(button)));
        }
        if modal {
            return None;
        }
        input.body(x, y).map(|area| (area, Target::Body))
    }

    pub(crate) fn shortcut(&self, event: MouseEvent) -> Option<Control> {
        if !matches!(event.kind, Down(Left) | ScrollUp | ScrollDown) {
            return None;
        }
        match self.target(event.column, event.row, event.kind) {
            Some((_, Target::Control(control))) => return Some(control),
            None if event.kind == Down(Left) => {}
            _ => return None,
        }
        // Submit on blur without activating the item under the pointer.
        let area = match self.input_layer(self.confirming) {
            InputLayer::Filter if self.body_visible => self.current().input().shortcuts.editor_area,
            InputLayer::Settings(_) if self.body_visible => {
                self.settings.as_ref()?.shortcuts.editor_area
            }
            _ => return None,
        };
        (!area.is_empty() && !area.contains((event.column, event.row).into()))
            .then_some(Control::Accept)
    }

    fn hover_target(&self) -> Option<(Rect, Target)> {
        let (x, y) = self.pointer?;
        self.target(x, y, Moved)
            .filter(|(area, _)| !area.is_empty())
    }

    pub(crate) fn clear_hover(&mut self) {
        self.pointer = None;
    }

    pub(super) fn paint_hover(&mut self, frame: &mut ratatui::Frame<'_>) {
        use ratatui::style::{Color, Modifier};
        // Resolve again after layout or live data changes under a stationary pointer.
        let target = self.hover_target();
        self.hovered = target.as_ref().map(|(area, _)| *area);
        let Some((area, target)) = target else {
            return;
        };
        let performance_item = self.tab() == Tab::Performance && matches!(target, Target::Body);
        let table_row = area.width > 1
            && matches!(target, Target::Body)
            && self.settings.is_none()
            && self
                .current()
                .input()
                .header_row
                .is_some_and(|y| area.y > y);
        let colors = theme::palette();
        let area = area.intersection(frame.area());
        let monochrome = crossterm::style::Colored::ansi_color_disabled_memoized();
        if table_row && !monochrome {
            crate::ui::widgets::data_table::highlight_row(frame, area);
            return;
        }
        let buffer = frame.buffer_mut();
        for pos in area.positions() {
            let cell = &mut buffer[pos];
            if monochrome {
                // Avoid color escape sequences resetting reverse video under NO_COLOR.
                cell.fg = Color::Reset;
                cell.bg = Color::Reset;
                cell.modifier.insert(Modifier::REVERSED);
            } else if cell.bg == Color::Reset
                || cell.bg == colors.panel
                || cell.bg == crate::ui::theme::CONTENT
            {
                cell.bg = colors.hover;
            } else if !performance_item {
                cell.modifier.insert(Modifier::UNDERLINED);
            }
        }
    }

    pub(crate) fn mouse(&mut self, event: MouseEvent) -> bool {
        if event.kind == Moved {
            self.pointer = Some((event.column, event.row));
            return self.hover_target().map(|(area, _)| area) != self.hovered;
        }
        if !matches!(
            event.kind,
            Down(Left) | Up(Left) | Drag(Left) | ScrollUp | ScrollDown
        ) {
            return false;
        }
        if matches!(event.kind, Down(Left) | ScrollUp | ScrollDown) {
            match self.target(event.column, event.row, event.kind) {
                Some((_, Target::ToggleSidebar)) => {
                    self.sidebar_collapsed = !self.sidebar_collapsed;
                    return true;
                }
                Some((_, Target::Tab(tab))) => {
                    return self.switch_to(tab);
                }
                None if event.kind != Down(Left) => {}
                Some((_, Target::Body)) => {}
                _ => return false,
            }
        }
        let changed = match self.input_layer(self.confirming) {
            InputLayer::Settings(_) => {
                self.body_visible && self.settings.as_mut().is_some_and(|page| page.mouse(event))
            }
            InputLayer::Help(_) => {
                let action = match event.kind {
                    ScrollUp => PageAction::Up,
                    ScrollDown => PageAction::Down,
                    _ => return false,
                };
                if let Some(help) = &mut self.help {
                    help.navigate(action);
                }
                true
            }
            InputLayer::Filter | InputLayer::Confirmation => false,
            InputLayer::Page if self.entered != Some(self.tab()) => false,
            InputLayer::Page => self.body_visible && self.current_mut().mouse(event),
        };
        if changed && matches!(event.kind, Down(Left) | Drag(Left)) {
            self.clear_hover();
        }
        changed
    }
}

use super::Pages;
use crate::{
    config::keys::Binding as B,
    i18n::tr,
    ui::{
        Control, PageAction,
        theme::{self, palette},
        widgets::selection,
    },
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Stylize,
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
};

#[derive(Default)]
pub(crate) struct Help {
    selected: usize,
    offset: usize,
    body: Rect,
    area: Rect,
    entries: Vec<(B, &'static str)>,
}

impl Pages {
    pub(crate) fn toggle_help(&mut self) {
        self.help = self.help.is_none().then(Help::default);
    }
}

impl Help {
    pub(crate) fn selected(&self) -> Option<Control> {
        self.entries
            .get(self.selected)
            .map(|&(key, _)| Control::Key(key))
    }

    pub(crate) fn navigate(&mut self, action: PageAction) {
        if let Some(index) = selection::navigate(
            action,
            self.selected,
            true,
            self.entries.len(),
            self.body.height.into(),
        ) {
            self.selected = index;
        }
    }

    pub(super) fn target(&self, x: u16, y: u16) -> Option<(Rect, Control)> {
        if !self.area.contains((x, y).into()) || y == self.area.bottom() - 1 {
            return Some((Rect::default(), Control::Key(B::Help)));
        }
        if !self.body.contains((x, y).into()) {
            return None;
        }
        self.entries
            .get(self.offset + usize::from(y - self.body.y))
            .map(|&(key, _)| {
                (
                    Rect::new(self.body.x, y, self.body.width, 1),
                    Control::Key(key),
                )
            })
    }

    pub(super) fn draw(&mut self, frame: &mut Frame<'_>, menu: &[(B, &'static str)]) {
        let previous = self.selected();
        self.entries.clear();
        for &(key, label) in menu {
            let pair = match key {
                B::Up => Some((
                    tr("settings.fields.keybindings.list.up"),
                    tr("settings.fields.keybindings.list.down"),
                )),
                B::PageUp => Some((
                    tr("settings.fields.keybindings.list.page_up"),
                    tr("settings.fields.keybindings.list.page_down"),
                )),
                B::Left => Some((
                    tr("settings.fields.keybindings.performance.left"),
                    tr("settings.fields.keybindings.performance.right"),
                )),
                B::ColumnLeft => Some((
                    tr("settings.fields.keybindings.processes.left"),
                    tr("settings.fields.keybindings.processes.right"),
                )),
                B::SectionLeft => Some((
                    tr("settings.fields.keybindings.inspector.previous"),
                    tr("settings.fields.keybindings.inspector.next"),
                )),
                _ => None,
            };
            if let Some((a, b)) = pair {
                self.entries.extend([(key, a), (key.paired().unwrap(), b)]);
            } else {
                self.entries.push((key, label));
            }
        }
        self.selected = self
            .entries
            .iter()
            .position(|&(key, _)| Some(Control::Key(key)) == previous)
            .unwrap_or(0);
        let screen = frame.area();
        // Keep process names on the left and resource columns on the right.
        let process_list = menu.iter().any(|&(key, _)| key == B::Tree);
        let width = if process_list {
            screen.width.saturating_sub(50)
        } else {
            screen.width / 2
        }
        .clamp(30, 38)
        .min(screen.width);
        let mut left = (screen.width - width) / 2;
        if process_list {
            // Leave room for CPU, memory and user on an 80-column terminal.
            left = left.min((screen.width - width).saturating_sub(36).max(12));
        }
        let height = (screen.height - 2).min(self.entries.len() as u16 + 2);
        let area = Rect::new(
            screen.x + left,
            screen.y + (screen.height - height) / 2,
            width,
            height,
        );
        self.area = area;
        // Clear both cells of a wide character when a border divides it.
        // A leading cell left outside the popup would hide the border.
        let buf = frame.buffer_mut();
        let footer = Rect::new(screen.x, screen.bottom() - 1, screen.width, 1);
        buf.set_style(footer, ratatui::style::Style::new().dim());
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
        let block = Block::bordered()
            .title(format!(
                " {}  {}/{} ",
                tr("actions.help"),
                self.selected + 1,
                self.entries.len()
            ))
            .title_bottom(format!(" ↑↓  Enter  Esc {} ", tr("actions.back")))
            .bg(palette().panel);
        self.body = block.inner(area);
        frame.render_widget(block, area);
        self.offset = selection::offset(
            self.offset,
            self.selected,
            self.entries.len(),
            self.body.height.into(),
        );
        for (i, &(key, label)) in self
            .entries
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(self.body.height.into())
        {
            let column = 13.min(usize::from(self.body.width) / 2);
            let mut keys = key.labels();
            if Span::raw(&keys).width() >= column && self.body.width < 36 {
                keys = key.label();
            }
            let padding = column.saturating_sub(Span::raw(&keys).width()).max(1);
            let selected = i == self.selected;
            let color = if matches!(key, B::Kill | B::KillTree) {
                ratatui::style::Color::LightRed
            } else {
                palette().accent
            };
            let line = Line::from(vec![
                Span::raw(if selected {
                    theme::SELECTION_MARKER
                } else {
                    "  "
                }),
                keys.fg(color).bold(),
                Span::raw(" ".repeat(padding)),
                label.into(),
            ]);
            let row = Rect::new(
                self.body.x,
                self.body.y + (i - self.offset) as u16,
                self.body.width,
                1,
            );
            let item = Paragraph::new(line);
            frame.render_widget(
                if selected {
                    item.bg(palette().selection)
                } else {
                    item
                },
                row,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn popup_preserves_live_background_and_clears_split_wide_characters() {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut help = Help::default();
        let entries = [(B::Filter, "Filter"), (B::Quit, "Quit")];
        for value in ["10%", "25%"] {
            terminal
                .draw(|frame| {
                    frame.render_widget("process", Rect::new(1, 11, 7, 1));
                    frame.render_widget(value, Rect::new(70, 11, 3, 1));
                    frame.render_widget("中", Rect::new(20, 11, 2, 1));
                    frame.render_widget("文", Rect::new(58, 11, 2, 1));
                    help.draw(frame, &entries);
                })
                .unwrap();
            let buf = terminal.backend().buffer();
            assert_eq!(buf[(1, 11)].symbol(), "p");
            assert_eq!(buf[(70, 11)].symbol(), &value[..1]);
            assert_eq!(buf[(20, 11)].symbol(), " ");
            assert_eq!(buf[(21, 11)].symbol(), "│");
            assert_eq!(buf[(58, 11)].symbol(), "│");
            assert_eq!(buf[(59, 11)].symbol(), " ");
            assert_eq!(
                help.target(1, 11).map(|(_, c)| c),
                Some(Control::Key(B::Help))
            );
            assert_eq!(
                help.target(25, 11).map(|(_, c)| c),
                Some(Control::Key(B::Filter))
            );
        }
    }
}

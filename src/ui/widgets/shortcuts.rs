use crate::config::keys::Binding as B;
use crate::i18n::tr;
use crate::ui::theme::palette;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Key(B),
    Select(crate::ui::Tab),
    Suggestion(usize),
    Accept,
    Cancel,
}

#[derive(Default)]
pub struct Shortcuts {
    buttons: Vec<(Rect, Control)>,
    pub menu: Vec<(B, &'static str)>,
    pub editor_area: Rect,
    more: Rect,
    page: usize,
}

impl Shortcuts {
    pub fn advance(&mut self, event: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton, MouseEventKind};
        if event.kind == MouseEventKind::Down(MouseButton::Left)
            && self.more.contains((event.column, event.row).into())
        {
            self.page += 1;
            return true;
        }
        false
    }

    pub(super) fn suggestion(&mut self, area: Rect, index: usize) {
        self.buttons.push((area, Control::Suggestion(index)));
    }

    pub fn add(&mut self, area: Rect, binding: B) {
        self.buttons.push((area, Control::Key(binding)));
    }

    #[cfg(test)]
    pub fn at(&self, x: u16, y: u16) -> Option<Control> {
        self.button(x, y).map(|(_, key)| key)
    }

    pub fn button(&self, x: u16, y: u16) -> Option<(Rect, Control)> {
        self.buttons
            .iter()
            .copied()
            .find(|(area, _)| area.contains((x, y).into()))
    }

    pub fn more_at(&self, x: u16, y: u16) -> Option<Rect> {
        self.more.contains((x, y).into()).then_some(self.more)
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        actions: &[(B, &'static str)],
        ctx: &crate::ui::PageCtx<'_>,
        toolbar: Option<Rect>,
    ) {
        self.menu.clear();
        if ctx.recording.is_some() {
            self.menu.push((B::Record, tr("actions.stop")));
        }
        self.menu
            .extend(actions.iter().copied().filter(|&(key, label)| {
                !label.is_empty() && !(ctx.recording.is_some() && key == B::RecordProcess)
            }));
        let local_count = self.menu.len();
        let header = actions.iter().any(|(key, _)| *key == B::Sort);
        if !header {
            self.menu.push((B::Up, tr("actions.select")));
            if !self.menu.iter().any(|(key, _)| *key == B::PageUp) {
                self.menu.push((B::PageUp, tr("actions.page")));
            }
        }
        self.menu.extend(
            [
                B::Home,
                B::End,
                B::NextTab,
                B::PrevTab,
                B::HistoryBack,
                B::HistoryForward,
            ]
            .map(|key| (key, key.description())),
        );
        self.menu.extend([
            (B::Settings, tr("settings.title")),
            (B::Refresh, tr("actions.refresh")),
            (B::Reload, tr("actions.reload")),
        ]);
        if ctx.recording.is_none() {
            self.menu.push((B::Record, tr("actions.record")));
        }
        self.menu.push((B::Quit, tr("actions.quit")));
        let buttons = toolbar
            .map(|title| self.toolbar_actions(frame, title))
            .unwrap_or_default();
        let mut footer = vec![];
        let mut remaining = usize::from(area.width);
        let mut tail = vec![];
        for item in [
            hint(B::Help, tr("actions.help")),
            hint(B::Quit, tr("actions.quit")),
        ] {
            if size(&item) <= remaining {
                remaining -= size(&item);
                tail.push(item);
            }
        }
        let desktop = crate::ui::layout::desktop(frame.area());
        for &(key, label) in &self.menu[..local_count] {
            if (desktop && key == B::Filter)
                || buttons
                    .iter()
                    .any(|(_, control)| *control == Control::Key(key))
                || matches!(
                    key,
                    B::PageUp | B::RecordProcess | B::KillTree | B::ShowNetwork | B::FoldAll
                )
            {
                continue;
            }
            let item = hint(key, label);
            if size(&item) <= remaining {
                remaining -= size(&item);
                footer.push(item);
            }
        }
        self.render(frame, area, &footer, &tail);
        self.buttons.extend(buttons);
    }

    pub fn render(&mut self, frame: &mut Frame<'_>, area: Rect, actions: &[Hint], tail: &[Hint]) {
        self.editor_area = Rect::default();
        self.buttons.clear();
        let mut line = Line::default();
        let width = area.width as usize;
        let total = actions.iter().chain(tail).map(size).sum::<usize>();
        let more = total > width && width >= 5;
        let limit = if more { width - 4 } else { width };
        let items = actions.iter().chain(tail);
        self.more = Rect::default();
        // Keep the page switch in the same cells on every page, including the last.
        let mut pages = vec![Vec::new()];
        let mut used = 0;
        for item in items {
            let len = size(item);
            if len > limit {
                continue;
            }
            if used + len > limit {
                pages.push(Vec::new());
                used = 0;
            }
            pages.last_mut().unwrap().push(item);
            used += len;
        }
        self.page %= pages.len();
        if pages.len() > 1 {
            self.more = Rect::new(area.right() - 4, area.y, 4, area.height);
            frame.render_widget(" »» ".black().bg(palette().accent), self.more);
        }
        for &hint @ (key, label, binding) in &pages[self.page] {
            if tail.first() == Some(hint) {
                line.push_span(" ".repeat(width.saturating_sub(total)));
            }
            let mut rect = Rect::new(
                area.x + line.width() as u16 + 1,
                area.y,
                (size(hint) - 1) as u16,
                area.height.min(1),
            );
            if let Control::Key(first) = *binding
                && let Some(second) = first.paired()
            {
                let split = Span::raw(first.label()).width() as u16;
                self.buttons.push((
                    Rect {
                        width: split,
                        ..rect
                    },
                    *binding,
                ));
                rect.x += split;
                rect.width -= split;
                self.buttons.push((rect, Control::Key(second)));
            } else {
                self.buttons.push((rect, *binding));
            }
            line.push_span(" ");
            let color = if matches!(binding, Control::Key(B::Kill | B::KillTree)) {
                Color::LightRed
            } else {
                palette().accent
            };
            line.push_span(Span::raw(key.clone()).fg(color).bold());
            line.push_span(format!(" {label}"));
        }
        let area = Rect {
            width: limit as u16,
            ..area
        };
        frame.render_widget(Paragraph::new(line).bg(palette().panel).gray(), area);
    }
}

fn size((key, label, _): &Hint) -> usize {
    Span::raw(key.as_str()).width() + Span::raw(*label).width() + 2
}

pub type Hint = (String, &'static str, Control);

pub fn hint(binding: B, label: &'static str) -> Hint {
    let key = binding.hint_label();
    (key, label, Control::Key(binding))
}

impl Shortcuts {
    pub fn confirmation(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let yes = Span::raw(tr("confirmation.accept"));
        let no = Span::raw(tr("confirmation.cancel"));
        let width = yes.width() + 3 + no.width();
        self.editor_area = Rect::default();
        self.buttons.clear();
        self.more = Rect::default();
        self.page = 0;
        if width > usize::from(area.width) || area.is_empty() {
            return;
        }
        let x = area.x + (area.width - width as u16) / 2;
        let left = Rect::new(x, area.y, yes.width() as u16, 1);
        let right = Rect::new(left.right() + 3, area.y, no.width() as u16, 1);
        self.buttons
            .extend([(left, Control::Accept), (right, Control::Cancel)]);
        frame.render_widget(yes.fg(palette().accent).bold(), left);
        frame.render_widget(no.fg(palette().accent).bold(), right);
    }

    pub fn editor<R: crate::query::field::Searchable>(
        &mut self,
        frame: &mut Frame<'_>,
        status: Rect,
        keys: Rect,
        filter: &super::filter::FilterState<R>,
        input: &super::editor::TextInput,
    ) {
        if !status.is_empty() {
            let prefix = msg!("filter.edit", input = "");
            let width = usize::from(status.width).saturating_sub(Span::raw(&prefix).width());
            let mut line = Line::from(prefix);
            line.spans
                .extend(filter.render_input(input, width, frame.area()).spans);
            frame.render_widget(
                Paragraph::new(line)
                    .bg(palette().panel)
                    .fg(palette().accent),
                status,
            );
        }
        let actions = [
            ("Enter".into(), tr("actions.apply"), Control::Accept),
            ("Esc".into(), tr("actions.cancel"), Control::Cancel),
        ];
        let hint = filter.completion_hint(frame.area()).filter(|hint| {
            actions.iter().map(size).sum::<usize>() + size(hint) <= usize::from(keys.width)
        });
        self.render(frame, keys, &actions, hint.as_slice());
    }

    /// Only expose actions offered by the current page for the displayed target.
    fn toolbar_actions(&self, frame: &mut Frame<'_>, title: Rect) -> Vec<(Rect, Control)> {
        let mut buttons = Vec::new();
        let mut end = title.right() - 1;
        for (key, label) in [
            (B::Kill, "settings.fields.keybindings.processes.kill"),
            (B::Inspect, "actions.detail"),
            (B::Refresh, "actions.refresh"),
        ] {
            if !self.menu.iter().any(|(k, _)| *k == key) {
                continue;
            }
            let label = tr(label);
            let line = Line::from(vec![
                Span::raw(format!(" {} ", key.label())).fg(palette().accent),
                Span::raw(format!("{label} ")),
            ]);
            let width = line.width() as u16;
            if end.saturating_sub(title.x + 32) < width {
                continue;
            }
            let rect = Rect::new(end - width, title.y, width, 1);
            frame.render_widget(line, rect);
            buttons.push((rect, Control::Key(key)));
            end = rect.x - 1;
        }
        buttons
    }
}

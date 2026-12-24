use crate::config::keys::Binding as B;
use crate::i18n::tr;
use crate::ui::Tab;
use crate::ui::theme::palette;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};

fn read_badge(width: usize, readonly: bool) -> Option<&'static str> {
    readonly.then_some(if width < 24 {
        tr("app.readonly_badge").trim()
    } else {
        tr("app.readonly_badge")
    })
}

fn tab_labels(width: usize, readonly: bool, active: Tab) -> [Span<'static>; Tab::ORDER.len()] {
    let badge = read_badge(width, readonly);
    let labels = Tab::ORDER.map(Tab::labels);
    let badge_width = badge.map_or(0, |badge| Span::raw(badge).width());
    let needed = labels
        .iter()
        .map(|(full, _)| Span::raw(*full).width() + 1)
        .sum::<usize>()
        + badge_width;
    let compact = labels
        .iter()
        .map(|(_, short)| Span::raw(*short).width() + 1)
        .sum::<usize>()
        + badge_width
        > width;
    std::array::from_fn(|index| {
        let tab = Tab::ORDER[index];
        let (full, short) = labels[index];
        if compact && tab != active {
            return Span::raw("");
        }
        let label = if width < needed {
            format!(" {short}")
        } else if width < needed + labels.len() {
            format!(" {full}")
        } else {
            format!(" {full} ")
        };
        Span::raw(label)
    })
}

pub fn tab_at(width: u16, readonly: bool, active: Tab, column: u16) -> Option<(Tab, Rect)> {
    let mut end = 0;
    Tab::ORDER
        .into_iter()
        .zip(tab_labels(width.into(), readonly, active))
        .find_map(|(tab, span)| {
            let start = end;
            end = (end + span.width()).min(usize::from(width));
            (usize::from(column) < end)
                .then_some((tab, Rect::new(start as u16, 0, (end - start) as u16, 1)))
        })
}

pub fn tabs_width(width: u16, ctx: &crate::ui::PageCtx<'_>) -> u16 {
    width.saturating_sub(Span::raw(record_badge(width, ctx)).width() as u16)
}

fn record_badge<'a>(width: u16, ctx: &crate::ui::PageCtx<'a>) -> &'a str {
    match ctx.recording {
        Some(_) if width < 26 => "● REC",
        Some(text) => text,
        None => "",
    }
}

pub fn tabs(
    frame: &mut Frame<'_>,
    area: Rect,
    active: Tab,
    ctx: &crate::ui::PageCtx<'_>,
    info: String,
) {
    let mut line = Line::default();
    let readonly = ctx.readonly;
    let recording = record_badge(area.width, ctx);
    let width = usize::from(tabs_width(area.width, ctx));
    let badge = read_badge(width, readonly);
    let badge_width = badge.map_or(0, |badge| Span::raw(badge).width());
    for (tab, span) in Tab::ORDER
        .into_iter()
        .zip(tab_labels(width, readonly, active))
    {
        line.push_span(if tab == active {
            span.black().bg(palette().accent).bold()
        } else {
            span.gray()
        });
    }
    let free = width.saturating_sub(line.width() + badge_width);
    let info = Span::raw(info);
    let padding = if info.width() < free {
        let pad = free - info.width();
        line.push_span(info);
        pad
    } else {
        free
    };
    line.push_span(" ".repeat(padding));
    line.push_span(recording.red().bold());
    if let Some(badge) = badge {
        line.push_span(Span::raw(badge).black().bg(Color::Yellow).bold());
    }
    frame.render_widget(Paragraph::new(line).bg(palette().panel), area);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Key(B),
    Accept,
    Cancel,
}

#[derive(Default)]
pub struct Shortcuts {
    buttons: Vec<(Rect, Control)>,
    pub menu: Vec<(B, &'static str)>,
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
        self.menu.extend([
            (B::Home, tr("settings.fields.keybindings.list.home")),
            (B::End, tr("settings.fields.keybindings.list.end")),
            (
                B::NextTab,
                tr("settings.fields.keybindings.global.next_tab"),
            ),
            (
                B::PrevTab,
                tr("settings.fields.keybindings.global.prev_tab"),
            ),
            (B::Settings, tr("settings.title")),
            (B::Refresh, tr("actions.refresh")),
            (B::Reload, tr("actions.reload")),
            (B::Language, tr("actions.language")),
        ]);
        if ctx.recording.is_none() {
            self.menu.push((B::Record, tr("actions.record")));
        }
        self.menu.push((B::Quit, tr("actions.quit")));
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
        for &(key, label) in &self.menu[..local_count] {
            if matches!(
                key,
                B::PageUp
                    | B::RecordProcess
                    | B::KillTree
                    | B::ShowNetwork
                    | B::FoldAll
                    | B::Detail
            ) {
                continue;
            }
            let item = hint(key, label);
            if size(&item) <= remaining {
                remaining -= size(&item);
                footer.push(item);
            }
        }
        self.render(frame, area, &footer, &tail);
    }

    pub fn render(&mut self, frame: &mut Frame<'_>, area: Rect, actions: &[Hint], tail: &[Hint]) {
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

    pub fn editor(&mut self, frame: &mut Frame<'_>, status: Rect, keys: Rect, input: &str) {
        frame.render_widget(
            Paragraph::new(msg!("filter.edit", input = input))
                .bg(palette().panel)
                .fg(palette().accent),
            status,
        );
        self.render(
            frame,
            keys,
            &[
                ("Enter".into(), tr("actions.apply"), Control::Accept),
                ("Esc".into(), tr("actions.cancel"), Control::Cancel),
            ],
            &[],
        );
    }
}

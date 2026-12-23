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
        tr("tab.read").trim()
    } else {
        tr("tab.read")
    })
}

fn tab_labels(width: usize, readonly: bool) -> [Span<'static>; Tab::ORDER.len()] {
    let badge = read_badge(width, readonly);
    let labels = Tab::ORDER.map(|tab| match tab {
        Tab::Processes => (tr("tab.processes"), tr("tab.proc")),
        Tab::Performance => (tr("tab.performance"), tr("tab.perf")),
        Tab::Services => (tr("tab.services"), tr("tab.svc")),
        Tab::Startup => (tr("tab.startup"), tr("tab.boot")),
        Tab::Network => (tr("tab.network"), tr("tab.net")),
        Tab::Sessions => (tr("tab.sessions"), tr("tab.login")),
    });
    let badge_width = badge.map_or(0, |badge| Span::raw(badge).width());
    let needed = labels
        .iter()
        .map(|(full, _)| Span::raw(*full).width() + 1)
        .sum::<usize>()
        + badge_width;
    labels.map(|(full, short)| {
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

pub fn tab_at(width: u16, readonly: bool, column: u16) -> Option<Tab> {
    let mut end = 0;
    Tab::ORDER
        .into_iter()
        .zip(tab_labels(width.into(), readonly))
        .find_map(|(tab, span)| {
            end += span.width();
            (usize::from(column) < end).then_some(tab)
        })
}

pub fn tabs(frame: &mut Frame<'_>, area: Rect, active: Tab, readonly: bool, info: String) {
    let mut line = Line::default();
    let width = area.width as usize;
    let badge = read_badge(width, readonly);
    let badge_width = badge.map_or(0, |badge| Span::raw(badge).width());
    for (tab, span) in Tab::ORDER.into_iter().zip(tab_labels(width, readonly)) {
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

    pub fn at(&self, x: u16, y: u16) -> Option<Control> {
        self.buttons
            .iter()
            .find(|(area, _)| area.contains((x, y).into()))
            .map(|(_, key)| *key)
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        actions: &[(B, &'static str)],
        navigation: bool,
    ) {
        let actions: Vec<_> = actions
            .iter()
            .map(|&(binding, label)| hint(binding, label))
            .collect();
        self.render(frame, area, &actions, navigation);
    }

    pub fn render(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        actions: &[Hint],
        navigation: bool,
    ) {
        self.buttons.clear();
        let mut line = Line::default();
        let common = [
            hint(B::NextTab, tr("key.tabs")),
            hint(B::Settings, tr("settings.title")),
            hint(B::Up, tr("key.select")),
            hint(B::Refresh, tr("key.refresh")),
            hint(B::Quit, tr("key.quit")),
            hint(B::Record, tr("key.record")),
            hint(B::Reload, tr("key.reload")),
            hint(B::Language, tr("key.language")),
        ];
        let width = area.width as usize;
        let size = |(key, label, _): &Hint| {
            Span::raw(key.as_str()).width() + Span::raw(*label).width() + 2
        };
        let common = if navigation { &common[..] } else { &[] };
        let total = actions
            .iter()
            .chain(common)
            .filter(|(_, label, _)| !label.is_empty())
            .map(size)
            .sum::<usize>();
        let more = total > width && width >= 5;
        let limit = if more { width - 4 } else { width };
        // Keep common navigation on the first page alongside local actions.
        let split = if more && navigation {
            actions.len().min(2)
        } else {
            actions.len()
        };
        let items = actions[..split]
            .iter()
            .chain(common)
            .chain(&actions[split..])
            .filter(|(_, label, _)| !label.is_empty());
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
            let mut rect = Rect::new(
                area.x + line.width() as u16 + 1,
                area.y,
                (size(hint) - 1) as u16,
                area.height.min(1),
            );
            if let Control::Key(first) = *binding
                && let Some(second) = paired(first)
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
            line.push_span(Span::raw(key.clone()).fg(palette().accent).bold());
            line.push_span(format!(" {label}"));
        }
        let area = Rect {
            width: limit as u16,
            ..area
        };
        frame.render_widget(Paragraph::new(line).bg(palette().panel).gray(), area);
    }
}

pub type Hint = (String, &'static str, Control);

fn paired(binding: B) -> Option<B> {
    use B::*;
    Some(match binding {
        Up => Down,
        Left => Right,
        ColumnLeft => ColumnRight,
        PageUp => PageDown,
        PrevCategory => NextCategory,
        PrevOption => NextOption,
        _ => return None,
    })
}

pub fn hint(binding: B, label: &'static str) -> Hint {
    let key = paired(binding).map_or_else(|| binding.label(), |other| binding.pair(other));
    (key, label, Control::Key(binding))
}

impl Shortcuts {
    pub fn confirmation(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let yes = Span::raw(tr("dialog.yes"));
        let no = Span::raw(tr("dialog.no"));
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
                ("Enter".into(), tr("key.apply"), Control::Accept),
                ("Esc".into(), tr("key.cancel"), Control::Cancel),
            ],
            false,
        );
    }
}

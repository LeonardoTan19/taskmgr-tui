//! Shared table navigation. Column identity is independent of its position on screen.
use super::{chrome::Shortcuts, scroll::ScrollArea};
use crate::{
    config::keys::Binding as B,
    i18n::tr,
    ui::{PageAction, PageCtx, theme::palette},
};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    style::{Style, Stylize},
    text::Line,
    widgets::{Cell, HighlightSpacing, Row, Table, TableState},
};

#[derive(Clone, Copy)]
pub struct Order<K> {
    pub key: K,
    pub descending: bool,
}

#[derive(Clone, Copy)]
pub struct Heading<K> {
    pub key: K,
    pub title: &'static str,
    pub width: Constraint,
    pub numeric: bool,
    pub descending: bool,
}

pub enum TableEvent {
    Sort,
    Select { index: usize, column: Option<u16> },
    Focus,
}

pub struct DataTable<K> {
    offset: usize,
    height: usize,
    pub scroll: ScrollArea,
    pub columns: Vec<(Rect, Heading<K>)>,
    pub focused: Option<usize>,
    pub order: Option<Order<K>>,
}

impl<K> Default for DataTable<K> {
    fn default() -> Self {
        Self {
            offset: 0,
            height: 0,
            scroll: Default::default(),
            columns: vec![],
            focused: None,
            order: None,
        }
    }
}

impl<K: Copy + Eq> DataTable<K> {
    pub fn viewport(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        len: usize,
        cursor: usize,
        selected: bool,
    ) -> (Rect, std::ops::Range<usize>, Option<usize>) {
        self.height = usize::from(area.height.saturating_sub(1));
        self.offset = if self.focused.is_some() || len == 0 {
            0
        } else {
            super::selection::offset(self.offset, cursor, len, self.height)
        };
        let range = self.offset..(self.offset + self.height).min(len);
        let row = (selected && self.focused.is_none() && range.contains(&cursor))
            .then(|| cursor - self.offset);
        self.scroll.draw_table(frame, area, len, self.offset);
        (ScrollArea::table(area, len), range, row)
    }

    pub fn draw<'a>(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        headings: impl Iterator<Item = Heading<K>> + Clone,
        rows: impl Iterator<Item = Row<'a>>,
        selected: Option<usize>,
    ) {
        // Match ratatui's fixed selection marker and column spacing.
        let [_, body] =
            Layout::horizontal([Constraint::Length(2), Constraint::Fill(1)]).areas(area);
        let cells = Layout::horizontal(headings.clone().map(|c| c.width))
            .flex(Flex::Start)
            .spacing(1)
            .split(body);
        let previous = self
            .focused
            .and_then(|i| self.columns.get(i))
            .map(|(_, c)| c.key);
        self.columns.clear();
        self.columns.extend(
            cells
                .iter()
                .zip(headings)
                .map(|(r, c)| (Rect::new(r.x, r.y, r.width, 1), c)),
        );
        if let Some(i) = self.focused {
            self.focused = self
                .columns
                .iter()
                .position(|(_, c)| Some(c.key) == previous)
                .or_else(|| self.columns.len().checked_sub(1).map(|last| last.min(i)));
        }
        let header = Row::new(self.columns.iter().enumerate().map(|(i, (rect, c))| {
            let mut line = Line::from(c.title);
            if let Some(order) = self.order.filter(|o| o.key == c.key) {
                let arrow = if order.descending { "↓" } else { "↑" };
                if line.width() < usize::from(rect.width) {
                    line.push_span(arrow);
                } else {
                    line = Line::from(vec![arrow.into(), c.title.into()]);
                }
            }
            if c.numeric {
                line = line.right_aligned();
            }
            let cell = Cell::from(line);
            if self.focused == Some(i) {
                cell.bg(palette().accent).black().bold()
            } else {
                cell
            }
        }))
        .bold()
        .bg(palette().panel);
        let table = Table::new(rows, self.columns.iter().map(|(_, c)| c.width))
            .header(header)
            .highlight_spacing(HighlightSpacing::Always)
            .highlight_symbol("› ")
            .row_highlight_style(
                Style::new()
                    .fg(palette().accent)
                    .bg(palette().selection)
                    .bold(),
            );
        frame.render_stateful_widget(
            table,
            area,
            &mut TableState::default().with_selected(selected),
        );
    }

    fn next(&self, i: usize) -> Order<K> {
        let c = self.columns[i].1;
        let descending = self
            .order
            .filter(|o| o.key == c.key)
            .map_or(c.descending, |o| !o.descending);
        Order {
            key: c.key,
            descending,
        }
    }

    pub fn hint(&self) -> Option<String> {
        let i = self.focused?;
        let order = if self.next(i).descending {
            "table.sort.descending"
        } else {
            "table.sort.ascending"
        };
        Some(msg!(
            "table.sort.hint",
            column = self.columns[i].1.title,
            order = tr(order)
        ))
    }

    pub fn mouse(&mut self, event: MouseEvent, current: usize) -> Option<TableEvent> {
        if event.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some((i, _)) = super::input::region(&self.columns, event.column, event.row)
        {
            self.focused = None;
            self.order = Some(self.next(i));
            return Some(TableEvent::Sort);
        }
        let hit = self.scroll.hit(event, current)?;
        self.focused = None;
        self.offset = hit.offset;
        Some(TableEvent::Select {
            index: hit.index,
            column: hit.clicked.then_some(event.column),
        })
    }

    pub fn handle(
        &mut self,
        action: PageAction,
        cursor: usize,
        selected: bool,
        len: usize,
    ) -> Option<TableEvent> {
        use PageAction::*;
        if let Some(i) = self.focused {
            match action {
                ColumnLeft => self.focused = Some(i.saturating_sub(1)),
                ColumnRight => self.focused = Some((i + 1).min(self.columns.len() - 1)),
                Sort => {
                    self.order = Some(self.next(i));
                    return Some(TableEvent::Sort);
                }
                Header => self.focused = None,
                Down | Home | End => {
                    self.focused = None;
                    let index = if action == End {
                        len.saturating_sub(1)
                    } else {
                        0
                    };
                    return Some(TableEvent::Select {
                        index,
                        column: None,
                    });
                }
                Filter(_) => {
                    self.focused = None;
                    return None;
                }
                _ => {}
            }
            return Some(TableEvent::Focus);
        }
        if !self.columns.is_empty()
            && (action == Header || (action == Up && cursor == 0 && selected))
        {
            self.focused = Some(if action == Up {
                0
            } else {
                self.columns
                    .iter()
                    .position(|(_, c)| self.order.is_some_and(|o| o.key == c.key))
                    .unwrap_or(0)
            });
            return Some(TableEvent::Focus);
        }
        super::selection::navigate(action, cursor, selected, len, self.height).map(|index| {
            TableEvent::Select {
                index,
                column: None,
            }
        })
    }
}

pub fn header_actions(
    shortcuts: &mut Shortcuts,
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &PageCtx<'_>,
) {
    shortcuts.draw(
        frame,
        area,
        &[
            (B::Sort, tr("table.sort.toggle")),
            (B::ColumnLeft, tr("table.sort.column")),
            (B::Down, tr("table.sort.first_row")),
            (B::Clear, tr("actions.back")),
        ],
        ctx,
    );
}
impl<K> Order<K> {
    pub fn compare<T: PartialOrd>(&self, a: Option<T>, b: Option<T>) -> std::cmp::Ordering {
        crate::query::field::order(a, b, self.descending)
    }
}

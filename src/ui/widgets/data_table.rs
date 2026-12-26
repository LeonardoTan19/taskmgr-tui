//! Shared table navigation. Column identity is independent of its position on screen.
use super::scroll::ScrollArea;
use crate::{
    i18n::tr,
    ui::{
        PageAction,
        theme::{self, palette},
    },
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

/// Keep numbers clear of the next column and scrollbar without clipping wide values.
pub fn number(mut line: Line<'_>, width: u16) -> Line<'_> {
    if line.width() < usize::from(width) {
        line.push_span(" ");
    }
    line.right_aligned()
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

const MARKER_WIDTH: u16 = 2;

impl<K> super::input::Regions for DataTable<K> {
    fn at(&self, x: u16, y: u16) -> Option<Rect> {
        // A separator occupies a full terminal cell. Include both bordering
        // cells in the highlight, but keep sorting tied to the label bounds.
        for (i, (rect, _)) in self.columns.iter().enumerate() {
            let left = if i == 0 {
                rect.x.saturating_sub(MARKER_WIDTH)
            } else {
                self.columns[i - 1].0.right()
            };
            let right = self
                .columns
                .get(i + 1)
                .map_or(rect.right(), |(next, _)| next.x);
            let area = Rect::new(left, rect.y, right - left, rect.height);
            if !rect.is_empty() && area.contains((x, y).into()) {
                return Some(area);
            }
        }
        None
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
        rows: impl ExactSizeIterator<Item = Row<'a>>,
        selected: Option<usize>,
    ) {
        // Keep the right border clear of cell text and the scrollbar.
        let bounds = area;
        let area = Rect {
            width: bounds.width.saturating_sub(1),
            ..bounds
        };
        // Match ratatui's fixed selection marker and column spacing.
        let [_, body] =
            Layout::horizontal([Constraint::Length(MARKER_WIDTH), Constraint::Fill(1)]).areas(area);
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
                line = number(line, rect.width);
            }
            let cell = Cell::from(line);
            if self.focused == Some(i) {
                cell.style(palette().focused())
            } else if self.order.is_some_and(|order| order.key == c.key) {
                cell.fg(palette().accent)
            } else {
                cell.fg(theme::MUTED)
            }
        }))
        .style(
            Style::new()
                .bold()
                .underlined()
                .underline_color(theme::RULE),
        );
        // Apply selection before rendering cells so colored resource cells survive it.
        let line_count = 1 + rows.len();
        let rows = rows.enumerate().map(|(i, row)| {
            if selected == Some(i) {
                row.bg(theme::ROW_SELECTED).fg(theme::TEXT)
            } else {
                row
            }
        });
        let table = Table::new(rows, self.columns.iter().map(|(_, c)| c.width))
            .header(header)
            .highlight_spacing(HighlightSpacing::Always)
            .highlight_symbol("│ ".fg(palette().accent));
        frame.render_stateful_widget(
            table,
            area,
            &mut TableState::default().with_selected(selected),
        );
        self.draw_separators(frame, area, line_count);
        let buffer = frame.buffer_mut();
        let right = bounds.right() - 1;
        buffer[(right, bounds.y)].set_style(Style::new().underlined().underline_color(theme::RULE));
        if let Some(index) = selected {
            let y = bounds.y + 1 + index as u16;
            let accent = palette().accent;
            let edge = Style::new().underlined().underline_color(accent);
            // The first row already shares a rule with the table heading.
            if index > 0 {
                buffer.set_style(Rect::new(bounds.x, y - 1, bounds.width, 1), edge);
            }
            buffer.set_style(Rect::new(bounds.x, y, bounds.width, 1), edge);
            buffer[(right, y)]
                .set_symbol("│")
                .set_fg(accent)
                .set_bg(theme::ROW_SELECTED);
        }
    }

    fn draw_separators(&self, frame: &mut Frame<'_>, area: Rect, line_count: usize) {
        // Use the table's existing gaps, preserving row backgrounds and header underlines.
        let buffer = frame.buffer_mut();
        for pair in self.columns.windows(2) {
            let left = pair[0].0;
            let right = pair[1].0;
            if left.is_empty() || right.is_empty() || left.right() >= right.x {
                continue;
            }
            for y in (area.top()..area.bottom()).take(line_count) {
                let x = left.right();
                let base = buffer[(x, y)].bg;
                let left_bg = buffer[(x - 1, y)].bg;
                let right_bg = buffer[(right.x, y)].bg;
                // Adjacent heatmap cells share the divider. Prefer the left
                // cell when both have their own background.
                let bg = if left_bg != base { left_bg } else { right_bg };
                buffer[(x, y)]
                    .set_symbol("│")
                    .set_fg(theme::RULE)
                    .set_bg(bg);
            }
        }
    }

    /// Draw above the regular header, using its final widths after scrollbar layout.
    pub fn draw_summary(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        value: impl Fn(K) -> Option<Line<'static>>,
    ) {
        for (i, (rect, column)) in self.columns.iter_mut().enumerate() {
            // The entire column heading is one target, even without a total.
            let cell = Rect::new(rect.x, area.y, rect.width, 1);
            *rect = rect.union(cell);
            if let Some(mut line) = value(column.key) {
                if column.numeric {
                    if self.order.is_some_and(|order| order.key == column.key) {
                        line = line.fg(palette().accent);
                    }
                    line = number(line, cell.width);
                }
                frame.render_widget(line, cell);
            }
            if self.focused == Some(i) {
                frame.buffer_mut().set_style(cell, palette().focused());
            }
        }
        self.draw_separators(frame, area, 1);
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

impl<K> Order<K> {
    pub fn compare<T: PartialOrd>(&self, a: Option<T>, b: Option<T>) -> std::cmp::Ordering {
        crate::query::field::order(a, b, self.descending)
    }
}

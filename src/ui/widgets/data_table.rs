use crate::ui::theme::palette;
use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Color, Style, Stylize},
    widgets::{Row, Table, TableState},
};
use std::borrow::Cow;

pub struct Column<R> {
    title: &'static str,
    width: Constraint,
    cell: fn(&R, Constraint) -> Cow<'_, str>,
}

impl<R> Column<R> {
    pub fn new(
        title: &'static str,
        width: Constraint,
        cell: fn(&R, Constraint) -> Cow<'_, str>,
    ) -> Self {
        Self { title, width, cell }
    }
}

pub fn draw<'a, R: 'a>(
    frame: &mut Frame<'_>,
    body: Rect,
    columns: &[Column<R>],
    rows: impl Iterator<Item = &'a R>,
    state: &mut TableState,
) {
    let header = Row::new(columns.iter().map(|c| c.title));
    let widths = columns.iter().map(|c| c.width);
    let lines = rows.map(|row| Row::new(columns.iter().map(|c| (c.cell)(row, c.width))));
    let table = Table::new(lines, widths)
        .header(header.bold().bg(palette().panel))
        .highlight_symbol("› ")
        .row_highlight_style(Style::new().bg(palette().accent).fg(Color::Black));
    frame.render_stateful_widget(table, body, state);
}

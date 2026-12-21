use crate::{common::clean_name, core::Entry, ui::theme::palette};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length, Percentage},
        Rect,
    },
    style::{Color, Style, Stylize},
    widgets::{Row, Table, TableState},
};

pub fn draw<'a>(
    frame: &mut Frame<'_>,
    body: Rect,
    columns: [&str; 3],
    status_width: u16,
    rows: impl Iterator<Item = &'a Entry>,
    state: &mut TableState,
) {
    let lines = rows.map(|r| {
        Row::new([
            clean_name(&r.name),
            clean_name(r.status.label()),
            match r.status.native_service() {
                Some(native) => {
                    format!("{}  [{}]", clean_name(&r.detail), clean_name(native)).into()
                }
                None => clean_name(&r.detail),
            },
        ])
    });
    let widths = if body.width < 54 {
        [Fill(1), Length(12), Length(0)]
    } else {
        [Percentage(37), Length(status_width), Fill(1)]
    };
    let table = Table::new(lines, widths)
        .header(Row::new(columns).bold().bg(palette().panel))
        .highlight_symbol("› ")
        .row_highlight_style(Style::new().bg(palette().accent).fg(Color::Black));
    frame.render_stateful_widget(table, body, state);
}

use crate::common::{bytes, clean_name, local_time};
use crate::config::keys::Binding as B;
use crate::i18n::tr;
use crate::query::field::{Unit, Value};
use crate::ui::{
    Tab, layout,
    widgets::{chrome, status_bar},
};

use crate::ui::theme::palette;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Flex, Layout, Rect,
    },
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Row, Table, TableState},
};

use super::{
    ProcessPage,
    tree::{COLUMNS, Sort},
};
use crate::config::ProcessMode;
use crate::{collect::SampleState, core::ProcessRow, ui::PageCtx};

const MUTED: Color = Color::Indexed(250);

impl ProcessPage {
    pub fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        self.confirm_visible = false;
        let area = frame.area();
        if !layout::fits(area, Tab::Processes) {
            frame.render_widget(tr("app.terminal_too_small"), area);
            return;
        }
        if let Some(page) = &mut self.inspector {
            page.draw(frame, ctx, &mut self.shortcuts);
            return;
        }
        let detail_height = if self.detail && area.height >= 8 {
            3
        } else {
            0
        };
        let warning = status_bar::health(&ctx.snapshot.processes).filter(|status| {
            !self.visible.is_empty() || !matches!(status, status_bar::Status::Loading)
        });
        let current = self.selected(ctx.snapshot);
        let filtered = !self.view.filter.is_empty();
        let show_status = warning.is_some()
            || ctx.message.is_some()
            || filtered
            || self.view.filter.draft.is_some()
            || self.header.is_some()
            || self.on_group()
            || (current.is_none() && !self.visible.is_empty());
        let [title, body, status, keys] = layout::regions(area, show_status);
        let [outer, detail] = Layout::vertical([Fill(1), Length(detail_height)]).areas(body);
        let rows = ctx
            .snapshot
            .processes
            .data
            .as_deref()
            .map_or(&[][..], Vec::as_slice);
        let table = crate::ui::widgets::scroll::ScrollArea::table(outer, self.visible.len());
        self.table = table;
        self.last_column = COLUMNS.partition_point(|c| c.min_width <= table.width) - 1;
        self.header = self.header.map(|i| i.min(self.last_column));
        let (start, selected) = self.viewport(self.visible.len(), usize::from(table.height - 1));
        let position = selected.map_or(0, |index| start + index + 1);
        chrome::tabs(
            frame,
            title,
            Tab::Processes,
            ctx,
            format!(
                "  {}{position}/{}  {}",
                if self.applications() {
                    tr("processes.apps")
                } else if self.view.mode == ProcessMode::Tree {
                    tr("processes.tree")
                } else {
                    ""
                },
                self.visible.len(),
                if COLUMNS[..=self.last_column]
                    .iter()
                    .any(|column| column.field == self.view.sort)
                {
                    String::new()
                } else {
                    self.view.sort_label()
                }
            ),
        );
        let visible = self
            .visible
            .iter()
            .skip(start)
            .take(usize::from(table.height - 1))
            .map(|v| {
                let row = v.display(rows);
                let indent = indent(table, v.depth);
                (
                    row,
                    v.group.as_deref(),
                    format!(
                        "{}{}{}",
                        " ".repeat(indent),
                        v.marker,
                        clean_name(&row.name)
                    ),
                )
            });
        draw_table(frame, table, visible, selected, self);
        self.scroll
            .draw_table(frame, outer, self.visible.len(), start);
        if detail_height > 0
            && let Some(r) = self.selected(ctx.snapshot)
        {
            let mut lines = vec![
                Line::from(format!(
                    " PID {}  {} {}  {}",
                    r.key.pid,
                    tr("table.columns.user"),
                    clean_name(r.user.as_deref().unwrap_or("—")),
                    clean_name(&r.name)
                )),
                Line::from(msg!(
                    "processes.started",
                    parent = r.parent.map_or_else(|| "—".into(), |p| p.to_string()),
                    start = local_time(r.key.start_time).unwrap_or_else(|| "—".into())
                )),
                Line::from(msg!(
                    "processes.detail",
                    bytes = r.memory_bytes,
                    cpu = r
                        .cpu_percent
                        .map_or_else(|| "—".into(), |v| format!("{v:.2}%"))
                )),
            ];
            if ctx.readonly || r.target().is_none() {
                lines[2].push_span(
                    Span::from(format!("  {}", tr("processes.view_only"))).fg(palette().secondary),
                );
            }
            frame.render_widget(Paragraph::new(lines).fg(palette().accent), detail);
        }
        if self.visible.is_empty() {
            let text = match ctx.snapshot.processes.state {
                SampleState::Pending => tr("processes.loading"),
                SampleState::Ready if !rows.is_empty() => tr("processes.no_match"),
                SampleState::Ready => tr("processes.empty"),
                _ => tr("processes.no_data"),
            };
            let center = Rect::new(table.x, table.y + table.height / 2, table.width, 1);
            frame.render_widget(Line::from(text).centered().fg(MUTED), center);
        }

        if let Some(input) = &self.view.filter.draft {
            self.shortcuts.editor(frame, status, keys, input);
            return;
        }
        status_bar::draw(frame, status, ctx.message, warning, || {
            if let Some(index) = self.header {
                let column = COLUMNS[index].field;
                let reversed = self.view.sort == column && !self.view.reversed;
                let order = if column.descending(reversed) {
                    "table.sort.descending"
                } else {
                    "table.sort.ascending"
                };
                return msg!(
                    "processes.sort_hint",
                    column = (COLUMNS[index].label)(),
                    order = tr(order)
                );
            }
            if filtered {
                let mut text = status_bar::filter(self.view.filter.text(), self.matches);
                if self.view.mode == ProcessMode::Tree {
                    let state = tr(if self.view.descendants {
                        "processes.filter.descendants_on"
                    } else {
                        "processes.filter.descendants_off"
                    });
                    text.push_str("  ");
                    text.push_str(&msg!("processes.filter.descendants", state = state));
                }
                return text;
            }
            if self.on_group() {
                return tr("processes.group_memory_hint").into();
            }
            msg!("processes.reselect_hint", keys = B::Up.hint_label())
        });
        if let Some(crate::ui::Dialog::Process(target, count)) = ctx.confirm {
            if count.is_some() && area.width < 36 {
                frame.render_widget(tr("confirmation.resize_or_cancel"), keys);
                return;
            }
            confirm(frame, target, ctx.termination, count, &mut self.shortcuts);
            self.confirm_visible = true;
            return;
        }
        if self.header.is_some() {
            self.shortcuts.draw(
                frame,
                keys,
                &[
                    (B::Sort, tr("processes.actions.sort")),
                    (B::ColumnLeft, tr("processes.actions.column")),
                    (B::Down, tr("processes.actions.first_row")),
                    (B::Clear, tr("actions.back")),
                ],
                ctx,
            );
        } else {
            let mut hints = vec![];
            if self.returning {
                hints.push((B::Clear, tr("actions.back")));
            } else if filtered {
                hints.push((B::Clear, tr("actions.clear")));
            }
            hints.push((B::Filter, tr("actions.filter")));
            if current.is_some() {
                hints.push((B::Inspect, tr("inspector.title")));
            }
            if filtered && self.view.mode == ProcessMode::Tree {
                hints.push((B::Descendants, tr("processes.actions.descendants")));
            }
            if !filtered
                && let Some(index) = selected
                && matches!(self.visible[start + index].marker, "▸ " | "▾ ")
            {
                hints.push((B::Fold, tr("actions.toggle")));
            }
            hints.push((
                B::Tree,
                tr(if self.view.mode == ProcessMode::Tree && cfg!(windows) {
                    "processes.actions.apps"
                } else if self.view.mode != ProcessMode::List {
                    "processes.actions.list"
                } else {
                    "processes.actions.tree"
                }),
            ));
            hints.push((B::Header, tr("processes.actions.header")));
            if !filtered && self.view.mode != ProcessMode::List {
                hints.push((B::FoldAll, tr("actions.fold_all")));
            }
            if let Some(row) = current {
                hints.push((B::Detail, tr("processes.actions.quick_view")));
                if !row.exited {
                    hints.push((B::ShowNetwork, tr("processes.actions.network")));
                    hints.push((B::RecordProcess, tr("processes.actions.record_process")));
                    if !ctx.readonly
                        && row.target().is_some()
                        && ctx.snapshot.processes.state == SampleState::Ready
                    {
                        hints.push((B::Kill, tr("processes.actions.kill")));
                        hints.push((B::KillTree, tr("processes.actions.kill_tree")));
                    }
                }
            }
            self.shortcuts.draw(frame, keys, &hints, ctx);
        }
    }
}

pub(super) fn indent(table: Rect, depth: usize) -> usize {
    (depth * 2).min(usize::from(table.width.saturating_sub(40)).max(6) / 2)
}

pub(super) fn column_at(table: Rect, last: usize, x: u16) -> Option<usize> {
    // Account for the two cells reserved for the selection symbol.
    let [_, columns] = Layout::horizontal([Length(2), Fill(1)]).areas(table);
    Layout::horizontal(COLUMNS[..=last].iter().map(|c| c.width))
        .flex(Flex::Start)
        .spacing(1)
        .split(columns)
        .iter()
        .position(|area| x >= area.x && x < area.right())
}

fn draw_table<'a>(
    frame: &mut Frame<'_>,
    area: Rect,
    rows: impl Iterator<Item = (&'a ProcessRow, Option<&'a super::apps::Summary>, String)>,
    selected: Option<usize>,
    page: &ProcessPage,
) {
    let labels = COLUMNS[..=page.last_column]
        .iter()
        .enumerate()
        .map(|(i, column)| {
            let text = if column.field == page.view.sort {
                page.view.sort_label()
            } else {
                (column.label)().to_string()
            };
            let line = if column.field.unit() == Unit::Text {
                Line::from(text)
            } else {
                Line::from(text).right_aligned()
            };
            let cell = ratatui::widgets::Cell::from(line);
            if page.header == Some(i) {
                cell.bg(palette().accent).black().bold()
            } else {
                cell
            }
        });
    let body = rows.map(|(row, group, mut name)| {
        if let Some(g) = group {
            name.push_str(&format!(" ({})", g.count));
        }
        let mut cells = vec![Line::from(name)];
        for column in &COLUMNS[1..=page.last_column] {
            let value = column.field.value(row).map(|value| match value {
                Value::Text(s) => clean_name(&s).into_owned(),
                Value::Identifier(_) if group.is_some() => String::new(),
                Value::Identifier(id) => id.to_string(),
                Value::Percent(v) => format!("{v:.1}%"),
                Value::Bytes(v) => bytes(v),
            });
            let mut text = value.unwrap_or_else(|| "—".into());
            if column.field == Sort::Cpu && group.is_some_and(|g| g.partial) {
                text.insert(0, '~');
            }
            let line = Line::from(text);
            cells.push(if column.field.unit() == Unit::Text {
                line
            } else {
                line.right_aligned()
            });
        }
        Row::new(cells)
    });
    let table = Table::new(body, COLUMNS[..=page.last_column].iter().map(|c| c.width))
        .header(Row::new(labels).fg(MUTED).bg(Color::Indexed(238)).bold())
        .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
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

fn confirm(
    frame: &mut Frame<'_>,
    target: &ProcessRow,
    termination: &str,
    count: Option<usize>,
    shortcuts: &mut chrome::Shortcuts,
) {
    let area = frame.area().centered(Length(54), Length(7));
    let panel = if area.height >= 7 && area.width >= 26 {
        Block::bordered().border_style(Color::Yellow)
    } else {
        Block::default()
    }
    .bg(palette().panel)
    .white();
    let inner = panel.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(panel, area);
    let lines = vec![
        Line::from(if count.is_some() {
            msg!("processes.confirmation.tree", termination = termination)
        } else {
            msg!("processes.confirmation.process", termination = termination)
        })
        .yellow()
        .bold(),
        Line::from(clean_name(&target.name)).bold(),
        Line::from(match count {
            Some(n) => msg!(
                "processes.confirmation.tree_summary",
                pid = target.key.pid,
                n = n
            ),
            None => format!("PID {}", target.key.pid),
        }),
        Line::from(tr("processes.confirmation.unsaved_warning")).fg(MUTED),
    ];
    frame.render_widget(Paragraph::new(lines).centered(), inner);
    shortcuts.confirmation(frame, Rect::new(inner.x, inner.y + 4, inner.width, 1));
}

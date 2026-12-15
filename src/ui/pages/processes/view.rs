use super::super::{Tab, chrome};
use crate::common::{clean_name, local_time};
use crate::config::keys::Binding as B;
use crate::i18n::tr;

use crate::ui::theme::palette;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout, Rect,
    },
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Row, Table, TableState},
};

use super::{ProcessPage, tree::Sort};
use crate::{
    collect::{SampleState, Snapshot},
    core::ProcessRow,
    ui::PageCtx,
};

const MUTED: Color = Color::Indexed(250);

impl ProcessPage {
    pub fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        self.confirm_visible = false;
        let area = frame.area();
        if area.width < 22 || area.height < 5 {
            frame.render_widget(tr("dialog.small"), area);
            return;
        }
        let detail_height = if self.detail && area.height >= 8 {
            3
        } else {
            0
        };
        let [title, table, detail, status, keys] = Layout::vertical([
            Length(1),
            Fill(1),
            Length(detail_height),
            Length(1),
            Length(1),
        ])
        .areas(area);
        let rows = ctx
            .snapshot
            .processes
            .data
            .as_deref()
            .map_or(&[][..], Vec::as_slice);
        self.last_column = match table.width {
            0..32 => 1,
            32..46 => 2,
            46..64 => 3,
            _ => 4,
        };
        self.header = self.header.map(|i| i.min(self.last_column));
        let (start, selected) = self.viewport(self.visible.len(), usize::from(table.height - 1));
        let position = selected.map_or(0, |index| start + index + 1);
        chrome::tabs(
            frame,
            title,
            Tab::Processes,
            ctx.readonly,
            format!(
                "  {}{position}/{}  {}",
                if self.view.tree {
                    tr("process.tree")
                } else {
                    ""
                },
                self.visible.len(),
                self.view.sort_label()
            ),
        );
        let visible = self
            .visible
            .iter()
            .skip(start)
            .take(usize::from(table.height - 1))
            .map(|v| {
                let row = &rows[v.index];
                let indent =
                    (v.depth * 2).min(usize::from(table.width.saturating_sub(40)).max(6) / 2);
                (
                    row,
                    format!(
                        "{}{}{}",
                        " ".repeat(indent),
                        v.marker,
                        clean_name(&row.name)
                    ),
                )
            });
        draw_table(frame, table, visible, selected, self);
        if detail_height > 0
            && let Some(r) = self.selected(ctx.snapshot)
        {
            let mut lines = vec![
                Line::from(format!(
                    " PID {}  {} {}  {}",
                    r.key.pid,
                    tr("column.user"),
                    clean_name(r.user.as_deref().unwrap_or("—")),
                    clean_name(&r.name)
                )),
                Line::from(msg!(
                    "process.started",
                    parent = r.parent.map_or_else(|| "—".into(), |p| p.to_string()),
                    start = local_time(r.key.start_time).unwrap_or_else(|| "—".into())
                )),
                Line::from(msg!(
                    "process.detail",
                    bytes = r.memory_bytes,
                    cpu = r
                        .cpu_percent
                        .map_or_else(|| "—".into(), |v| format!("{v:.2}%"))
                )),
            ];
            if ctx.readonly || r.target.is_none() {
                lines[2].push_span(
                    Span::from(format!("  {}", tr("process.view"))).fg(palette().secondary),
                );
            }
            frame.render_widget(Paragraph::new(lines).fg(palette().accent), detail);
        }
        if self.visible.is_empty() {
            let text = match ctx.snapshot.processes.state {
                SampleState::Pending => tr("process.loading"),
                SampleState::Ready if !rows.is_empty() => tr("process.no_match"),
                SampleState::Ready => tr("process.empty"),
                _ => tr("process.no_data"),
            };
            let center = Rect::new(table.x, table.y + table.height / 2, table.width, 1);
            frame.render_widget(Line::from(text).centered().fg(MUTED), center);
        }

        if let Some(input) = &self.editing {
            chrome::editor(frame, status, keys, input);
            return;
        }
        let (status_text, color) = match ctx.message {
            None if self.header.is_some() => {
                let column = Sort::COLUMNS[self.header.unwrap_or(0)];
                let reversed = self.view.sort == column && !self.view.reversed;
                let order = if column.descending(reversed) {
                    "sort.descending"
                } else {
                    "sort.ascending"
                };
                (
                    msg!(
                        "process.sort_hint",
                        column = column.name(),
                        order = tr(order)
                    ),
                    MUTED,
                )
            }
            None if !self.view.tree
                && !self.view.filter.is_empty()
                && ctx.snapshot.processes.state == SampleState::Ready =>
            {
                (
                    msg!(
                        "filter.active",
                        clear = B::Clear.label(),
                        filter = self.view.filter
                    ),
                    palette().accent,
                )
            }
            None if !self.view.filter.is_empty()
                && ctx.snapshot.processes.state == SampleState::Ready =>
            {
                (
                    msg!(
                        "filter.descendants",
                        clear = B::Clear.label(),
                        key = B::Descendants.label(),
                        state = if self.view.descendants {
                            tr("process.on")
                        } else {
                            tr("process.off")
                        },
                        filter = self.view.filter
                    ),
                    palette().accent,
                )
            }
            Some(message) => (message.to_owned(), Color::Yellow),
            None if ctx.snapshot.processes.state == SampleState::Ready && !rows.is_empty() => {
                match self.selected(ctx.snapshot) {
                    None => (msg!("process.select", keys = B::Up.pair(B::Down)), MUTED),
                    Some(row) => (process_status(row), MUTED),
                }
            }
            None => health(ctx.snapshot),
        };
        frame.render_widget(
            Paragraph::new(status_text).bg(palette().panel).fg(color),
            status,
        );
        if let Some(crate::ui::Dialog::Process(target, count)) = ctx.confirm {
            if count.is_some() && area.width < 36 {
                frame.render_widget(tr("dialog.resize"), keys);
                return;
            }
            confirm(frame, target, ctx.termination, count);
            self.confirm_visible = true;
            return;
        }
        if self.header.is_some() {
            chrome::hints(
                frame,
                keys,
                &[
                    (B::Sort.label(), tr("key.sort")),
                    (B::ColumnLeft.pair(B::ColumnRight), tr("key.column")),
                    (B::Down.label(), tr("key.first")),
                    (B::Clear.label(), tr("key.back")),
                ],
                false,
            );
        } else {
            chrome::hints(
                frame,
                keys,
                &[
                    (B::Filter.label(), tr("key.filter")),
                    (
                        B::Tree.label(),
                        tr(if self.view.tree {
                            "key.list"
                        } else {
                            "key.tree"
                        }),
                    ),
                    (
                        B::Fold.label(),
                        if self.view.tree && self.view.filter.is_empty() {
                            tr("key.toggle")
                        } else {
                            ""
                        },
                    ),
                    (B::RecordProcess.label(), tr("key.record_process")),
                    (B::Header.label(), tr("key.header")),
                    (B::Detail.label(), tr("key.detail")),
                    (
                        B::Kill.label(),
                        if ctx.readonly { "" } else { tr("key.kill") },
                    ),
                    (
                        B::KillTree.label(),
                        if ctx.readonly { "" } else { tr("key.family") },
                    ),
                ],
                true,
            );
        }
    }
}

fn health(snapshot: &Snapshot) -> (String, Color) {
    let error = match snapshot.processes.state {
        SampleState::Pending => return (tr("health.first").into(), MUTED),
        SampleState::Ready => return (String::new(), MUTED),
        SampleState::Failed(error) => error.to_string(),
        SampleState::Stopped => tr("health.stopped").into(),
    };
    let age = snapshot
        .processes
        .sampled_instant
        .map(|t| msg!("health.age", seconds = t.elapsed().as_secs()));
    (
        format!(" {error}{}", age.unwrap_or_default()),
        Color::LightRed,
    )
}

fn process_status(row: &ProcessRow) -> String {
    msg!(
        "process.status",
        name = clean_name(&row.name),
        pid = row.key.pid,
        cpu = row
            .cpu_percent
            .map_or_else(|| "—".into(), |v| format!("{v:.1}%")),
        memory = memory(row.memory_bytes)
    )
}

fn draw_table<'a>(
    frame: &mut Frame<'_>,
    area: Rect,
    rows: impl Iterator<Item = (&'a ProcessRow, String)>,
    selected: Option<usize>,
    page: &ProcessPage,
) {
    let widths = [Fill(1), Length(10), Length(7), Length(11), Length(16)];
    let labels = Sort::COLUMNS[..=page.last_column]
        .iter()
        .enumerate()
        .map(|(i, &column)| {
            let text = if column == page.view.sort {
                page.view.sort_label()
            } else {
                column.name().to_string()
            };
            let line = if matches!(column, Sort::Name | Sort::User) {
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
    let body = rows.map(|(row, name)| {
        let mut cells = vec![
            Line::from(name),
            Line::from(row.key.pid.to_string()).right_aligned(),
        ];
        if page.last_column >= 2 {
            let cpu = row
                .cpu_percent
                .map_or_else(|| "—".into(), |cpu| format!("{cpu:.1}%"));
            cells.push(Line::from(cpu).right_aligned());
        }
        if page.last_column >= 3 {
            cells.push(Line::from(memory(row.memory_bytes)).right_aligned());
        }
        if page.last_column >= 4 {
            cells.push(Line::from(clean_name(row.user.as_deref().unwrap_or("—"))));
        }
        Row::new(cells)
    });
    let table = Table::new(body, &widths[..=page.last_column])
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

fn memory(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if value < 1024. {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    unreachable!("all u64 byte counts fit into EiB")
}

fn confirm(frame: &mut Frame<'_>, target: &ProcessRow, termination: &str, count: Option<usize>) {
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
            msg!("dialog.tree", termination = termination)
        } else {
            msg!("dialog.process", termination = termination)
        })
        .yellow()
        .bold(),
        Line::from(clean_name(&target.name)).bold(),
        Line::from(match count {
            Some(n) => msg!("dialog.root", pid = target.key.pid, n = n),
            None => format!("PID {}", target.key.pid),
        }),
        Line::from(tr("dialog.loss")).fg(MUTED),
        Line::from(tr("dialog.keys")).fg(palette().accent).bold(),
    ];
    frame.render_widget(Paragraph::new(lines).centered(), inner);
}

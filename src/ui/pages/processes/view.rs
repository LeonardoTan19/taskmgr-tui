use crate::common::{bytes, clean_name, local_time};
use crate::config::keys::Binding as B;
use crate::i18n::tr;
use crate::query::field::{Unit, Value};
use crate::ui::{
    Tab, layout,
    widgets::{modal, scroll::ScrollArea, status_bar, tabs},
};

use crate::ui::theme::{MUTED, palette};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout, Rect,
    },
    style::Stylize,
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row},
};

use super::{
    ProcessPage,
    tree::{COLUMNS, Sort},
};
use crate::config::ProcessMode;
use crate::{
    collect::{SampleState, Snapshot},
    core::ProcessRow,
    ui::PageCtx,
};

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
        let desktop = layout::navigation(area).is_some();
        let show_status = if self.view.filter.draft.is_some() {
            !desktop
        } else {
            warning.is_some()
                || ctx.message.is_some()
                || filtered
                || self.table_input.focused.is_some()
                || self.on_group()
                || (current.is_none() && !self.visible.is_empty())
        };
        let [title, body, status, keys] = layout::page_regions(area, show_status);
        let [outer, detail] = Layout::vertical([Fill(1), Length(detail_height)]).areas(body);
        let rows = ctx
            .snapshot
            .processes
            .data
            .as_deref()
            .map_or(&[][..], Vec::as_slice);
        // Keep both totals together and leave at least four rows for processes.
        let candidate = Rect::new(
            outer.x,
            outer.y + 1,
            outer.width,
            outer.height.saturating_sub(1),
        );
        let width = ScrollArea::table(candidate, self.visible.len()).width;
        let summary = outer.height >= 6
            && COLUMNS
                .iter()
                .any(|c| c.field == Sort::Memory && c.min_width <= width);
        let (table, range, selected) =
            self.viewport(frame, if summary { candidate } else { outer });
        let start = range.start;
        self.table = table;
        let columns = super::tree::columns(table.width, desktop);
        use crate::ui::widgets::data_table::{Heading, Order};
        self.table_input.order = Some(Order {
            key: self.view.sort,
            descending: self.view.sort.descending(self.view.reversed),
        });
        let headings = columns.iter().map(|c| Heading {
            key: c.field,
            title: (c.label)(),
            width: c.width,
            numeric: c.field.unit() != Unit::Text,
            descending: c.field.descending(false),
        });
        let position = selected.map_or(0, |index| start + index + 1);
        let mode = if self.applications() {
            tr("processes.apps")
        } else if self.view.mode == ProcessMode::Tree {
            tr("processes.tree")
        } else {
            ""
        };
        let count = self.visible.len();
        tabs::draw(
            frame,
            title,
            Tab::Processes,
            ctx,
            if desktop {
                format!(" ({count})   {mode}")
            } else {
                let sort = if columns.iter().any(|column| column.field == self.view.sort) {
                    String::new()
                } else {
                    self.view.sort_label()
                };
                format!("  {mode}{position}/{count}  {sort}")
            },
        );
        let capacity = ctx
            .snapshot
            .system
            .data
            .as_ref()
            .map_or(0, |s| s.memory_total);
        let body = self.visible[range].iter().enumerate().map(|(i, v)| {
            let row = v.display(rows);
            let name = format!(
                "{}{}{}",
                " ".repeat(indent(table, v.depth)),
                v.marker,
                clean_name(&row.name)
            );
            process_row(
                row,
                v.group.as_deref(),
                name,
                columns,
                capacity,
                selected == Some(i),
            )
        });
        self.table_input
            .draw(frame, table, headings, body, selected);
        if summary {
            let area = Rect::new(table.x, outer.y, table.width, 1);
            self.table_input
                .draw_summary(frame, area, |key| system_summary(ctx.snapshot, key));
        }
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

        let search = desktop.then(|| tabs::search_box(area, ctx));
        if let Some(rect) = search {
            let draft = self.view.filter.draft.as_deref();
            tabs::search(
                frame,
                rect,
                draft.unwrap_or(self.view.filter.text()),
                draft.is_some(),
            );
        }
        if let Some(input) = &self.view.filter.draft {
            if desktop {
                self.shortcuts.editor_buttons(frame, keys);
            } else {
                self.shortcuts.editor(frame, status, keys, input);
            }
            return;
        }
        status_bar::draw(frame, status, ctx.message, warning, || {
            if let Some(hint) = self.table_input.hint() {
                return hint;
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
            modal::confirm_process(frame, target, ctx.termination, count, &mut self.shortcuts);
            self.confirm_visible = true;
            return;
        }
        if self.table_input.focused.is_some() {
            crate::ui::widgets::data_table::header_actions(&mut self.shortcuts, frame, keys, ctx);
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
            hints.push((B::Header, tr("table.sort.header")));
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
            self.shortcuts
                .draw_with_toolbar(frame, keys, &hints, ctx, desktop.then_some(title));
        }
        if let Some(rect) = search {
            self.shortcuts.add(rect, B::Filter);
        }
    }
}

fn system_summary(snapshot: &Snapshot, key: Sort) -> Option<Line<'static>> {
    let system = &snapshot.system;
    let info = system.data.as_deref();
    let value = match key {
        Sort::Name => {
            let failed = matches!(system.state, SampleState::Failed(_) | SampleState::Stopped);
            return Some(if failed && info.is_none() {
                Line::from(tr("processes.system_unavailable")).yellow()
            } else if failed || status_bar::age(system).is_some() {
                Line::from(tr("processes.system_stale")).yellow()
            } else {
                Line::from(tr("processes.system")).fg(MUTED)
            });
        }
        Sort::Cpu => info.and_then(|s| s.cpu_percent),
        Sort::Memory => info
            .filter(|s| s.memory_total > 0 && s.memory_used <= s.memory_total)
            .map(|s| (100.0 * s.memory_used as f64 / s.memory_total as f64) as f32),
        _ => return None,
    };
    Some(Line::from(crate::ui::text::pct(value)).bold())
}

pub(super) fn indent(table: Rect, depth: usize) -> usize {
    (depth * 2).min(usize::from(table.width.saturating_sub(40)).max(6) / 2)
}

fn process_row(
    row: &ProcessRow,
    group: Option<&super::apps::Summary>,
    mut name: String,
    columns: &[super::tree::Column],
    capacity: u64,
    selected: bool,
) -> Row<'static> {
    if let Some(g) = group {
        name.push_str(&format!(" ({})", g.count));
    }
    let mut cells = vec![Cell::from(name)];
    for column in &columns[1..] {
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
        let style = match column.field {
            Sort::Cpu => palette().resource(row.cpu_percent, selected),
            Sort::Memory if capacity > 0 => palette().resource(
                Some(100.0 * row.memory_bytes as f32 / capacity as f32),
                selected,
            ),
            _ => ratatui::style::Style::new().fg(MUTED),
        };
        let line = Line::from(text);
        cells.push(
            Cell::from(match (column.field.unit(), column.width) {
                (Unit::Text, _) => line,
                (_, Length(width)) => crate::ui::widgets::data_table::number(line, width),
                _ => line.right_aligned(),
            })
            .style(style),
        );
    }
    Row::new(cells)
}

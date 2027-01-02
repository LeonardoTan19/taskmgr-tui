use super::{CaptureMode, Draft, SettingsPage, label};
use crate::{
    common::clean_name,
    config::{
        editor::{Field, Group},
        keys::Binding,
    },
    i18n::tr,
    ui::{
        PageCtx, Tab, layout,
        theme::{self, palette},
        widgets::{
            editor::{Keep, clip},
            modal, shortcuts, status_bar, tabs,
        },
    },
};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Fill, Length},
        Layout, Margin, Rect,
    },
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem},
};

fn group_label(name: &str) -> String {
    match name {
        "advanced" => tr("settings.groups.advanced").to_owned(),
        "performance" => tr("settings.groups.performance").to_owned(),
        "" => "TOML".to_owned(),
        _ => label("groups", name, name),
    }
}

fn section_title(group: &Group) -> String {
    let title = group_label(&group.name);
    if group.is_keybindings() {
        format!("{} · {title}", tr("settings.groups.keybindings"))
    } else {
        title
    }
}

fn split_header(area: Rect) -> [Rect; 2] {
    Layout::vertical([Length(1), Fill(1)]).areas(area)
}

fn header(frame: &mut Frame<'_>, heading: Rect, title: &str) {
    frame.render_widget(
        Line::from(format!("  {title}")).fg(theme::MUTED).bold(),
        heading,
    );
    frame.buffer_mut().set_style(heading, theme::RULE_UNDERLINE);
}

fn list<'a>(items: impl IntoIterator<Item = ListItem<'a>>) -> List<'a> {
    List::new(items)
        .highlight_symbol("▎ ".fg(palette().accent))
        .highlight_style(Style::new().bg(theme::ROW_HIGHLIGHT))
}

impl SettingsPage {
    pub fn draw(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>) {
        let [title, body, status, hints] =
            layout::page_regions(frame.area(), true, ctx.sidebar_collapsed);
        let category = &self.menu[self.category];
        let path = self.editor.path.display().to_string();
        tabs::draw_underlined_title(
            frame,
            title,
            Tab::Settings,
            ctx,
            format!(
                "  {}/{}  {}",
                self.row + 1,
                category.rows.len(),
                clean_name(&path)
            ),
        );
        let columns = layout::sidebar(body);
        let content = if let Some([sidebar, content]) = columns {
            self.draw_categories(frame, sidebar);
            content
        } else {
            self.sidebar = Default::default();
            body
        };
        // Rendering the shortcut bar clears the previous editor's hit targets.
        if !self.confirm_unknown && !self.confirm_clear_history {
            self.draw_footer(frame, ctx, status, hints);
        }
        self.draw_fields(frame, content, columns.is_some());
        if self.confirm_unknown {
            modal::confirm_unknown_keys(frame, &mut self.shortcuts, &self.unknown_keys);
        } else if self.confirm_clear_history {
            modal::confirm_clear_history(frame, &mut self.shortcuts);
        }
    }

    fn draw_categories(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let divider = Block::new()
            .borders(Borders::RIGHT)
            .border_style(theme::RULE);
        let content = divider.inner(area);
        frame.render_widget(divider, area);
        let [heading, rows] = split_header(content);
        header(frame, heading, tr("settings.category"));
        let categories = self
            .menu
            .iter()
            .map(|c| ListItem::new(group_label(&c.name)));
        self.categories.select(Some(self.category));
        frame.render_stateful_widget(
            list(categories).bg(palette().panel),
            rows,
            &mut self.categories,
        );
        self.sidebar
            .draw_table(frame, area, self.menu.len(), self.categories.offset());
    }

    fn draw_fields(&mut self, frame: &mut Frame<'_>, area: Rect, wide: bool) {
        let category = &self.menu[self.category];
        let grouped = category.name == "advanced";
        let boxed = grouped && wide;
        let groups = category
            .rows
            .iter()
            .filter(|&&(_, f)| grouped && f == 0)
            .count();
        let len = category.rows.len() + groups * if boxed { 2 } else { 1 };
        let [title, raw_content] = split_header(area);
        header(frame, title, &group_label(&category.name));
        let field_container = if category.name == "history"
            && raw_content.height >= 6
            && let Some(status) = &self.history_status
        {
            let [info, rest] = Layout::vertical([Length(3), Fill(1)]).areas(raw_content);
            draw_history_summary(frame, info, status, self.readonly);
            rest
        } else {
            raw_content
        };
        let mut content = field_container;
        if len > usize::from(content.height) {
            content.width = content.width.saturating_sub(1);
        }
        let rows = content.inner(Margin::new(u16::from(boxed), 0));
        let mut sections = Vec::new();
        self.field_area = rows;
        let column = (rows.width / 2).min(32);
        let available = rows.width - column;
        self.field_lines.clear();
        let mut items = Vec::with_capacity(len);
        for (i, &(g, f)) in category.rows.iter().enumerate() {
            let group = &self.editor.groups[g];
            if grouped && f == 0 {
                let title = section_title(group);
                if boxed {
                    sections.push((items.len(), group.fields.len() + 2, title));
                    items.push(ListItem::new(""));
                } else {
                    items.push(ListItem::new(title).fg(palette().accent).bold());
                }
            }
            self.field_lines.push(items.len());
            let field = &group.fields[f];
            let name = label(
                "fields",
                &format!("{}.{}", group.name, field.key),
                &field.key,
            );
            let name = Span::raw(clip(name, column.saturating_sub(3).into(), Keep::Start));
            let pad = usize::from(column.saturating_sub(2)) - name.width();
            let mut line = Line::from(vec![name, Span::raw(" ".repeat(pad))]);
            let draft = self.draft.as_ref().filter(|_| i == self.row);
            draw_value(&mut line, field, draft, available.into());
            items.push(ListItem::new(line));
            if boxed && f + 1 == group.fields.len() {
                items.push(ListItem::new(""));
            }
        }
        let selected = self.field_lines[self.row];
        self.list.select(Some(selected));
        frame.render_stateful_widget(
            list(items).scroll_padding(usize::from(grouped)),
            rows,
            &mut self.list,
        );
        for (start, height, name) in sections {
            draw_section(frame, content, self.list.offset(), start, height, name);
        }
        self.fields
            .draw(frame, field_container, len, self.list.offset());

        let Some(row) = rows.rows().nth(selected.saturating_sub(self.list.offset())) else {
            return;
        };
        let value = Rect::new(row.x + column, row.y, available, 1);
        match &self.draft {
            Some(Draft::Text(_)) => self.shortcuts.editor_area = value,
            Some(Draft::Choice(input)) => {
                self.shortcuts.editor_area = value;
                let right = Span::raw(input).width() + 3;
                for (x, binding) in [(0, Binding::PrevOption), (right, Binding::NextOption)] {
                    if let Some(cell) = value.columns().nth(x) {
                        self.shortcuts.add(cell, binding);
                    }
                }
            }
            _ => {}
        }
    }

    fn draw_footer(&mut self, frame: &mut Frame<'_>, ctx: &PageCtx<'_>, status: Rect, hints: Rect) {
        let category = &self.menu[self.category];
        let (group_index, field_index) = category.rows[self.row];
        let group = &self.editor.groups[group_index];
        let field = &group.fields[field_index];
        let section = group.name.as_str();
        let key = field.key.as_str();
        let help = match (section, key) {
            ("intervals", "background_multiplier") => tr("settings.hints.positive_integer"),
            ("intervals", "services" | "startup") => tr("settings.hints.list_interval"),
            ("intervals", "gpus") => tr("settings.hints.gpu_interval"),
            ("intervals", _) => tr("settings.hints.sampling_interval"),
            ("history", "window") => tr("settings.hints.performance_window"),
            ("history", "points") => tr("settings.hints.performance_points"),
            ("history", "enabled") => tr("settings.hints.history_enabled"),
            ("history", "interval_secs") => tr("settings.hints.history_interval"),
            ("history", "recent_minutes") => tr("settings.hints.history_recent"),
            ("history", "retention_days") => tr("settings.hints.history_retention"),
            ("history", "max_size_mb") => tr("settings.hints.history_max_size"),
            ("history", "downsample_after_days") => tr("settings.hints.history_downsample"),
            ("history", "process_limit") => tr("settings.hints.history_process_limit"),
            ("history", "record_processes" | "record_disk" | "record_network" | "record_gpu") => {
                tr("settings.hints.history_record_source")
            }
            ("logging", "dir" | "retain_days") => tr("config.restart_required"),
            _ if group.is_keybindings() => &msg!(
                "settings.shortcuts.rebind_hint",
                key = Binding::EditSetting.label()
            ),
            _ => "",
        };
        let detail = format!(
            " {}  {help}",
            super::field_label(&format!("{section}.{key}"))
        );
        use crate::ui::Control::{Accept, Cancel};
        use shortcuts::hint;
        let mut actions = vec![];
        let cancel = ("Esc".into(), tr("actions.cancel"), Cancel);
        let info = match &self.draft {
            Some(Draft::ConfirmEsc(_)) => {
                actions.extend([
                    ("Enter".into(), tr("settings.actions.bind_esc"), Accept),
                    cancel,
                ]);
                tr("settings.shortcuts.confirm_esc")
            }
            Some(Draft::Capture(mode)) => {
                actions.push(("Esc Esc".into(), tr("actions.cancel"), Cancel));
                match mode {
                    CaptureMode::Append => tr("settings.shortcuts.capture_append"),
                    CaptureMode::Replace => tr("settings.shortcuts.capture"),
                }
            }
            Some(input) => {
                if matches!(input, Draft::Choice(_)) {
                    actions.push(hint(Binding::PrevOption, tr("actions.select")));
                }
                actions.extend([
                    ("Enter".into(), tr("settings.actions.save"), Accept),
                    cancel,
                ]);
                ctx.message.unwrap_or(&detail)
            }
            None => {
                if group.is_keybindings() {
                    actions.extend([
                        hint(Binding::AddShortcut, tr("settings.actions.append")),
                        hint(Binding::ResetShortcut, tr("settings.actions.reset")),
                    ]);
                } else if self.menu[self.category].name == "history" && !self.readonly {
                    actions.push(hint(Binding::ClearHistory, tr("history.clear_title")));
                }
                actions.extend([
                    hint(Binding::PrevCategory, tr("settings.category")),
                    hint(Binding::Up, tr("actions.select")),
                    hint(Binding::EditSetting, tr("settings.actions.edit")),
                    hint(Binding::BackSetting, tr("actions.back")),
                ]);
                ctx.message.unwrap_or(&detail)
            }
        };
        status_bar::draw(
            frame,
            status,
            None,
            self.error.clone().map(status_bar::Status::Warning),
            || info.to_owned(),
        );
        self.shortcuts.render(frame, hints, &actions, &[]);
    }
}

fn draw_value(line: &mut Line<'_>, field: &Field, draft: Option<&Draft>, width: usize) {
    let accent = palette().accent;
    let current = || {
        if field.text.is_empty() {
            "—".to_owned()
        } else {
            clean_name(&field.text).into_owned()
        }
    };
    match draft {
        Some(Draft::Text(input)) => {
            line.push_span(clean_name(&input.render(width)).into_owned().fg(accent))
        }
        Some(Draft::Choice(input)) => line.push_span(format!("‹ {input} ›").fg(accent)),
        Some(Draft::Capture(_) | Draft::ConfirmEsc(_)) => {
            let wait = if matches!(draft, Some(Draft::ConfirmEsc(_))) {
                "Esc"
            } else {
                tr("settings.shortcuts.waiting")
            };
            let value = current().gray();
            if value.width() + Span::raw(wait).width() + 2 <= width {
                line.push_span(format!("{wait}  ").fg(accent));
            }
            line.push_span(value);
        }
        None => line.push_span(current().fg(accent)),
    }
}

// Clip the borders with the rows so a partially visible group has no
// artificial top or bottom edge at the viewport boundary.
fn draw_section(
    frame: &mut Frame<'_>,
    area: Rect,
    offset: usize,
    start: usize,
    height: usize,
    name: String,
) {
    let end = start + height;
    let top = start.max(offset);
    let bottom = end.min(offset + area.height as usize);
    if top >= bottom {
        return;
    }
    let mut borders = Borders::LEFT | Borders::RIGHT;
    let mut block = Block::default().border_style(Style::new().fg(palette().secondary));
    if top == start {
        borders |= Borders::TOP;
        block = block.title(Line::from(format!(" [{name}] ")).centered().bold());
    }
    if bottom == end {
        borders |= Borders::BOTTOM;
    }
    let visible = Rect::new(
        area.x,
        area.y + (top - offset) as u16,
        area.width,
        (bottom - top) as u16,
    );
    frame.render_widget(block.borders(borders), visible);
}

fn draw_history_summary(
    frame: &mut Frame<'_>,
    area: Rect,
    status: &crate::history::HistoryStatus,
    readonly: bool,
) {
    use crate::common::{bytes, local_time};
    use crate::history::WriterMode;
    let mode_text = match status.mode {
        WriterMode::Disabled => tr("history.status.disabled").to_owned(),
        WriterMode::Writing => tr("history.status.writing").to_owned(),
        WriterMode::ReadOnlyOtherWriter => match status.owner_pid {
            Some(pid) => msg!("history.status.other_writer_pid", pid = pid),
            None => tr("history.status.other_writer").to_owned(),
        },
        WriterMode::ReadOnlyError => status
            .last_error
            .clone()
            .unwrap_or_else(|| tr("history.status.write_error").to_owned()),
        WriterMode::QuotaPaused => tr("history.status.quota_paused").to_owned(),
    };
    let path = status.db_path.as_ref().map_or_else(
        || "—".to_owned(),
        |p| clean_name(&p.display().to_string()).into_owned(),
    );
    let range = match (status.range_start_ms, status.range_end_ms) {
        (Some(a), Some(b)) => format!(
            "{} – {}",
            local_time((a.max(0) / 1000) as u64).unwrap_or_else(|| "—".into()),
            local_time((b.max(0) / 1000) as u64).unwrap_or_else(|| "—".into())
        ),
        _ => tr("history.status.empty").to_owned(),
    };
    let clear_hint = if readonly {
        tr("history.clear_readonly")
    } else {
        tr("history.clear_hint")
    };
    let lines = vec![
        Line::from(vec![
            Span::raw(format!("  {mode_text}  ")).fg(palette().accent),
            Span::raw(format!(
                "{} / {}",
                bytes(status.storage_bytes),
                bytes(status.max_size_bytes)
            ))
            .fg(theme::MUTED),
        ]),
        Line::from(format!("  {path}")).fg(theme::MUTED),
        Line::from(vec![
            Span::raw(format!("  {range}  ")).fg(theme::TEXT),
            Span::raw(clear_hint).fg(theme::MUTED),
        ]),
    ];
    frame.render_widget(ratatui::widgets::Paragraph::new(lines), area);
}

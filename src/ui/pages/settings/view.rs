use super::{CaptureMode, Draft, SettingsPage, label};
use crate::{
    common::clean_name,
    config::keys::Binding,
    i18n::tr,
    ui::{
        layout,
        theme::{self, palette},
        widgets::{
            editor::{Keep, clip},
            modal, shortcuts,
        },
    },
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, Paragraph},
};

impl SettingsPage {
    pub fn draw(&mut self, frame: &mut Frame<'_>, message: Option<&str>) {
        let [title, body, status, hints] = layout::regions(frame.area(), true);
        let colors = palette();
        let category = &self.menu[self.category];
        let group_label = |name: &str| match name {
            "advanced" => tr("settings.groups.advanced").to_owned(),
            _ => label("groups", name, if name.is_empty() { "TOML" } else { name }),
        };
        let body = if let Some([sidebar, content]) = layout::sidebar(body) {
            let categories = self
                .menu
                .iter()
                .map(|c| ListItem::new(group_label(&c.name)));
            self.categories.select(Some(self.category));
            frame.render_stateful_widget(
                List::new(categories)
                    .block(
                        Block::bordered()
                            .title(Line::from(format!(" {} ", tr("settings.category"))).centered())
                            .border_style(Style::new().fg(colors.secondary)),
                    )
                    .bg(colors.panel)
                    .highlight_symbol(theme::SELECTION_MARKER)
                    .highlight_style(Style::new().fg(colors.accent).bold()),
                sidebar,
                &mut self.categories,
            );
            let mut viewport = Block::bordered().inner(sidebar);
            viewport.width += 1;
            self.sidebar
                .draw(frame, viewport, self.menu.len(), self.categories.offset());
            content
        } else {
            self.sidebar = Default::default();
            body
        };
        let path = self.editor.path.display().to_string();
        frame.render_widget(
            Line::from(vec![
                Span::raw(format!(" {} ", tr("settings.title"))).style(colors.focused()),
                Span::raw(format!(
                    "  {}  {}/{}  {}",
                    group_label(&category.name),
                    self.row + 1,
                    category.rows.len(),
                    clean_name(&path)
                ))
                .gray(),
            ])
            .bg(colors.panel),
            title,
        );
        let panel = Block::bordered()
            .title(
                Line::from(format!(" {} ", group_label(&category.name)))
                    .centered()
                    .bold(),
            )
            .border_style(Style::new().fg(colors.accent));
        let content = panel.inner(body);
        frame.render_widget(panel, body);
        let grouped = category.name == "advanced";
        let confirming = matches!(self.draft, Some(Draft::ConfirmEsc(_)));
        let capturing = confirming || matches!(self.draft, Some(Draft::Capture(_)));
        let rows = if grouped {
            content.inner(ratatui::layout::Margin::new(1, 0))
        } else {
            content
        };
        let width = (rows.width as usize / 2).min(30);
        let mut arrows = None;
        let mut editor_width = None;
        self.field_lines.clear();
        let mut sections = Vec::new();
        let mut items = Vec::with_capacity(category.rows.len());
        for (i, &(group_index, field_index)) in category.rows.iter().enumerate() {
            let group = &self.editor.groups[group_index];
            // Reserve the top and bottom borders in the scrollable list.
            if grouped && field_index == 0 {
                sections.push((
                    items.len(),
                    group.fields.len() + 2,
                    if group.is_keybindings() {
                        format!(
                            "{} · {}",
                            tr("settings.groups.keybindings"),
                            group_label(&group.name)
                        )
                    } else {
                        group_label(&group.name)
                    },
                ));
                items.push(ListItem::new(""));
            }
            self.field_lines.push(items.len());
            if i == self.row {
                self.list.select(Some(items.len()));
            }
            let field = &group.fields[field_index];
            let label = Span::raw(clip(
                label(
                    "fields",
                    &format!("{}.{}", group.name, field.key),
                    &field.key,
                ),
                width,
                Keep::Start,
            ));
            let pad = width.saturating_sub(label.width()).max(1);
            let available = (rows.width as usize).saturating_sub(label.width() + pad + 2);
            let text = match &self.draft {
                Some(Draft::Text(input)) if i == self.row => {
                    editor_width = Some(available as u16);
                    input.render(available)
                }
                Some(Draft::Choice(input)) if i == self.row => format!("‹ {input} ›"),
                _ => field.text.clone(),
            };
            let value = if text.is_empty() {
                "—".into()
            } else {
                clean_name(&text).into_owned()
            };
            let mut line = Line::from(vec![
                Span::raw(if i == self.row {
                    theme::SELECTION_MARKER
                } else {
                    "  "
                }),
                label,
                Span::raw(" ".repeat(pad)),
            ]);
            if i == self.row && matches!(self.draft, Some(Draft::Choice(_))) {
                arrows = Some((line.width(), line.width() + Span::raw(&value).width() - 1));
            }
            if capturing && i == self.row {
                let current = Span::raw(value).gray();
                let wait = Span::raw(if confirming {
                    "Esc"
                } else {
                    tr("settings.shortcuts.waiting")
                })
                .fg(colors.accent);
                if current.width() + wait.width() + 2 <= available {
                    line.push_span(wait);
                    line.push_span("  ");
                }
                line.push_span(current);
            } else {
                line.push_span(Span::raw(value).fg(colors.accent));
            }
            items.push(ListItem::new(line));
            if grouped && field_index + 1 == group.fields.len() {
                items.push(ListItem::new(""));
            }
        }
        let line_count = items.len();
        frame.render_stateful_widget(
            List::new(items)
                .scroll_padding(usize::from(grouped))
                .highlight_style(Style::new().bg(colors.selection).bold()),
            rows,
            &mut self.list,
        );
        for (start, height, name) in sections {
            draw_section(frame, content, self.list.offset(), start, height, name);
        }
        let mut viewport = content;
        if !viewport.is_empty() {
            viewport.width += 1;
        }
        self.fields
            .draw(frame, viewport, line_count, self.list.offset());
        if self.confirm_unknown {
            frame.render_widget(Paragraph::new(""), status);
            frame.render_widget(Paragraph::new(""), hints);
            modal::confirm_unknown_keys(frame, &mut self.shortcuts, &self.unknown_keys);
            return;
        }
        let (group_index, field_index) = category.rows[self.row];
        let group = &self.editor.groups[group_index];
        let field = &group.fields[field_index];
        let section = group.name.as_str();
        let key = field.key.as_str();
        let choices = field.choices();
        let help = match (section, key) {
            ("intervals", "background_multiplier") => tr("settings.hints.positive_integer"),
            ("intervals", "services" | "sessions" | "startup") => {
                tr("settings.hints.list_interval")
            }
            ("intervals", "gpus") => tr("settings.hints.gpu_interval"),
            ("intervals", _) => tr("settings.hints.sampling_interval"),
            ("history", "window") | ("record", "interval") => tr("settings.hints.duration"),
            ("logging", "dir" | "retain_days") => tr("config.restart_required"),
            ("history", "points") => tr("settings.hints.positive_integer"),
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
        if confirming {
            actions.extend([
                ("Enter".into(), tr("settings.actions.bind_esc"), Accept),
                ("Esc".into(), tr("actions.cancel"), Cancel),
            ]);
        } else if capturing {
            actions.push(("Esc Esc".into(), tr("actions.cancel"), Cancel));
        } else if self.draft.is_some() {
            if !choices.is_empty() {
                actions.push(hint(Binding::PrevOption, tr("actions.select")));
            }
            actions.extend([
                ("Enter".into(), tr("settings.actions.save"), Accept),
                ("Esc".into(), tr("actions.cancel"), Cancel),
            ]);
        } else {
            if group.is_keybindings() {
                actions.extend([
                    hint(Binding::AddShortcut, tr("settings.actions.append")),
                    hint(Binding::ResetShortcut, tr("settings.actions.reset")),
                ]);
            }
            actions.extend([
                hint(Binding::PrevCategory, tr("settings.category")),
                hint(Binding::Up, tr("actions.select")),
                hint(Binding::EditSetting, tr("settings.actions.edit")),
                hint(Binding::BackSetting, tr("actions.back")),
            ]);
        }
        let info = self.error.as_deref().unwrap_or_else(|| {
            if confirming {
                tr("settings.shortcuts.confirm_esc")
            } else if matches!(self.draft, Some(Draft::Capture(CaptureMode::Append))) {
                tr("settings.shortcuts.capture_append")
            } else if capturing {
                tr("settings.shortcuts.capture")
            } else {
                message.unwrap_or(&detail)
            }
        });
        frame.render_widget(
            Paragraph::new(clean_name(info)).fg(if self.error.is_some() {
                ratatui::style::Color::Yellow
            } else {
                colors.secondary
            }),
            status,
        );
        self.shortcuts.render(frame, hints, &actions, &[]);
        let Some(y) = self.field_lines[self.row]
            .checked_sub(self.list.offset())
            .filter(|&y| y < usize::from(rows.height))
        else {
            return;
        };
        if let Some(width) = editor_width {
            self.shortcuts.editor_area =
                Rect::new(rows.right() - width, rows.y + y as u16, width, 1);
        }
        if let Some((left, right)) = arrows {
            for (x, binding) in [(left, Binding::PrevOption), (right, Binding::NextOption)] {
                if x < usize::from(rows.width) {
                    self.shortcuts.add(
                        Rect::new(rows.x + x as u16, rows.y + y as u16, 1, 1),
                        binding,
                    );
                }
            }
        }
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

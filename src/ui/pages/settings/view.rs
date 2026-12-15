use super::{CaptureMode, Draft, SettingsPage, label};
use crate::{
    common::clean_name,
    config::keys::Binding,
    i18n::tr,
    ui::{layout, theme::palette, widgets::chrome},
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, Paragraph},
};

impl SettingsPage {
    pub fn draw(&mut self, frame: &mut Frame<'_>, message: Option<&str>) {
        let [title, body, status, hints] = layout::regions(frame.area());
        let colors = palette();
        let category = &self.menu[self.category];
        let group_label = |name: &str| label(name, if name.is_empty() { "TOML" } else { name });
        let body = if body.width >= 68 {
            let [sidebar, content] =
                Layout::horizontal([Constraint::Length(24), Constraint::Fill(1)]).areas(body);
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
                    .highlight_symbol("› ")
                    .highlight_style(Style::new().fg(colors.accent).bold()),
                sidebar,
                &mut self.categories,
            );
            content
        } else {
            body
        };
        let path = self.editor.path.display().to_string();
        frame.render_widget(
            Line::from(vec![
                Span::raw(format!(" {} ", tr("settings.title")))
                    .black()
                    .bg(colors.accent)
                    .bold(),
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
        let grouped = self.editor.groups[category.rows[0].0].is_keybindings();
        let confirming = matches!(self.draft, Some(Draft::ConfirmEsc(_)));
        let capturing = confirming || matches!(self.draft, Some(Draft::Capture(_)));
        let rows = if grouped {
            content.inner(ratatui::layout::Margin::new(1, 0))
        } else {
            content
        };
        let width = (rows.width as usize / 2).min(30);
        let mut sections = Vec::new();
        let mut items = Vec::with_capacity(category.rows.len());
        for (i, &(group_index, field_index)) in category.rows.iter().enumerate() {
            let group = &self.editor.groups[group_index];
            // Reserve the top and bottom borders in the scrollable list.
            if grouped && field_index == 0 {
                sections.push((
                    items.len(),
                    group.fields.len() + 2,
                    group_label(&group.name),
                ));
                items.push(ListItem::new(""));
            }
            if i == self.row {
                self.list.select(Some(items.len()));
            }
            let field = &group.fields[field_index];
            let label = Span::raw(label(&format!("{}.{}", group.name, field.key), &field.key));
            let pad = width.saturating_sub(label.width()).max(1);
            let text = match &self.draft {
                Some(Draft::Text(input)) if i == self.row => {
                    format!("{input}▏")
                }
                Some(Draft::Choice(input)) if i == self.row => format!("‹ {input} ›"),
                _ => field.text.clone(),
            };
            let value = if text.is_empty() {
                "—".into()
            } else {
                clean_name(&text).into_owned()
            };
            let available = (rows.width as usize).saturating_sub(label.width() + pad + 2);
            let value = if i == self.row
                && matches!(self.draft, Some(Draft::Text(_)))
                && Span::raw(value.as_str()).width() > available
            {
                let mut remaining = available.saturating_sub(1);
                let mut start = value.len();
                for (index, ch) in value.char_indices().rev() {
                    let Some(left) = remaining.checked_sub(Span::raw(ch.to_string()).width())
                    else {
                        break;
                    };
                    remaining = left;
                    start = index;
                }
                format!("…{}", &value[start..])
            } else {
                value
            };
            let mut line = Line::from(vec![
                Span::raw(if i == self.row { "› " } else { "  " }),
                label,
                Span::raw(" ".repeat(pad)),
            ]);
            if capturing && i == self.row {
                let current = Span::raw(value).gray();
                let wait = Span::raw(if confirming {
                    "Esc"
                } else {
                    tr("settings.wait")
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
        let (group_index, field_index) = category.rows[self.row];
        let group = &self.editor.groups[group_index];
        let field = &group.fields[field_index];
        let section = group.name.as_str();
        let key = field.key.as_str();
        let choices = field.choices();
        let help = match (section, key) {
            ("intervals", _) => tr("settings.sampling"),
            ("history", "window") | ("record", "interval") => tr("settings.duration"),
            ("logging", "dir" | "retain_days") => tr("config.restart"),
            ("history", "points") => tr("settings.positive"),
            _ if grouped => &msg!("settings.shortcut", key = Binding::EditSetting.label()),
            _ => "",
        };
        let detail = format!(
            " {}  {help}",
            super::field_label(&format!("{section}.{key}"))
        );
        let mut actions = vec![];
        if confirming {
            actions.extend([
                ("Enter".into(), tr("settings.bind_esc")),
                ("Esc".into(), tr("key.cancel")),
            ]);
        } else if capturing {
            actions.push(("Esc Esc".into(), tr("key.cancel")));
        } else if self.draft.is_some() {
            if !choices.is_empty() {
                actions.push((
                    Binding::PrevOption.pair(Binding::NextOption),
                    tr("key.select"),
                ));
            }
            actions.extend([
                ("Enter".into(), tr("settings.save")),
                ("Esc".into(), tr("key.cancel")),
            ]);
        } else {
            if grouped {
                actions.extend([
                    (Binding::AddShortcut.label(), tr("settings.append")),
                    (Binding::ResetShortcut.label(), tr("settings.reset")),
                ]);
            }
            actions.extend([
                (
                    Binding::PrevCategory.pair(Binding::NextCategory),
                    tr("settings.category"),
                ),
                (Binding::Up.pair(Binding::Down), tr("key.select")),
                (Binding::EditSetting.label(), tr("settings.edit")),
                (Binding::BackSetting.label(), tr("key.back")),
            ]);
        }
        let info = self.error.as_deref().unwrap_or_else(|| {
            if confirming {
                tr("settings.confirm_esc")
            } else if matches!(self.draft, Some(Draft::Capture(CaptureMode::Append))) {
                tr("settings.capture_append")
            } else if capturing {
                tr("settings.capture")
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
        chrome::hints(frame, hints, &actions, false);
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

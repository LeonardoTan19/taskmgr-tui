use super::{Inspector, Section, State};
use crate::{
    common::clean_name,
    config::keys::Binding as B,
    i18n::tr,
    ui::{
        PageCtx, Tab, layout,
        theme::palette,
        widgets::{selection, shortcuts, status_bar, tabs},
    },
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};

impl Inspector {
    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        ctx: &PageCtx<'_>,
        shortcuts: &mut shortcuts::Shortcuts,
    ) {
        let [tabs, body, _, footer] = layout::page_regions(frame.area(), false);
        tabs::draw(
            frame,
            tabs,
            Tab::Processes,
            ctx,
            format!("  PID {}  {}", self.row.key.pid, clean_name(&self.row.name)),
        );
        let [header, area] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
        let status_notice = self.draw_header(frame, header);
        let warning = status_notice
            .map(|text| status_bar::Status::Warning(text.to_owned()))
            .or_else(|| status_bar::health(&ctx.snapshot.processes))
            .or_else(|| {
                if self.section == Section::Performance && self.state == State::Live {
                    self.traffic_error
                        .map(|error| status_bar::Status::Error(format!("TCP · {error}")))
                        .or_else(|| status_bar::health(&ctx.snapshot.traffic))
                } else if self.section == Section::Connections && self.state == State::Live {
                    status_bar::health(&ctx.snapshot.endpoints)
                } else {
                    None
                }
            });
        let [area, status] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(u16::from(warning.is_some() || ctx.message.is_some())),
        ])
        .areas(area);
        let command_button = self.draw_fields(frame, area);
        status_bar::draw(frame, status, ctx.message, warning, String::new);
        shortcuts.draw(
            frame,
            footer,
            &[
                (B::Clear, tr("actions.back")),
                (B::SectionPrevious, tr("inspector.title")),
                (
                    B::Reveal,
                    if self.section != Section::Overview {
                        ""
                    } else if self.revealed {
                        tr("inspector.hide")
                    } else {
                        tr("inspector.reveal")
                    },
                ),
                (B::CopyField, tr("inspector.copy")),
                (
                    B::RecordProcess,
                    if self.state == State::Live {
                        tr("processes.actions.record_process")
                    } else {
                        ""
                    },
                ),
            ],
            ctx,
        );
        // Drawing the footer resets the shortcut map.
        if let Some(rect) = command_button {
            shortcuts.add(rect, B::Reveal);
        }
    }

    fn draw_header(&mut self, frame: &mut Frame<'_>, header: Rect) -> Option<&'static str> {
        let mut heading = Line::default();
        let mut labels = [
            tr("inspector.overview"),
            tr("inspector.performance"),
            tr("inspector.connections"),
        ];
        if labels
            .iter()
            .map(|s| Span::raw(*s).width() + 2)
            .sum::<usize>()
            > usize::from(header.width)
        {
            labels = [
                tr("inspector.overview_short"),
                tr("inspector.performance_short"),
                tr("inspector.connections_short"),
            ];
        }
        self.tabs.clear();
        for (section, title) in [
            Section::Overview,
            Section::Performance,
            Section::Connections,
        ]
        .into_iter()
        .zip(labels)
        {
            let text = Span::raw(format!(" {title} "));
            let rect = Rect::new(
                header.x + heading.width() as u16,
                header.y,
                text.width() as u16,
                1,
            )
            .intersection(header);
            self.tabs.push((rect, section));
            heading.push_span(if self.section == section {
                text.bg(palette().selection).bold()
            } else {
                text.fg(palette().accent).bg(palette().panel)
            });
        }
        let notice = match self.state {
            State::Exited => Some(tr("inspector.exited")),
            State::Paused => Some(tr("inspector.paused")),
            State::Live => None,
        };
        let mut status_notice = notice;
        if let Some(text) = notice
            && heading.width() + 1 + Span::raw(text).width() <= usize::from(header.width)
        {
            heading.push_span(format!(" {text}").yellow());
            status_notice = None;
        }
        frame.render_widget(heading, header);
        status_notice
    }

    /// Return the clickable part of the command label when it is on screen.
    fn draw_fields(&mut self, frame: &mut Frame<'_>, area: Rect) -> Option<Rect> {
        let width = usize::from(area.width.saturating_sub(2));
        let fields = self.section_fields(width);
        self.fields.clear();
        self.lines.clear();
        let mut lines = Vec::new();
        let mut command_button = None;
        for (label, value) in fields {
            let index = self.fields.len();
            let command = self.section == Section::Overview && label == tr("inspector.command");
            let hidden = command && !self.revealed;
            let text = clean_name(value.as_deref().unwrap_or(if hidden {
                tr("inspector.hidden")
            } else {
                "—"
            }));
            let mut line = Line::from(format!(" {label}  ").fg(palette().accent));
            if command {
                let marker = if hidden { "▸" } else { "▾" };
                line = Line::from(format!(" {marker} {label}  ").fg(palette().accent).bold());
                command_button = Some((
                    lines.len(),
                    if hidden {
                        line.width() + Span::raw(text.as_ref()).width()
                    } else {
                        line.width()
                    },
                ));
            }
            let mut used = line.width();
            let mut part = String::new();
            for g in Span::raw(text).styled_graphemes(Style::default()) {
                let w = Span::raw(g.symbol).width();
                if used + w > width {
                    line.push_span(std::mem::take(&mut part));
                    lines.push(line);
                    self.lines.push(index);
                    line = Line::default();
                    used = 0;
                }
                part.push_str(g.symbol);
                used += w;
            }
            line.push_span(part);
            lines.push(line);
            self.lines.push(index);
            self.fields.push(value);
        }
        self.height = area.height.into();
        self.cursor = self.cursor.min(lines.len().saturating_sub(1));
        self.offset = selection::offset(self.offset, self.cursor, lines.len(), self.height);
        if let Some(line) = lines.get_mut(self.cursor) {
            *line = std::mem::take(line).bg(palette().selection);
        } else {
            lines.push(Line::from(
                if self.connections.is_some() || self.state != State::Live {
                    tr("table.empty")
                } else {
                    tr("sampling.loading")
                },
            ));
        }
        frame.render_widget(
            Paragraph::new(
                lines
                    .into_iter()
                    .skip(self.offset)
                    .take(self.height)
                    .collect::<Vec<_>>(),
            ),
            area,
        );
        self.scroll.draw(frame, area, self.lines.len(), self.offset);
        let (line, len) = command_button?;
        let y = line.checked_sub(self.offset).filter(|&y| y < self.height)?;
        Some(Rect::new(
            area.x,
            area.y + y as u16,
            len.min(width) as u16,
            1,
        ))
    }
}

use super::ProcessAction;
use crate::{
    collect::{SampleState, Snapshot},
    common::{bytes, clean_name, local_time},
    config::keys::Binding as B,
    core::{EndpointRow, ProcessRow, ProcessTarget},
    i18n::tr,
    ui::{
        PageAction, PageCtx, Tab, layout,
        theme::palette,
        widgets::{chrome, scroll::ScrollArea, selection, status_bar},
    },
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::{collections::VecDeque, sync::Arc, time::Instant};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Section {
    Overview,
    Performance,
    Connections,
}

#[derive(PartialEq, Eq)]
enum State {
    Live,
    Paused,
    Exited,
}

pub(super) struct Inspector {
    row: ProcessRow,
    state: State,
    section: Section,
    tabs: Vec<(Rect, Section)>,
    revealed: bool,
    history: VecDeque<(Instant, [Option<u64>; 4])>,
    traffic: VecDeque<(Instant, Option<[u64; 2]>)>,
    traffic_error: Option<crate::core::SourceError>,
    connections: Option<Arc<Vec<EndpointRow>>>,
    cursor: usize,
    offset: usize,
    height: usize,
    scroll: ScrollArea,
    // Each wrapped screen line points back to its complete, visible field.
    fields: Vec<Option<String>>,
    lines: Vec<usize>,
}

impl Inspector {
    pub fn new(row: &ProcessRow) -> Self {
        Self {
            row: row.clone(),
            state: if row.exited {
                State::Exited
            } else if row.instance.is_none() {
                State::Paused
            } else {
                State::Live
            },
            section: Section::Overview,
            tabs: Vec::with_capacity(3),
            revealed: false,
            history: Default::default(),
            connections: None,
            traffic: Default::default(),
            traffic_error: None,
            cursor: 0,
            offset: 0,
            height: 0,
            scroll: Default::default(),
            fields: vec![],
            lines: vec![],
        }
    }

    pub fn request(&self) -> (Option<ProcessTarget>, bool) {
        let target = self
            .row
            .instance
            .filter(|_| self.state != State::Exited)
            .map(|instance| ProcessTarget {
                key: self.row.key,
                instance,
            });
        (
            target,
            target.is_some() && self.section == Section::Connections && self.state == State::Live,
        )
    }

    fn find<'a>(&self, snapshot: &'a Snapshot) -> Option<&'a ProcessRow> {
        snapshot
            .processes
            .data
            .as_ref()?
            .iter()
            .find(|r| r.key.pid == self.row.key.pid)
    }

    pub fn live<'a>(&self, snapshot: &'a Snapshot) -> Option<&'a ProcessRow> {
        self.find(snapshot).filter(|r| {
            self.state == State::Live
                && !r.exited
                && r.instance.is_some()
                && super::state::identity(r) == super::state::identity(&self.row)
        })
    }

    pub fn update(&mut self, snapshot: &Snapshot, capacity: usize) {
        if self.state == State::Exited {
            return;
        }
        if snapshot.processes.state != SampleState::Ready || snapshot.processes.data.is_none() {
            self.state = State::Paused;
            return;
        }
        let Some(row) = self.find(snapshot) else {
            self.state = State::Exited;
            return;
        };
        if row.exited
            || row
                .instance
                .zip(self.row.instance)
                .is_some_and(|(a, b)| a != b)
        {
            self.state = State::Exited;
            return;
        }
        if row.instance.is_none()
            || super::state::identity(row) != super::state::identity(&self.row)
        {
            self.state = State::Paused;
            return;
        }
        self.state = State::Live;
        if self.section == Section::Connections && snapshot.endpoints.state == SampleState::Ready {
            self.connections.clone_from(&snapshot.endpoints.data);
        }
        // Network and process workers have independent sample clocks.
        if let Some(sample) = &snapshot.traffic.data
            && Some(sample.target) == self.request().0
            && let Some(time) = snapshot.traffic.sampled_instant
            && self.traffic.back().is_none_or(|(last, _)| time > *last)
        {
            self.traffic_error = sample.rates.err();
            self.traffic.push_back((time, sample.rates.ok().flatten()));
            while self.traffic.len() > capacity.max(1) {
                self.traffic.pop_front();
            }
        }
        let Some(time) = snapshot.processes.sampled_instant else {
            return;
        };
        if self.history.back().is_some_and(|(last, _)| *last >= time) {
            return;
        }
        let metrics = row.metrics.as_deref().and_then(|m| m.profile.as_deref());
        self.history.push_back((
            time,
            [
                row.cpu_percent.map(|v| (v * 100.).round() as u64),
                Some(row.memory_bytes),
                metrics.and_then(|m| m.read_bps),
                metrics.and_then(|m| m.write_bps),
            ],
        ));
        while self.history.len() > capacity.max(1) {
            self.history.pop_front();
        }
        self.row = row.clone();
    }

    pub fn copy(&self) -> Option<String> {
        self.fields.get(*self.lines.get(self.cursor)?)?.clone()
    }

    fn switch_section(&mut self, section: Section) {
        if self.section == section {
            return;
        }
        self.section = section;
        self.revealed = false;
        self.cursor = 0;
        self.offset = 0;
        self.fields.clear();
        self.lines.clear();
        self.scroll = ScrollArea::default();
    }

    pub fn input<'a>(&'a self, shortcuts: &'a chrome::Shortcuts) -> crate::ui::PageInput<'a> {
        crate::ui::PageInput {
            scroll: Some(&self.scroll),
            regions: Some(&self.tabs),
            ..crate::ui::PageInput::new(shortcuts, crate::config::keys::Focus::Inspector)
        }
    }

    pub fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton, MouseEventKind};
        if event.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some((i, _)) =
                crate::ui::widgets::input::region(&self.tabs, event.column, event.row)
        {
            self.switch_section(self.tabs[i].1);
            return true;
        }
        let Some(hit) = self.scroll.hit(event, self.cursor) else {
            return false;
        };
        self.cursor = hit.index;
        self.offset = hit.offset;
        true
    }

    pub fn handle(&mut self, action: PageAction) {
        use PageAction::Processes;
        use ProcessAction::*;
        use Section::*;
        match action {
            Processes(Left | Right) => {
                self.switch_section(match (self.section, action == Processes(Right)) {
                    (Overview, true) | (Connections, false) => Performance,
                    (Performance, true) | (Overview, false) => Connections,
                    _ => Overview,
                });
            }
            Processes(Reveal) if self.section == Overview => {
                self.revealed = !self.revealed;
                self.fields.clear();
            }
            _ => {
                if let Some(index) =
                    selection::navigate(action, self.cursor, true, self.lines.len(), self.height)
                {
                    self.cursor = index;
                }
            }
        }
    }

    fn overview(&self) -> Vec<(&'static str, Option<String>)> {
        let r = &self.row;
        let metrics = r.metrics.as_deref();
        let profile = metrics.and_then(|m| m.profile.as_deref());
        vec![
            (tr("table.columns.name"), Some(r.name.clone())),
            ("PID", Some(r.key.pid.to_string())),
            (tr("inspector.parent"), r.parent.map(|p| p.to_string())),
            (
                tr("table.columns.user"),
                r.user.as_deref().map(str::to_owned),
            ),
            (
                tr("table.columns.status"),
                profile.map(|p| p.status.clone()),
            ),
            (
                tr("inspector.started"),
                (r.key.start_time != 0)
                    .then(|| local_time(r.key.start_time))
                    .flatten(),
            ),
            (tr("inspector.exe"), profile.and_then(|p| p.exe.clone())),
            (tr("inspector.cwd"), profile.and_then(|p| p.cwd.clone())),
            (
                tr("inspector.command"),
                profile
                    .filter(|_| self.revealed)
                    .and_then(|p| p.command.clone()),
            ),
        ]
    }

    fn performance(&self, width: usize) -> Vec<(&'static str, Option<String>)> {
        let labels = [
            "CPU",
            tr("table.columns.memory"),
            tr("performance.disk.read"),
            tr("performance.disk.write"),
            tr("inspector.tcp_receive"),
            tr("inspector.tcp_send"),
        ];
        labels
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let samples: Vec<_> = if i < 4 {
                    self.history
                        .iter()
                        .skip(self.history.len().saturating_sub(width))
                        .map(|(_, p)| p[i])
                        .collect()
                } else {
                    self.traffic
                        .iter()
                        .skip(self.traffic.len().saturating_sub(width))
                        .map(|(_, p)| p.map(|pair| pair[i - 4]))
                        .collect()
                };
                let latest = samples.last().copied().flatten().map_or_else(
                    || "—".to_owned(),
                    |v| match i {
                        0 => format!("{:.2}%", v as f64 / 100.),
                        1 => bytes(v),
                        _ => format!("{}/s", bytes(v)),
                    },
                );
                let peak = samples.iter().flatten().max().copied().unwrap_or(0).max(1);
                let plot: String = samples
                    .into_iter()
                    .map(|v| match v {
                        None => ' ',
                        Some(0) => '·',
                        Some(v) => ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█']
                            [(u128::from(v) * 7 / u128::from(peak)) as usize],
                    })
                    .collect();
                (label, Some(format!("{latest}  {plot}")))
            })
            .collect()
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        ctx: &PageCtx<'_>,
        shortcuts: &mut chrome::Shortcuts,
    ) {
        let [tabs, body, _, footer] = layout::regions(frame.area(), false);
        chrome::tabs(
            frame,
            tabs,
            Tab::Processes,
            ctx,
            format!("  PID {}  {}", self.row.key.pid, clean_name(&self.row.name)),
        );
        let [header, area] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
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
        let width = usize::from(area.width.saturating_sub(2));
        let fields = match self.section {
            Section::Overview => self.overview(),
            Section::Performance => self.performance(width.saturating_sub(24).max(4)),
            Section::Connections => self
                .connections
                .iter()
                .flat_map(|rows| rows.iter())
                .map(|r| {
                    (
                        r.protocol_label(),
                        Some(format!(
                            "{}  {}  {}",
                            r.local,
                            r.remote.map(|a| a.to_string()).unwrap_or_default(),
                            r.tcp_state.unwrap_or_default()
                        )),
                    )
                })
                .collect(),
        };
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
        status_bar::draw(frame, status, ctx.message, warning, String::new);
        shortcuts.draw(
            frame,
            footer,
            &[
                (B::Clear, tr("actions.back")),
                (B::SectionLeft, tr("inspector.title")),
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
        // The footer resets the shortcut map. Register only the visible command label.
        if let Some((line, len)) = command_button
            && let Some(y) = line.checked_sub(self.offset).filter(|&y| y < self.height)
        {
            shortcuts.add(
                Rect::new(area.x, area.y + y as u16, len.min(width) as u16, 1),
                B::Reveal,
            );
        }
    }
}

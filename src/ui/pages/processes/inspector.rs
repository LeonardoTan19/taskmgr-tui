mod fields;
mod view;

use super::ProcessAction;
use crate::{
    collect::{DomainView, SampleState, Snapshot},
    core::{EndpointRow, ProcessRow, ProcessTarget},
    ui::{
        PageAction,
        widgets::{
            entry_list::EntryList, input::Regions, scroll::ScrollArea, selection, shortcuts,
        },
    },
};
use ratatui::layout::Rect;
use std::{collections::VecDeque, time::Instant};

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
    traffic: VecDeque<(Instant, Option<crate::collect::traffic::TcpRates>)>,
    traffic_error: Option<crate::core::SourceError>,
    connections: DomainView<Vec<EndpointRow>>,
    endpoints: EntryList<EndpointRow>,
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
            connections: Default::default(),
            endpoints: Default::default(),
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
            self.connections.clone_from(&snapshot.endpoints);
            self.endpoints.update(&self.connections);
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
        if self.section == Section::Connections {
            return self
                .endpoints
                .selected(&self.connections)
                .map(EndpointRow::search_summary);
        }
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

    pub fn input<'a>(&'a self, shortcuts: &'a shortcuts::Shortcuts) -> crate::ui::PageInput<'a> {
        if self.section == Section::Connections && self.endpoints.position().1 > 0 {
            return crate::ui::PageInput {
                shortcuts,
                regions: Some(self),
                ..self
                    .endpoints
                    .input(crate::config::keys::Focus::Inspector, false)
            };
        }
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
        if self.section == Section::Connections {
            return self.endpoints.position().1 > 0 && self.endpoints.mouse(event);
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
            Processes(SectionPrevious | SectionNext) => {
                self.switch_section(match (self.section, action == Processes(SectionNext)) {
                    (Overview, true) | (Connections, false) => Performance,
                    (Performance, true) | (Overview, false) => Connections,
                    _ => Overview,
                });
            }
            Processes(Reveal) if self.section == Overview => {
                self.revealed = !self.revealed;
                self.fields.clear();
            }
            _ if self.section == Connections => {
                // Keep left/right for section switching even at the first row.
                if action != PageAction::Up || self.endpoints.position().0 > 1 {
                    self.endpoints.handle(action, &self.connections);
                }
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
}

impl Regions for Inspector {
    fn at(&self, x: u16, y: u16) -> Option<Rect> {
        self.tabs
            .at(x, y)
            .or_else(|| self.endpoints.header_at(x, y))
    }
}

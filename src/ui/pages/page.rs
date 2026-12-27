use super::performance::PerformanceAction;
use super::processes::ProcessAction;
use crate::{
    collect::{SampleState, Snapshot},
    core::{Change, ProcessRow},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    Filter(FilterAction),
    Copy,
    Toggle,
    Related,
    StartupDetail,
    Header,
    ColumnLeft,
    ColumnRight,
    Sort,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Processes(ProcessAction),
    Performance(PerformanceAction),
}

pub enum PageIntent {
    Copy(String),
    Terminate { tree: bool },
    Change(Change),
    Notice(&'static str),
}

impl PageIntent {
    pub(super) fn change(state: SampleState, target: Option<&Change>) -> Self {
        if state != SampleState::Ready {
            return Self::Notice(crate::i18n::tr("table.wait_for_refresh"));
        }
        match target {
            Some(change) => Self::Change(change.clone()),
            None => Self::Notice(crate::i18n::tr("table.cannot_toggle")),
        }
    }
}

#[derive(Clone, Copy)]
pub enum Dialog<'a> {
    Process(&'a ProcessRow, Option<usize>),
    Change(&'a Change),
}

pub struct PageCtx<'a> {
    pub sidebar_collapsed: bool,
    pub snapshot: &'a Snapshot,
    pub readonly: bool,
    pub message: Option<&'a str>,
    pub confirm: Option<Dialog<'a>>,
    pub recording: Option<&'a str>,
    pub termination: &'a str,
}

pub trait Page {
    fn input(&self) -> crate::ui::PageInput<'_>;
    fn mouse(&mut self, event: crossterm::event::MouseEvent) -> bool;
    fn render(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>) {
        self.on_snapshot(ctx);
        self.draw(frame, ctx);
    }
    fn on_snapshot(&mut self, _ctx: &PageCtx<'_>) {}
    fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent>;
    fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterAction {
    Begin,
    Edit(crate::ui::TextEdit),
    Apply,
    Cancel,
    Clear,
}

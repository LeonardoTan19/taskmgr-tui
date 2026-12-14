use super::performance::PerformanceAction;
use super::processes::ProcessAction;
use crate::{
    collect::Snapshot,
    core::{Change, ProcessRow},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    Filter(FilterAction),
    Toggle,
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
    Terminate { tree: bool },
    Change(Change),
    Notice(&'static str),
}

pub enum Dialog<'a> {
    Process(&'a ProcessRow, Option<usize>),
    Change(&'a Change),
}

pub struct PageCtx<'a> {
    pub snapshot: &'a Snapshot,
    pub readonly: bool,
    pub message: Option<&'a str>,
    pub confirm: Option<Dialog<'a>>,
    pub termination: &'a str,
}

pub trait Page {
    fn on_enter(&mut self, _ctx: &PageCtx<'_>) {}
    fn on_snapshot(&mut self, _ctx: &PageCtx<'_>) {}
    fn focus(&self) -> crate::config::keys::Focus;
    fn handle(&mut self, action: PageAction, ctx: &PageCtx<'_>) -> Option<PageIntent>;
    fn draw(&mut self, frame: &mut ratatui::Frame<'_>, ctx: &PageCtx<'_>);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterAction {
    Begin,
    Input(char),
    Erase,
    Apply,
    Cancel,
    Clear,
}

impl FilterAction {
    pub fn update(self, editing: &mut Option<String>, filter: &mut String) -> bool {
        match self {
            Self::Begin => *editing = Some(filter.clone()),
            Self::Input(c) => {
                if let Some(s) = editing {
                    s.push(c)
                }
            }
            Self::Erase => {
                if let Some(s) = editing {
                    s.pop();
                }
            }
            Self::Cancel => *editing = None,
            Self::Apply => {
                if let Some(s) = editing.take() {
                    *filter = s;
                    return true;
                }
            }
            Self::Clear if filter.is_empty() => return false,
            Self::Clear => {
                filter.clear();
                return true;
            }
        }
        false
    }
}

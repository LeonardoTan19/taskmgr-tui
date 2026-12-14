//! The application supplies the frame and owns all pending actions.
mod pages;

use crate::{collect::Snapshot, core::ProcessRow};
pub use pages::performance::PerformancePage;
pub use pages::processes::ProcessPage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

pub struct PageCtx<'a> {
    pub snapshot: &'a Snapshot,
    pub readonly: bool,
    pub message: Option<&'a str>,
    pub confirm: Option<&'a ProcessRow>,
    pub termination: &'a str,
}

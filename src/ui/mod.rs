//! The application supplies the frame and owns all pending actions.
mod pages;
pub use pages::{
    Pages, Tab,
    page::{Dialog, FilterAction, Page, PageAction, PageCtx, PageIntent},
    performance::PerformanceAction,
    processes::ProcessAction,
};
mod layout;
mod text;
pub mod theme;
mod widgets;

//! The application supplies the frame and owns all pending actions.
mod pages;
pub use pages::{
    Pages, Tab,
    page::{Dialog, FilterAction, Page, PageAction, PageCtx, PageIntent},
    performance::{PerformanceAction, chart_points},
    processes::{ProcessAction, ProcessSort, ProcessView},
};
mod layout;
mod text;
pub mod theme;
mod widgets;
pub use widgets::chrome::Control;

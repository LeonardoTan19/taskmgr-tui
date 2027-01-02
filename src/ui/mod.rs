//! The application supplies the frame and owns all pending actions.
mod pages;
pub(crate) use pages::{InputLayer, Route, SettingsIntent, SettingsPage};
pub use pages::{
    Pages, Tab,
    history::HistoryAction,
    page::{Dialog, FilterAction, Page, PageAction, PageCtx, PageIntent},
    performance::PerformanceAction,
    preview,
    processes::ProcessAction,
};
#[cfg(feature = "bench")]
pub use pages::{
    performance::chart_points,
    processes::{ProcessSort, ProcessView},
};
mod layout;
#[cfg(test)]
pub(crate) mod testing;
mod text;
pub mod theme;
mod widgets;
pub use widgets::editor::TextEdit;
pub use widgets::input::PageInput;
pub use widgets::shortcuts::Control;

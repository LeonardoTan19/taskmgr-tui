//! The application supplies the frame and owns all pending actions.
mod pages;
pub use pages::{
    Pages, Tab,
    page::{Dialog, Page, PageAction, PageCtx, PageIntent},
};
mod text;
pub mod theme;

//! Read-only History page state and UI rendering.
//! This module only consumes read-only history DTOs (`HistoryStatus`,
//! `QueryRequest`, `QueryResponse`) and never accesses SQLite directly.
mod state;
#[cfg(test)]
mod tests;
mod view;

pub use state::{HistoryAction, HistoryPage};

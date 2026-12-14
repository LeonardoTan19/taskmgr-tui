use std::sync::{Arc, Weak};

use crate::{
    collect::Snapshot,
    core::{ProcessKey, ProcessRow, ProcessTarget},
    ui::PageAction,
};

#[derive(Default)]
pub struct ProcessPage {
    rows: Option<Weak<Vec<ProcessRow>>>,
    selection: Option<(ProcessKey, Option<ProcessTarget>)>,
    cursor: usize,
    offset: usize,
    height: usize,
    pub(super) confirm_visible: bool,
}

fn identity(row: &ProcessRow) -> (ProcessKey, Option<ProcessTarget>) {
    (row.key, row.target)
}

impl ProcessPage {
    pub fn on_snapshot(&mut self, snapshot: &Snapshot) {
        let Some(rows) = &snapshot.processes.data else {
            return;
        };
        let weak = Arc::downgrade(rows);
        if self.rows.as_ref().is_some_and(|old| weak.ptr_eq(old)) {
            return;
        }
        let initial = self.rows.replace(weak).is_none();
        self.cursor = self.cursor.min(rows.len().saturating_sub(1));
        if initial {
            self.selection = rows.first().map(identity);
        } else if let Some(selected) = self.selection {
            // On exit or PID reuse, keep the scroll position without silently
            // selecting the next process for destructive actions.
            match rows.iter().position(|row| identity(row) == selected) {
                Some(index) => self.cursor = index,
                None => self.selection = None,
            }
        }
    }

    pub fn selected<'a>(&self, snapshot: &'a Snapshot) -> Option<&'a ProcessRow> {
        let row = snapshot.processes.data.as_ref()?.get(self.cursor)?;
        (self.selection == Some(identity(row))).then_some(row)
    }

    pub fn handle(&mut self, action: PageAction) {
        let Some(rows) = self.rows.as_ref().and_then(Weak::upgrade) else {
            return;
        };
        let last = rows.len().saturating_sub(1);
        let page = self.height.max(1);
        self.cursor = match action {
            PageAction::Home => 0,
            PageAction::End => last,
            _ if self.selection.is_none() => self.cursor,
            PageAction::Up => self.cursor.saturating_sub(1),
            PageAction::Down => self.cursor.saturating_add(1).min(last),
            PageAction::PageUp => self.cursor.saturating_sub(page),
            PageAction::PageDown => self.cursor.saturating_add(page).min(last),
        };
        self.selection = rows.get(self.cursor).map(identity);
    }

    pub fn confirm_visible(&self) -> bool {
        self.confirm_visible
    }

    pub(super) fn viewport(&mut self, len: usize, height: usize) -> (usize, Option<usize>) {
        self.height = height;
        self.offset = self
            .offset
            .min(self.cursor)
            .max((self.cursor + 1).saturating_sub(height))
            .min(len.saturating_sub(height));
        (
            self.offset,
            self.selection.map(|_| self.cursor - self.offset),
        )
    }
}

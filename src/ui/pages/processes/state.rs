use super::tree::{Sort, View, Visible};
use crate::core::process_tree::ProcessTree;
use std::sync::{Arc, Weak};

use crate::{
    collect::Snapshot,
    core::{ProcessKey, ProcessRow, ProcessTarget},
    ui::PageAction,
};

pub(super) type Identity = (ProcessKey, Option<ProcessTarget>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessAction {
    Tree,
    Header,
    Left,
    Right,
    Sort,
    Fold,
    Detail,
    Descendants,
    Clear,
    Kill,
    KillTree,
}

#[derive(Default)]
pub struct ProcessPage {
    pub(super) view: View,
    pub(super) header: Option<usize>,
    pub(super) last_column: usize,
    pub(super) visible: Vec<Visible>,
    pub(in crate::ui) editing: Option<String>,
    pub(super) detail: bool,
    tree: ProcessTree,
    rows: Option<Weak<Vec<ProcessRow>>>,
    selection: Option<(ProcessKey, Option<ProcessTarget>)>,
    cursor: usize,
    offset: usize,
    height: usize,
    pub(super) confirm_visible: bool,
}

pub(super) fn identity(row: &ProcessRow) -> Identity {
    (row.key, row.target)
}

impl ProcessPage {
    pub fn on_snapshot(&mut self, snapshot: &Snapshot) {
        let Some(rows) = &snapshot.processes.data else {
            *self = Self::default();
            return;
        };
        let weak = Arc::downgrade(rows);
        if self.rows.as_ref().is_some_and(|old| weak.ptr_eq(old)) {
            return;
        }
        let initial = self.rows.replace(weak).is_none();
        self.tree = ProcessTree::new(rows);
        let mut retained = std::collections::HashSet::new();
        for row in rows.iter() {
            if self.view.collapsed.contains(&identity(row)) {
                retained.insert(identity(row));
            }
        }
        self.view.collapsed = retained;
        self.rebuild(rows, initial);
    }

    fn rebuild(&mut self, rows: &[ProcessRow], select_first: bool) {
        self.visible = self.view.flatten(rows, &self.tree);
        self.cursor = self.cursor.min(self.visible.len().saturating_sub(1));
        if select_first {
            // Ancestors are shown for context and may be unrelated to the query.
            self.cursor = self.visible.iter().position(|v| v.matched).unwrap_or(0);
            self.selection = self
                .visible
                .get(self.cursor)
                .map(|v| identity(&rows[v.index]));
            self.detail &= self.selection.is_some();
        } else if let Some(selected) = self.selection {
            match self
                .visible
                .iter()
                .position(|v| identity(&rows[v.index]) == selected)
            {
                Some(i) => self.cursor = i,
                None => {
                    self.selection = None;
                    self.detail = false;
                }
            }
        }
    }

    pub fn targets(&self, snapshot: &Snapshot, tree: bool) -> Option<Vec<ProcessTarget>> {
        let root = self.selected(snapshot)?;
        if !tree {
            return Some(vec![root.target?]);
        }
        let rows = snapshot.processes.data.as_ref()?;
        // Reverse preorder puts descendants before their parents.
        self.tree
            .subtree(self.visible[self.cursor].index)
            .into_iter()
            .rev()
            .map(|i| rows[i].target)
            .collect()
    }

    pub fn selected<'a>(&self, snapshot: &'a Snapshot) -> Option<&'a ProcessRow> {
        if self.header.is_some() {
            return None;
        }
        let rows = snapshot.processes.data.as_ref()?;
        if !self.rows.as_ref()?.ptr_eq(&Arc::downgrade(rows)) {
            return None;
        }
        let row = rows.get(self.visible.get(self.cursor)?.index)?;
        (self.selection == Some(identity(row))).then_some(row)
    }

    pub fn handle(&mut self, action: PageAction) {
        let Some(rows) = self.rows.as_ref().and_then(Weak::upgrade) else {
            return;
        };
        if let PageAction::Filter(edit) = action {
            self.header = None;
            if edit.update(&mut self.editing, &mut self.view.filter) {
                self.rebuild(&rows, true);
            }
            return;
        }
        if let Some(column) = self.header {
            use PageAction::Processes;
            use ProcessAction::*;
            match action {
                Processes(Left) => self.header = Some(column.saturating_sub(1)),
                Processes(Right) => self.header = Some((column + 1).min(self.last_column)),
                Processes(Sort) => {
                    let sort = super::tree::Sort::COLUMNS[column];
                    self.view.reversed = self.view.sort == sort && !self.view.reversed;
                    self.view.sort = sort;
                    self.rebuild(&rows, false);
                }
                Processes(Clear | Header) => self.header = None,
                PageAction::Down | PageAction::Home | PageAction::End => {
                    self.header = None;
                    self.cursor = if action == PageAction::End {
                        self.visible.len().saturating_sub(1)
                    } else {
                        0
                    };
                    self.selection = self
                        .visible
                        .get(self.cursor)
                        .map(|v| identity(&rows[v.index]));
                }
                _ => {}
            }
            return;
        }
        if action == PageAction::Processes(ProcessAction::Header)
            || (action == PageAction::Up && self.cursor == 0 && self.selection.is_some())
        {
            self.header = Some(if action == PageAction::Up {
                0
            } else {
                Sort::COLUMNS
                    .iter()
                    .position(|&s| s == self.view.sort)
                    .unwrap_or(0)
                    .min(self.last_column)
            });
            self.detail = false;
            self.offset = 0;
            return;
        }
        if let PageAction::Processes(action) = action {
            use ProcessAction::*;
            match action {
                Tree => self.view.tree = !self.view.tree,
                Header | Sort | Left | Right => return,
                Descendants => self.view.descendants = !self.view.descendants,
                Fold => {
                    let Some(id) = self.selection else { return };
                    if !self.view.tree
                        || !self.view.filter.is_empty()
                        || self.tree.children[self.visible[self.cursor].index].is_empty()
                    {
                        return;
                    }
                    if !self.view.collapsed.remove(&id) {
                        self.view.collapsed.insert(id);
                    }
                }
                Detail => {
                    self.detail = !self.detail && self.selection.is_some();
                    return;
                }
                Clear => {
                    self.view.filter.clear();
                    self.detail = false;
                }
                Kill | KillTree => return,
            }
            self.rebuild(&rows, false);
            return;
        }
        let last = self.visible.len().saturating_sub(1);
        let page = self.height.max(1);
        self.cursor = match action {
            PageAction::Processes(_) => unreachable!(),
            PageAction::Filter(_) | PageAction::Toggle | PageAction::Performance(_) => return,
            PageAction::Home => 0,
            PageAction::End => last,
            _ if self.selection.is_none() => self.cursor,
            PageAction::Up => self.cursor.saturating_sub(1),
            PageAction::Down => self.cursor.saturating_add(1).min(last),
            PageAction::PageUp => self.cursor.saturating_sub(page),
            PageAction::PageDown => self.cursor.saturating_add(page).min(last),
        };
        self.selection = self
            .visible
            .get(self.cursor)
            .map(|v| identity(&rows[v.index]));
    }

    pub fn confirm_visible(&self) -> bool {
        self.confirm_visible
    }

    pub(super) fn viewport(&mut self, len: usize, height: usize) -> (usize, Option<usize>) {
        self.height = height;
        if self.header.is_some() {
            self.offset = 0;
            return (0, None);
        }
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

use super::tree::{COLUMNS, View, Visible};
use crate::config::ProcessMode;
use crate::core::process_tree::ProcessTree;
use std::cell::OnceCell;
use std::sync::{Arc, Weak};

use crate::{
    collect::Snapshot,
    core::{ProcessKey, ProcessRow, ProcessTarget},
    ui::PageAction,
};

pub(super) type Identity = (ProcessKey, Option<u64>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessAction {
    Tree,
    Header,
    Left,
    Right,
    Sort,
    Fold,
    FoldAll,
    Detail,
    Inspect,
    Reveal,
    Copy,
    Descendants,
    Clear,
    Kill,
    KillTree,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    Process(Identity),
    Group(Identity),
}

#[derive(Default)]
pub struct ProcessPage {
    pub(super) view: View,
    pub(super) header: Option<usize>,
    pub(super) last_column: usize,
    pub(super) visible: Vec<Visible>,
    pub(super) matches: usize,
    pub(super) detail: bool,
    pub(super) inspector: Option<Box<super::inspector::Inspector>>,
    pub history_points: Option<usize>,
    pub(super) returning: bool,
    tree: OnceCell<ProcessTree>,
    rows: Option<Weak<Vec<ProcessRow>>>,
    selection: Option<Selection>,
    cursor: usize,
    offset: usize,
    height: usize,
    pub(super) shortcuts: crate::ui::widgets::chrome::Shortcuts,
    pub(super) scroll: crate::ui::widgets::scroll::ScrollArea,
    pub(super) table: ratatui::layout::Rect,
    pub(super) confirm_visible: bool,
}

pub(super) fn identity(row: &ProcessRow) -> Identity {
    (row.key, row.instance)
}

impl Visible {
    fn selection(&self, rows: &[ProcessRow]) -> Selection {
        let id = identity(&rows[self.index]);
        if self.group.is_some() {
            Selection::Group(id)
        } else {
            Selection::Process(id)
        }
    }
}

impl ProcessPage {
    pub(in crate::ui::pages) fn for_owner(pid: u32) -> Self {
        let mut page = Self {
            returning: true,
            ..Self::default()
        };
        page.view.filter.set(format!("pid={pid}"));
        page
    }

    pub fn applications(&self) -> bool {
        self.view.mode == ProcessMode::Apps
    }

    pub fn set_mode(&mut self, mode: ProcessMode) {
        self.view.mode = mode;
        if let Some(rows) = self.rows.as_ref().and_then(Weak::upgrade) {
            self.rebuild(&rows, false);
        }
    }

    pub(super) fn on_group(&self) -> bool {
        matches!(self.selection, Some(Selection::Group(_)))
    }

    pub fn on_snapshot(&mut self, snapshot: &Snapshot) {
        if let Some(page) = &mut self.inspector {
            page.update(snapshot, self.history_points.unwrap_or(300));
            return;
        }
        let Some(rows) = &snapshot.processes.data else {
            // A tab switch can briefly leave the frame without data. Keep the
            // selection identity, but never use indices from the old frame.
            self.rows = None;
            self.visible.clear();
            self.matches = 0;
            self.tree.take();
            return;
        };
        let weak = Arc::downgrade(rows);
        if self.rows.as_ref().is_some_and(|old| weak.ptr_eq(old)) {
            return;
        }
        let initial = self.rows.replace(weak).is_none() && self.selection.is_none();
        self.tree.take();
        let mut retained = std::collections::HashSet::new();
        for row in rows.iter() {
            if self.view.collapsed.contains(&identity(row)) {
                retained.insert(identity(row));
            }
        }
        self.view.collapsed = retained;
        if !self.view.folded_apps.is_empty() {
            let live: std::collections::HashSet<_> = rows.iter().map(identity).collect();
            self.view.folded_apps.retain(|id| live.contains(id));
        }
        self.rebuild(rows, initial);
        if initial && self.returning {
            self.selection = None;
            if let Some(index) = self.visible.iter().position(|v| !rows[v.index].exited) {
                self.select(index, rows);
            }
            self.detail = self.selection.is_some();
        }
    }

    fn rebuild(&mut self, rows: &[ProcessRow], select_first: bool) {
        self.visible = self.view.flatten(rows, &self.tree);
        self.matches = if self.view.filter.is_empty() || self.view.mode == ProcessMode::List {
            self.visible.len()
        } else {
            self.visible.iter().filter(|row| row.matched).count()
        };
        self.cursor = self.cursor.min(self.visible.len().saturating_sub(1));
        if select_first {
            // Ancestors are shown for context and may be unrelated to the query.
            self.cursor = self.visible.iter().position(|v| v.matched).unwrap_or(0);
            self.selection = self.visible.get(self.cursor).map(|v| v.selection(rows));
            self.detail &= self.selection.is_some();
        } else if let Some(selected) = self.selection {
            match self
                .visible
                .iter()
                .position(|v| v.selection(rows) == selected)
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
            return Some(vec![root.target()?]);
        }
        let rows = snapshot.processes.data.as_ref()?;
        // Reverse preorder puts descendants before their parents.
        self.tree
            .get_or_init(|| ProcessTree::new(rows))
            .subtree(self.visible[self.cursor].index)
            .into_iter()
            .rev()
            .map(|i| rows[i].target())
            .collect()
    }

    pub fn selected<'a>(&self, snapshot: &'a Snapshot) -> Option<&'a ProcessRow> {
        if let Some(page) = &self.inspector {
            return page.live(snapshot);
        }
        if self.header.is_some() {
            return None;
        }
        let rows = snapshot.processes.data.as_ref()?;
        if !self.rows.as_ref()?.ptr_eq(&Arc::downgrade(rows)) {
            return None;
        }
        let row = rows.get(self.visible.get(self.cursor)?.index)?;
        (self.selection == Some(Selection::Process(identity(row)))).then_some(row)
    }

    pub(super) fn pointer(&mut self, event: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton, MouseEventKind};
        if let Some(page) = &mut self.inspector {
            return page.mouse(event);
        }
        let Some(rows) = self.rows.as_ref().and_then(Weak::upgrade) else {
            return false;
        };
        if event.kind == MouseEventKind::Down(MouseButton::Left) && event.row == self.table.y {
            let Some(column) = super::view::column_at(self.table, self.last_column, event.column)
            else {
                return false;
            };
            self.header = None;
            self.sort_by(column, &rows);
            return true;
        }
        let Some(hit) = self.scroll.hit(event, self.cursor) else {
            return false;
        };
        self.header = None;
        self.offset = hit.offset;
        self.select(hit.index, &rows);
        let row = &self.visible[hit.index];
        if hit.clicked
            && matches!(row.marker, "▸ " | "▾ ")
            && usize::from(event.column)
                == usize::from(self.table.x) + 2 + super::view::indent(self.table, row.depth)
        {
            self.handle(PageAction::Processes(ProcessAction::Fold));
        }
        true
    }

    fn sort_by(&mut self, column: usize, rows: &[ProcessRow]) {
        let sort = COLUMNS[column].field;
        self.view.reversed = self.view.sort == sort && !self.view.reversed;
        self.view.sort = sort;
        self.rebuild(rows, false);
    }

    pub fn inspecting(&self) -> bool {
        self.inspector.is_some()
    }

    pub fn close_inspector(&mut self) {
        self.inspector = None;
    }

    pub fn inspection(&self) -> (Option<ProcessTarget>, bool) {
        self.inspector
            .as_ref()
            .map_or((None, false), |page| page.request())
    }

    pub fn handle(&mut self, action: PageAction) {
        if let Some(page) = &mut self.inspector {
            if action == PageAction::Processes(ProcessAction::Clear) {
                self.close_inspector();
            } else {
                page.handle(action);
            }
            return;
        }
        let Some(rows) = self.rows.as_ref().and_then(Weak::upgrade) else {
            return;
        };
        if let PageAction::Filter(edit) = action {
            self.header = None;
            if self.view.filter.update(edit) {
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
                Processes(Sort) => self.sort_by(column, &rows),
                Processes(Clear | Header) => self.header = None,
                PageAction::Down | PageAction::Home | PageAction::End => {
                    self.header = None;
                    self.cursor = if action == PageAction::End {
                        self.visible.len().saturating_sub(1)
                    } else {
                        0
                    };
                    self.selection = self.visible.get(self.cursor).map(|v| v.selection(&rows));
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
                COLUMNS
                    .iter()
                    .position(|c| c.field == self.view.sort)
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
                Tree => {
                    self.view.mode = match self.view.mode {
                        ProcessMode::List => ProcessMode::Tree,
                        ProcessMode::Tree if cfg!(windows) => ProcessMode::Apps,
                        _ => ProcessMode::List,
                    }
                }
                Header | Sort | Left | Right => return,
                Descendants => self.view.descendants = !self.view.descendants,
                Fold | FoldAll if self.applications() => {
                    if !self.view.filter.is_empty() {
                        return;
                    }
                    let folded = &mut self.view.folded_apps;
                    if action == Fold {
                        let Some(Selection::Group(id)) = self.selection else {
                            return;
                        };
                        if !folded.remove(&id) {
                            folded.insert(id);
                        }
                    } else if folded.is_empty() {
                        folded.extend(
                            self.visible
                                .iter()
                                .filter(|v| v.group.is_some())
                                .map(|v| identity(&rows[v.index])),
                        );
                    } else {
                        folded.clear();
                    }
                }
                Fold => {
                    let Some(Selection::Process(id)) = self.selection else {
                        return;
                    };
                    if self.view.mode != ProcessMode::Tree
                        || !self.view.filter.is_empty()
                        || self.tree.get_or_init(|| ProcessTree::new(&rows)).children
                            [self.visible[self.cursor].index]
                            .is_empty()
                    {
                        return;
                    }
                    if !self.view.collapsed.remove(&id) {
                        self.view.collapsed.insert(id);
                    }
                }
                FoldAll => {
                    if self.view.mode != ProcessMode::Tree || !self.view.filter.is_empty() {
                        return;
                    }
                    if self.view.collapsed.is_empty() {
                        let tree = self.tree.get_or_init(|| ProcessTree::new(&rows));
                        for (i, children) in tree.children.iter().enumerate() {
                            if !children.is_empty() {
                                self.view.collapsed.insert(identity(&rows[i]));
                            }
                        }
                    } else {
                        self.view.collapsed.clear();
                    }
                }
                Inspect => {
                    if let Some(Selection::Process(id)) = self.selection
                        && let Some(row) = rows.iter().find(|r| identity(r) == id)
                    {
                        self.inspector = Some(Box::new(super::inspector::Inspector::new(row)));
                    }
                    return;
                }
                Copy | Reveal => return,
                Detail => {
                    self.detail = !self.detail && self.selection.is_some() && !self.on_group();
                    return;
                }
                Clear => {
                    self.view.filter.update(crate::ui::FilterAction::Clear);
                    self.detail = false;
                }
                Kill | KillTree => return,
            }
            self.rebuild(&rows, false);
            return;
        }
        let Some(index) = crate::ui::widgets::selection::navigate(
            action,
            self.cursor,
            self.selection.is_some(),
            self.visible.len(),
            self.height,
        ) else {
            return;
        };
        self.select(index, &rows);
    }

    fn select(&mut self, index: usize, rows: &[ProcessRow]) {
        self.cursor = index;
        if self.visible.get(index).is_some_and(|v| v.group.is_some()) {
            self.detail = false;
        }
        self.selection = self.visible.get(self.cursor).map(|v| v.selection(rows));
    }

    pub(super) fn viewport(&mut self, len: usize, height: usize) -> (usize, Option<usize>) {
        self.height = height;
        if len == 0 {
            return (0, None);
        }
        if self.header.is_some() {
            self.offset = 0;
            return (0, None);
        }
        self.offset = crate::ui::widgets::selection::offset(self.offset, self.cursor, len, height);
        (
            self.offset,
            self.selection.map(|_| self.cursor - self.offset),
        )
    }

    #[cfg(test)]
    pub(super) fn has_tree(&self) -> bool {
        self.tree.get().is_some()
    }
}

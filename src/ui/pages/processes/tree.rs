use super::state::{Identity, identity};
use crate::core::{ProcessRow, process_tree::ProcessTree};
use crate::i18n::tr;
use std::collections::HashSet;

use crate::config::ProcessMode;
pub use crate::core::ProcessField as Sort;
use ratatui::layout::{
    Constraint,
    Constraint::{Fill, Length},
};

#[derive(Clone, Copy)]
pub(super) struct Column {
    pub field: Sort,
    pub label: fn() -> &'static str,
    pub width: Constraint,
    pub min_width: u16,
}

impl Column {
    const fn sized(self, width: u16) -> Self {
        Self {
            width: Length(width),
            ..self
        }
    }

    const fn new(
        field: Sort,
        label: fn() -> &'static str,
        width: Constraint,
        min_width: u16,
    ) -> Self {
        Self {
            field,
            label,
            width,
            min_width,
        }
    }
}

const NAME: Column = Column::new(Sort::Name, || tr("table.columns.name"), Fill(1), 0);
const PID: Column = Column::new(Sort::Pid, || "PID", Length(10), 0);
const CPU: Column = Column::new(Sort::Cpu, || "CPU", Length(7), 32);
pub(super) const MEMORY: Column =
    Column::new(Sort::Memory, || tr("table.columns.memory"), Length(11), 46);
const USER: Column = Column::new(Sort::User, || tr("table.columns.user"), Length(16), 64);
const DISK: Column = Column::new(Sort::Disk, || tr("table.columns.disk"), Length(13), 80);
const NETWORK: Column = Column::new(
    Sort::Network,
    || tr("table.columns.network"),
    Length(13),
    80,
);
const COLUMNS: &[Column] = &[NAME, PID, CPU, MEMORY, USER, DISK, NETWORK];

// Narrow the user column before dropping the two rates together.
pub(super) fn columns(width: u16, desktop: bool) -> &'static [Column] {
    if (DISK.min_width..90).contains(&width) {
        const COMPACT: &[Column] = &[NAME, PID, CPU, MEMORY, USER.sized(8), DISK, NETWORK];
        const DESKTOP: &[Column] = &[NAME, PID, USER.sized(8), CPU, MEMORY, DISK, NETWORK];
        return if desktop { DESKTOP } else { COMPACT };
    }
    if !desktop || width < USER.min_width {
        return &COLUMNS[..COLUMNS.partition_point(|c| c.min_width <= width)];
    }
    if width >= 102 {
        const FULL: &[Column] = &[
            NAME,
            PID,
            USER,
            CPU.sized(12),
            MEMORY.sized(15),
            DISK,
            NETWORK,
        ];
        FULL
    } else if width >= 90 {
        &[NAME, PID, USER, CPU, MEMORY, DISK, NETWORK]
    } else if width >= 78 {
        const WIDE: &[Column] = &[NAME, PID, USER, CPU.sized(12), MEMORY.sized(15)];
        WIDE
    } else {
        &[NAME, PID, USER, CPU, MEMORY]
    }
}

pub struct Visible {
    pub group: Option<Box<super::apps::Summary>>,
    pub matched: bool,
    pub index: usize,
    pub depth: usize,
    pub marker: &'static str,
}

#[derive(Default)]
pub struct View {
    pub mode: ProcessMode,
    pub folded_apps: HashSet<Identity>,
    pub sort: Sort,
    pub reversed: bool,
    pub filter: crate::ui::widgets::filter::FilterState<ProcessRow>,
    pub descendants: bool,
    pub collapsed: HashSet<Identity>,
}

impl View {
    pub fn sort_label(&self) -> String {
        format!(
            "{}{}",
            COLUMNS
                .iter()
                .find(|c| c.field == self.sort)
                .map_or_else(|| self.sort.id(), |c| (c.label)()),
            if self.sort.descending(self.reversed) {
                "↓"
            } else {
                "↑"
            }
        )
    }
    pub(super) fn compare(&self, a: &ProcessRow, b: &ProcessRow) -> std::cmp::Ordering {
        self.sort.compare(a, b, self.reversed)
    }
    pub fn flatten(
        &self,
        rows: &[ProcessRow],
        tree: &std::cell::OnceCell<ProcessTree>,
    ) -> Vec<Visible> {
        let filter = &self.filter;
        let matches_row = |r: &ProcessRow| filter.matches(r);
        let compare = |&i: &usize, &j: &usize| self.compare(&rows[i], &rows[j]);
        if self.mode == ProcessMode::Apps {
            return self.apps(rows);
        }
        if self.mode == ProcessMode::List {
            let mut indices: Vec<_> = (0..rows.len()).filter(|&i| matches_row(&rows[i])).collect();
            indices.sort_unstable_by(compare);
            return indices
                .into_iter()
                .map(|index| Visible {
                    group: None,
                    index,
                    matched: true,
                    depth: 0,
                    marker: "",
                })
                .collect();
        }
        let tree = tree.get_or_init(|| ProcessTree::new(rows));
        let matches: Vec<_> = rows.iter().map(matches_row).collect();
        let mut keep = matches.clone();
        if !filter.is_empty() {
            for &root in &tree.roots {
                let order = tree.subtree(root);
                if self.descendants {
                    for &i in &order {
                        if keep[i] {
                            for &child in &tree.children[i] {
                                keep[child] = true;
                            }
                        }
                    }
                }
                for i in order.into_iter().rev() {
                    keep[i] |= tree.children[i].iter().any(|&child| keep[child]);
                }
            }
        }
        let mut stack = vec![];
        let push = |stack: &mut Vec<(usize, usize)>, siblings: &[usize], depth| {
            let start = stack.len();
            stack.extend(siblings.iter().filter(|&&i| keep[i]).map(|&i| (i, depth)));
            stack[start..].sort_unstable_by(|a, b| compare(&b.0, &a.0));
        };
        push(&mut stack, &tree.roots, 0);
        let mut result = vec![];
        while let Some((index, depth)) = stack.pop() {
            let children = &tree.children[index];
            let marker = if children.is_empty() {
                "  "
            } else if filter.is_empty() && self.collapsed.contains(&identity(&rows[index])) {
                "▸ "
            } else {
                push(&mut stack, children, depth + 1);
                "▾ "
            };
            result.push(Visible {
                group: None,
                matched: matches[index],
                index,
                depth,
                marker,
            });
        }
        result
    }
}

use super::state::{Identity, identity};
use crate::core::{ProcessRow, process_tree::ProcessTree};
use crate::i18n::tr;
use std::collections::HashSet;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Pid,
    Cpu,
    Memory,
    Name,
    User,
}

impl Sort {
    pub const COLUMNS: [Self; 5] = [Self::Name, Self::Pid, Self::Cpu, Self::Memory, Self::User];
    pub fn name(self) -> &'static str {
        match self {
            Self::Name => tr("column.name"),
            Self::User => tr("column.user"),
            Self::Pid => "PID",
            Self::Cpu => "CPU",
            Self::Memory => tr("column.memory"),
        }
    }
    pub fn descending(self, reversed: bool) -> bool {
        matches!(self, Self::Cpu | Self::Memory) ^ reversed
    }
}

pub struct Visible {
    pub matched: bool,
    pub index: usize,
    pub depth: usize,
    pub marker: &'static str,
}

#[derive(Default)]
pub struct View {
    pub tree: bool,
    pub sort: Sort,
    pub reversed: bool,
    pub filter: crate::ui::widgets::filter::Filter,
    pub descendants: bool,
    pub collapsed: HashSet<Identity>,
}

impl View {
    pub fn sort_label(&self) -> String {
        format!(
            "{}{}",
            self.sort.name(),
            if self.sort.descending(self.reversed) {
                "↓"
            } else {
                "↑"
            }
        )
    }
    pub fn flatten(
        &self,
        rows: &[ProcessRow],
        tree: &std::cell::OnceCell<ProcessTree>,
    ) -> Vec<Visible> {
        let filter = self.filter.query.to_lowercase();
        let numeric = filter.bytes().all(|b| b.is_ascii_digit());
        let contains = |text: &str| {
            if text.is_ascii() {
                text.as_bytes()
                    .windows(filter.len())
                    .any(|part| part.eq_ignore_ascii_case(filter.as_bytes()))
            } else {
                text.to_lowercase().contains(&filter)
            }
        };
        let matches_row = |r: &ProcessRow| {
            filter.is_empty()
                || contains(&r.name)
                || (numeric && r.key.pid.to_string().contains(&filter))
                || r.user.as_deref().is_some_and(contains)
        };
        let compare = |&i: &usize, &j: &usize| {
            let (a, b) = (&rows[i], &rows[j]);
            if self.sort == Sort::Cpu && a.cpu_percent.is_some() != b.cpu_percent.is_some() {
                return b.cpu_percent.is_some().cmp(&a.cpu_percent.is_some());
            }
            if self.sort == Sort::User && a.user.is_some() != b.user.is_some() {
                return b.user.is_some().cmp(&a.user.is_some());
            }
            let order = match self.sort {
                Sort::Pid => a.key.pid.cmp(&b.key.pid),
                Sort::Cpu => b
                    .cpu_percent
                    .partial_cmp(&a.cpu_percent)
                    .unwrap_or(std::cmp::Ordering::Equal),
                Sort::Memory => b.memory_bytes.cmp(&a.memory_bytes),
                Sort::Name => a.name.cmp(&b.name),
                Sort::User => a.user.cmp(&b.user),
            };
            (if self.reversed {
                order.reverse()
            } else {
                order
            })
            .then_with(|| a.key.pid.cmp(&b.key.pid))
        };
        if !self.tree {
            let mut indices: Vec<_> = (0..rows.len()).filter(|&i| matches_row(&rows[i])).collect();
            indices.sort_unstable_by(compare);
            return indices
                .into_iter()
                .map(|index| Visible {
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
                matched: matches[index],
                index,
                depth,
                marker,
            });
        }
        result
    }
}

use super::{
    state::identity,
    tree::{Sort, View, Visible},
};
use crate::core::{Application, ProcessRow};
use std::collections::HashMap;

pub struct Summary {
    pub row: ProcessRow,
    pub count: usize,
    pub partial: Vec<Sort>,
}

fn metadata(row: &ProcessRow) -> Option<&Application> {
    row.instance?;
    let app = row.metrics.as_ref()?.application.as_ref()?;
    (!row.exited && !app.owner_sid.is_empty()).then_some(app)
}

// Each row gets at most one root. Only the native creation time establishes
// parent order, even when two processes started during the same second.
fn roots(rows: &[ProcessRow]) -> Vec<Option<usize>> {
    let mut by_pid = HashMap::new();
    let mut windows = HashMap::new();
    let mut order: Vec<_> = (0..rows.len()).collect();
    order.sort_unstable_by_key(|&i| (rows[i].instance, rows[i].key.pid));
    for &i in &order {
        let row = &rows[i];
        by_pid.insert(row.key.pid, i);
        if let Some(app) = metadata(row)
            && app.window
            && let Some(id) = &app.id
        {
            windows.entry((&app.owner_sid, id)).or_insert(i);
        }
    }
    let mut roots = vec![None; rows.len()];
    for i in order {
        let row = &rows[i];
        let Some(app) = metadata(row) else { continue };
        roots[i] = if let Some(id) = &app.id {
            // A conflicting explicit identity blocks inheritance.
            windows.get(&(&app.owner_sid, id)).copied()
        } else if app.window {
            Some(i)
        } else {
            row.parent.and_then(|pid| {
                let parent = *by_pid.get(&pid)?;
                let p = &rows[parent];
                (p.instance? < row.instance? && metadata(p)?.owner_sid == app.owner_sid)
                    .then_some(roots[parent])
                    .flatten()
            })
        };
    }
    roots
}

impl View {
    pub(super) fn apps(&self, rows: &[ProcessRow]) -> Vec<Visible> {
        let filter = &self.filter;
        let roots = roots(rows);
        let mut members = vec![Vec::new(); rows.len()];
        for (i, root) in roots.iter().enumerate() {
            if let Some(root) = root {
                members[*root].push(i);
            }
        }
        let mut top = Vec::new();
        for (i, children) in members.iter_mut().enumerate() {
            let mut item = Visible {
                index: i,
                depth: 0,
                marker: "",
                matched: true,
                group: None,
            };
            if children.is_empty() {
                if roots[i].is_none() && filter.matches(&rows[i]) {
                    top.push(item);
                }
                continue;
            }
            let count = children.len();
            let mut total = rows[i].clone();
            total.can_terminate = false;
            total.instance = None;
            total.cpu_percent = None;
            total.memory_bytes = 0;
            let mut partial = Vec::new();
            let mut metrics = crate::core::ProcessMetrics::default();
            for &child in children.iter() {
                let row = &rows[child];
                if let Some(cpu) = row.cpu_percent {
                    *total.cpu_percent.get_or_insert(0.) += cpu;
                } else if !partial.contains(&Sort::Cpu) {
                    partial.push(Sort::Cpu);
                }
                for (field, sum, value) in [
                    (
                        Sort::Disk,
                        &mut metrics.disk_bps,
                        row.metrics.as_ref().and_then(|m| m.disk_bps),
                    ),
                    (
                        Sort::Network,
                        &mut metrics.network_bps,
                        row.metrics.as_ref().and_then(|m| m.network_bps),
                    ),
                ] {
                    if let Some(v) = value {
                        *sum = Some(sum.unwrap_or(0).saturating_add(v));
                    } else if !partial.contains(&field) {
                        partial.push(field);
                    }
                }
                total.memory_bytes = total.memory_bytes.saturating_add(row.memory_bytes);
            }
            total.metrics = Some(Box::new(metrics));
            children.retain(|&j| filter.matches(&rows[j]));
            if children.is_empty() {
                continue;
            }
            item.matched = false;
            item.group = Some(Box::new(Summary {
                row: total,
                count,
                partial,
            }));
            if filter.is_empty() && self.folded_apps.contains(&identity(&rows[i])) {
                item.marker = "▸ ";
                children.clear();
            } else {
                item.marker = "▾ ";
                children.sort_unstable_by(|&a, &b| self.compare(&rows[a], &rows[b]));
            }
            top.push(item);
        }
        top.sort_unstable_by(|a, b| self.compare(a.display(rows), b.display(rows)));
        let mut visible = Vec::new();
        for item in top {
            let index = item.index;
            visible.push(item);
            visible.extend(members[index].iter().map(|&index| Visible {
                index,
                depth: 1,
                matched: true,
                marker: "",
                group: None,
            }));
        }
        visible
    }
}

impl Visible {
    pub(super) fn display<'a>(&'a self, rows: &'a [ProcessRow]) -> &'a ProcessRow {
        self.group.as_ref().map_or(&rows[self.index], |g| &g.row)
    }
}

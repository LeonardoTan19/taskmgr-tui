use super::ProcessRow;
use std::collections::HashMap;

/// All indices refer to one immutable process sample.
#[derive(Default)]
pub struct ProcessTree {
    pub roots: Vec<usize>,
    pub children: Vec<Vec<usize>>,
}

impl ProcessTree {
    pub fn new(rows: &[ProcessRow]) -> Self {
        let by_pid: HashMap<_, _> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.key.pid, i))
            .collect();
        let mut parents: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let parent = *by_pid.get(&r.parent?)?;
                (parent != i && rows[parent].key.start_time <= r.key.start_time).then_some(parent)
            })
            .collect();
        // Follow parent pointers iteratively so deep chains cannot exhaust the stack.
        let mut finished = vec![false; rows.len()];
        let mut active = vec![false; rows.len()];
        for start in 0..rows.len() {
            let mut i = start;
            while !finished[i] {
                active[i] = true;
                let Some(next) = parents[i] else { break };
                if active[next] {
                    parents[i] = None;
                    break;
                }
                i = next;
            }
            let mut current = Some(start);
            while let Some(i) = current {
                if finished[i] {
                    break;
                }
                finished[i] = true;
                active[i] = false;
                current = parents[i];
            }
        }
        let mut tree = Self {
            roots: vec![],
            children: vec![vec![]; rows.len()],
        };
        for (i, parent) in parents.into_iter().enumerate() {
            match parent {
                Some(p) => tree.children[p].push(i),
                None => tree.roots.push(i),
            }
        }
        tree
    }

    pub fn subtree(&self, root: usize) -> Vec<usize> {
        let mut stack = vec![root];
        let mut order = vec![];
        while let Some(i) = stack.pop() {
            order.push(i);
            stack.extend(&self.children[i]);
        }
        order
    }
}

#[test]
fn breaks_cycles_and_invalid_links() {
    let rows: Vec<_> = [
        (1, 2, 1),
        (2, 1, 1),
        (3, 3, 1),
        (4, 99, 1),
        (5, 6, 1),
        (6, 1, 2),
    ]
    .into_iter()
    .map(|(pid, parent, start_time)| ProcessRow {
        key: super::ProcessKey { pid, start_time },
        user: None,
        parent: Some(parent),
        name: String::new(),
        instance: None,
        can_terminate: false,
        exited: false,
        cpu_percent: None,
        metrics: Default::default(),
        memory_bytes: 0,
    })
    .collect();
    let tree = ProcessTree::new(&rows);
    assert_eq!(tree.roots, [1, 2, 3, 4]);
    assert_eq!(tree.subtree(1), [1, 0, 5]);
}

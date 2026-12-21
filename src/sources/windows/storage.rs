//! Map mounted volumes to partitions by byte range, never by drive letter.
use crate::core::{DiskCounters, DiskKind, DiskLayout};
use std::collections::BTreeMap;

#[cfg(windows)]
#[path = "storage/native.rs"]
mod native;
#[path = "storage/parse.rs"]
mod parse;

struct Extent {
    disk: u32,
    start: u64,
    len: u64,
}

struct Partition {
    number: u32,
    start: u64,
    len: u64,
}

struct Drive {
    row: DiskCounters,
    parts: Vec<Partition>,
}

impl Drive {
    fn partition_id(&self, part: &Partition) -> String {
        format!("{}:p{}:{}", self.row.id, part.number, part.start)
    }

    fn target(&self, extent: &Extent) -> (String, String) {
        let mut matches = self.parts.iter().filter(|p| {
            extent
                .start
                .checked_sub(p.start)
                .and_then(|offset| offset.checked_add(extent.len))
                .is_some_and(|end| end <= p.len)
        });
        if let Some(p) = matches.next()
            && matches.next().is_none()
        {
            return (
                self.partition_id(p),
                format!("PhysicalDrive{} / P{}", extent.disk, p.number),
            );
        }
        (self.row.id.clone(), format!("PhysicalDrive{}", extent.disk))
    }
}

#[derive(Default)]
pub(super) struct Layout(BTreeMap<u32, Drive>);

impl Layout {
    fn links(&self, extents: &[Extent]) -> (Option<String>, Vec<String>) {
        let mut targets = BTreeMap::new();
        for e in extents {
            let (id, name) = match self.0.get(&e.disk) {
                Some(d) => {
                    let (id, name) = d.target(e);
                    (Some(id), name)
                }
                None => (None, format!("PhysicalDrive{}", e.disk)),
            };
            targets.insert(name, id);
        }
        // A tree can only express one parent. Keep spanned volumes at the root.
        if targets.len() == 1
            && let Some(Some(id)) = targets.values().next()
        {
            return (Some(id.clone()), Vec::new());
        }
        (None, targets.into_keys().collect())
    }

    pub fn combine(self, volumes: Vec<DiskCounters>) -> Vec<DiskCounters> {
        let mut rows = Vec::new();
        for mut drive in self.0.into_values() {
            drive.parts.sort_by_key(|p| p.start);
            drive.row.layout.unallocated = super::performance::gaps(
                drive.row.total,
                drive.parts.iter().map(|p| (Some(p.start), p.len)).collect(),
            );
            let partitions = drive
                .parts
                .iter()
                .map(|p| DiskCounters {
                    id: drive.partition_id(p),
                    name: format!("P{}", p.number),
                    total: p.len,
                    layout: DiskLayout {
                        kind: DiskKind::Partition,
                        parent: Some(drive.row.id.clone()),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect::<Vec<_>>();
            rows.push(drive.row);
            rows.extend(partitions);
        }
        rows.extend(volumes);
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        let mut l = Layout::default();
        for disk in [0, 7] {
            l.0.insert(
                disk,
                Drive {
                    row: DiskCounters {
                        id: format!("disk{disk}"),
                        total: 100,
                        layout: DiskLayout {
                            kind: DiskKind::Device,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    parts: vec![Partition {
                        number: 2,
                        start: 10,
                        len: 70,
                    }],
                },
            );
        }
        l
    }

    #[test]
    fn multiple_mounts_share_a_partition_but_keep_their_own_rows() {
        let l = layout();
        let (parent, backing) = l.links(&[Extent {
            disk: 7,
            start: 10,
            len: 70,
        }]);
        assert!(backing.is_empty());
        let volumes = ["C:", "C:\\data"].map(|name| DiskCounters {
            name: name.into(),
            layout: DiskLayout {
                parent: parent.clone(),
                ..Default::default()
            },
            ..Default::default()
        });
        let rows = l.combine(volumes.into());
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[2].layout.unallocated, Some(30));
        assert_eq!(rows[3].layout.parent.as_ref(), Some(&rows[2].id));
        for v in &rows[4..] {
            assert_eq!(v.layout.parent.as_ref(), Some(&rows[3].id));
        }
    }

    #[test]
    fn spanned_and_inaccessible_disks_never_create_dangling_parents() {
        let l = layout();
        let e = |disk| Extent {
            disk,
            start: 12,
            len: 10,
        };
        let (parent, backing) = l.links(&[e(7), e(0), e(7), e(9)]);
        assert_eq!(parent, None);
        assert_eq!(
            backing,
            [
                "PhysicalDrive0 / P2",
                "PhysicalDrive7 / P2",
                "PhysicalDrive9"
            ]
        );
        assert_eq!(l.links(&[e(9)]).0, None);
        assert_eq!(l.links(&[]), (None, vec![]));
        assert_eq!(
            l.links(&[Extent {
                disk: 0,
                start: 75,
                len: 10
            }])
            .0
            .as_deref(),
            Some("disk0")
        );
    }
}

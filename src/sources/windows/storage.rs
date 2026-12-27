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
    #[cfg(windows)]
    identity: Option<(u128, std::time::Instant)>,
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

    pub fn combine(&mut self, volumes: Vec<DiskCounters>) -> Vec<DiskCounters> {
        let mut rows = Vec::new();
        for drive in self.0.values_mut() {
            drive.parts.sort_by_key(|p| p.start);
            drive.row.layout.unallocated = crate::sources::storage::gaps(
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
            rows.push(drive.row.clone());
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
                    #[cfg(windows)]
                    identity: None,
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
        let mut l = layout();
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
        assert_eq!(
            [rows[4].name.as_str(), rows[5].name.as_str()],
            ["C:", "C:\\data"]
        );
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
    }

    #[test]
    fn unresolved_extents_fall_back_to_the_closest_known_device() {
        let mut l = layout();
        l.0.get_mut(&0).unwrap().parts.push(Partition {
            number: 3,
            start: 20,
            len: 30,
        });
        assert_eq!(l.links(&[]), (None, vec![]));
        for (disk, start, parent, backing) in [
            (9, 12, None, vec!["PhysicalDrive9".to_owned()]),
            (0, 75, Some("disk0"), vec![]), // extends past P2
            (0, 25, Some("disk0"), vec![]), // inside both P2 and P3
        ] {
            let links = l.links(&[Extent {
                disk,
                start,
                len: 10,
            }]);
            assert_eq!(
                links,
                (parent.map(str::to_owned), backing),
                "disk {disk} at {start}"
            );
        }
    }
    #[cfg(windows)]
    #[test]
    fn storage_queries_keep_system_volume_links_resolvable() {
        let drive = std::env::var("SystemDrive").expect("Windows system drive");
        let mut layout = Layout::default();
        layout.refresh();
        let (parent, links) = layout.mount(std::path::Path::new(&format!("{drive}\\")));
        let rows = layout.combine(Vec::new());
        if let Some(parent) = parent {
            assert!(links.is_empty());
            assert!(rows.iter().any(|row| row.id == parent));
        }
        for row in &rows {
            assert!(row.total > 0);
            if let Some(parent) = &row.layout.parent {
                assert!(rows.iter().any(|d| &d.id == parent));
            }
        }
    }
}

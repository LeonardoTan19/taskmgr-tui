//! Shared presentation of the sampled disk topology. No samples are removed.
use crate::common::clean_name;
use crate::core::{DiskInfo, DiskKind};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Device(String),
    Auxiliary,
}

#[derive(Default)]
pub(super) struct Expanded(HashSet<Group>);

impl Expanded {
    pub fn toggle(&mut self, key: Group) {
        if !self.0.remove(&key) {
            self.0.insert(key);
        }
    }
    pub fn contains(&self, key: &Group) -> bool {
        self.0.contains(key)
    }
    pub fn reveal(&mut self, disks: &[DiskInfo], id: &str) {
        let tree = DiskTree::new(disks);
        if tree.aux.iter().any(|d| d.id == id) {
            self.0.insert(Group::Auxiliary);
        } else if let Some(root) = tree
            .roots
            .iter()
            .find(|root| tree.descendants(root).any(|v| v.id == id))
        {
            self.0.insert(Group::Device(root.id.clone()));
        }
    }
}

pub(super) struct Entry<'a> {
    pub disk: Option<&'a DiskInfo>,
    pub label: String,
    pub prefix_len: usize,
    pub count: usize,
    pub parent: Option<usize>,
}

pub(super) struct DiskTree<'a> {
    roots: Vec<&'a DiskInfo>,
    aux: Vec<&'a DiskInfo>,
    partitions: HashMap<&'a str, Vec<&'a DiskInfo>>,
}

fn auxiliary(d: &DiskInfo) -> bool {
    let path = d.layout.short_name.as_deref().unwrap_or(&d.name);
    d.layout.kind == DiskKind::Volume
        && path != "/"
        && (matches!(
            d.layout.filesystem.as_str(),
            "overlay" | "tmpfs" | "devtmpfs" | "squashfs" | "proc" | "sysfs"
        ) || path.starts_with("/usr/lib/wsl/")
            || path.starts_with("/mnt/wslg/")
            || path.starts_with("/usr/src/linux-headers-"))
}

impl<'a> DiskTree<'a> {
    pub fn new(disks: &'a [DiskInfo]) -> Self {
        let mut roots = vec![];
        let mut aux = vec![];
        let mut partitions = HashMap::<&str, Vec<&DiskInfo>>::new();
        let ids: HashSet<_> = disks.iter().map(|d| d.id.as_str()).collect();
        for d in disks {
            if let Some(parent) = d.layout.parent.as_deref().filter(|p| ids.contains(p)) {
                partitions.entry(parent).or_default().push(d);
            } else if auxiliary(d) {
                aux.push(d);
            } else {
                roots.push(d);
            }
        }
        Self {
            roots,
            aux,
            partitions,
        }
    }
    fn children(&self, disk: &DiskInfo) -> &[&'a DiskInfo] {
        self.partitions
            .get(disk.id.as_str())
            .map_or(&[], Vec::as_slice)
    }
    fn descendants(&self, disk: &DiskInfo) -> impl Iterator<Item = &'a DiskInfo> + '_ {
        self.children(disk)
            .iter()
            .flat_map(|part| std::iter::once(*part).chain(self.children(part).iter().copied()))
    }
    pub fn count(&self) -> usize {
        self.roots.len() + usize::from(!self.aux.is_empty())
    }
    pub fn visible(&self, expanded: &mut Expanded, compact: bool) -> Vec<Entry<'a>> {
        expanded.0.retain(|key| match key {
            Group::Device(id) => self.partitions.contains_key(id.as_str()),
            Group::Auxiliary => !self.aux.is_empty(),
        });
        let name = |d: &DiskInfo| {
            clean_name(if compact {
                d.layout.short_name.as_deref().unwrap_or(&d.name)
            } else {
                &d.name
            })
            .into_owned()
        };
        let mut result = vec![];
        for &disk in &self.roots {
            let key = Group::Device(disk.id.clone());
            let open = expanded.contains(&key);
            let index = result.len();
            let parts = self.children(disk);
            let marker = if open {
                "▾ "
            } else if parts.is_empty() {
                ""
            } else {
                "▸ "
            };
            let mut label = format!("{marker}{}", name(disk));
            if !open
                && let Some(path) = self
                    .descendants(disk)
                    .filter(|v| v.layout.kind == DiskKind::Volume && !auxiliary(v))
                    .filter_map(|v| v.layout.short_name.as_deref())
                    .filter(|path| !path.is_empty())
                    .min_by_key(|path| (path.len(), *path))
            {
                label.push_str(&format!(" · {}", clean_name(path)));
            }
            result.push(Entry {
                disk: Some(disk),
                label,
                prefix_len: marker.len(),
                count: parts.len(),
                parent: None,
            });
            if !open {
                continue;
            }
            let mut append = |child: &'a DiskInfo, guide: &str, last: bool| {
                let branch = if last { "└─" } else { "├─" };
                result.push(Entry {
                    disk: Some(child),
                    label: format!("{guide}{branch} {}", name(child)),
                    prefix_len: guide.len() + branch.len() + 1,
                    count: 0,
                    parent: Some(index),
                });
            };
            for (i, part) in parts.iter().enumerate() {
                let last = i + 1 == parts.len();
                append(part, "", last);
                if let Some(volumes) = self.partitions.get(part.id.as_str()) {
                    let guide = if last { "  " } else { "│ " };
                    for (j, volume) in volumes.iter().enumerate() {
                        append(volume, guide, j + 1 == volumes.len());
                    }
                }
            }
        }
        let aux = &self.aux;
        if !aux.is_empty() {
            let index = result.len();
            let open = expanded.contains(&Group::Auxiliary);
            let marker = if open { "▾" } else { "▸" };
            let title = crate::i18n::tr("performance.disk.auxiliary");
            result.push(Entry {
                disk: None,
                label: format!("{marker} {title} ({})", aux.len()),
                prefix_len: marker.len() + 1,
                count: aux.len(),
                parent: None,
            });
            if open {
                for (i, &disk) in aux.iter().enumerate() {
                    let branch = if i + 1 == aux.len() {
                        "└─"
                    } else {
                        "├─"
                    };
                    result.push(Entry {
                        disk: Some(disk),
                        label: format!("{branch} {}", name(disk)),
                        prefix_len: branch.len() + 1,
                        count: 0,
                        parent: Some(index),
                    });
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::DiskLayout;

    fn mount(path: &str, fs: &str, parent: Option<&str>) -> DiskInfo {
        DiskInfo {
            id: path.into(),
            name: path.into(),
            layout: DiskLayout {
                short_name: Some(path.into()),
                filesystem: fs.into(),
                parent: parent.map(str::to_string),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn both_views_fold_aliases_keep_root_and_reveal_every_mount() {
        let mut device = mount("sdd", "", None);
        device.layout.kind = DiskKind::Device;
        let disks = vec![
            mount("/tmp", "ext4", Some("sdd")),
            device,
            mount("/", "ext4", Some("sdd")),
            mount("/mnt/c", "9p", None),
            mount("/usr/lib/wsl/drivers", "9p", None),
            mount("/mnt/wslg/distro", "ext4", None),
            mount("/hidden", "overlay", None),
        ];
        for compact in [true, false] {
            let tree = DiskTree::new(&disks);
            let mut expanded = Expanded::default();
            let rows = tree.visible(&mut expanded, compact);
            assert_eq!(tree.count(), 3);
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].label, "▸ sdd · /");
            assert_eq!(rows[1].label, "/mnt/c");
            assert_eq!(rows[2].count, 3);
            expanded.reveal(&disks, "/hidden");
            let rows = tree.visible(&mut expanded, compact);
            assert_eq!(rows.len(), 6);
            assert_eq!(rows[5].parent, Some(2));
            expanded.toggle(Group::Device("sdd".into()));
            let rows = tree.visible(&mut expanded, compact);
            assert_eq!(rows.iter().filter_map(|r| r.disk).count(), disks.len());
            assert_eq!(rows[1].parent, Some(0));
            DiskTree::new(&[]).visible(&mut expanded, compact);
            assert_eq!(tree.visible(&mut expanded, compact).len(), 3);
        }
        let container = [mount("/", "overlay", None)];
        assert_eq!(
            DiskTree::new(&container).visible(&mut Expanded::default(), true)[0].label,
            "/"
        );
    }

    #[test]
    fn aliases_spans_and_inaccessible_devices_do_not_inflate_throughput() {
        use crate::collect::history::Project;
        let device = |id, read| {
            let mut d = mount(id, "", None);
            d.layout.kind = DiskKind::Device;
            d.read_bps = Some(read);
            d.write_bps = Some(20);
            d
        };
        let mut span = mount("D:", "NTFS", None);
        span.layout.backing = vec!["drive0".into(), "drive1".into()];
        span.read_bps = Some(900);
        let mut disks = vec![
            device("drive0", 10),
            device("drive1", 30),
            mount("C:", "NTFS", Some("drive0")),
            mount(r"C:\data", "NTFS", Some("drive0")),
            span,
        ];
        for compact in [false, true] {
            let mut expanded = Expanded::default();
            expanded.reveal(&disks, "C:");
            let rows = DiskTree::new(&disks).visible(&mut expanded, compact);
            assert_eq!(
                rows.iter().map(|r| r.parent).collect::<Vec<_>>(),
                [None, Some(0), Some(0), None, None]
            );
        }
        disks.push(disks[0].clone());
        assert_eq!(
            DiskInfo::device_total(&disks),
            Some((2, [Some(40), Some(40)]))
        );
        disks[1].write_bps = None;
        assert_eq!(
            disks.project(&mut Default::default()).total,
            Some([Some(40), None])
        );
        disks.retain(|disk| disk.id != "drive0");
        for compact in [false, true] {
            let rows = DiskTree::new(&disks).visible(&mut Expanded::default(), compact);
            assert_eq!(rows.len(), 4);
            assert!(rows.iter().all(|row| row.parent.is_none()));
        }
    }
}

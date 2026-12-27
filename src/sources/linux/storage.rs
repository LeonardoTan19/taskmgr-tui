//! Join sysfs block devices, mount namespace entries and diskstats by dev_t.
use crate::core::{DiskCounters, DiskKind, DiskLayout, DiskTime};
use crate::sources::storage::gaps;
use std::{
    cell::OnceCell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) struct DiskStats {
    pub bytes: (u64, u64),
    pub busy_ms: Option<u64>,
}

struct Block {
    dev: u64,
    id: String,
    name: String,
    size: u64,
    parent: Option<String>,
    start: Option<u64>,
    backing: Vec<String>,
    kind: DiskKind,
    model: String,
}

fn number(text: &str) -> Option<u64> {
    let (major, minor) = text.trim().split_once(':')?;
    Some(libc::makedev(major.parse().ok()?, minor.parse().ok()?))
}

fn mounts(text: &str) -> HashMap<PathBuf, u64> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let dev = number(fields.nth(2)?)?;
            let path = fields
                .nth(1)?
                .replace(r"\040", " ")
                .replace(r"\011", "\t")
                .replace(r"\012", "\n")
                .replace(r"\134", "\\");
            Some((PathBuf::from(path), dev))
        })
        .collect()
}

fn attr(path: &Path, field: &str) -> Option<String> {
    Some(fs::read_to_string(path.join(field)).ok()?.trim().to_owned())
}

fn sectors(path: &Path, field: &str) -> Option<u64> {
    attr(path, field)?.parse::<u64>().ok()?.checked_mul(512)
}

impl Block {
    fn read(path: &Path) -> Option<Self> {
        let path = path.canonicalize().ok()?;
        let name = path.file_name()?.to_str()?.to_owned();
        let dev = number(&attr(&path, "dev")?)?;
        let size = sectors(&path, "size")?;
        if size == 0
            || name
                .strip_prefix("ram")
                .is_some_and(|n| n.parse::<u32>().is_ok())
        {
            return None;
        }
        let partition = path.join("partition").exists();
        let disk = if partition { path.parent()? } else { &path };
        let parent = if partition {
            Some(disk.file_name()?.to_str()?.to_owned())
        } else {
            None
        };
        let mut backing: Vec<_> = fs::read_dir(path.join("slaves"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        backing.sort();
        let kind = if partition {
            DiskKind::Partition
        } else if path.starts_with("/sys/devices/virtual") || !backing.is_empty() {
            DiskKind::Virtual
        } else {
            DiskKind::Device
        };
        let seq = attr(disk, "diskseq").unwrap_or_default();
        let id = format!("block:{dev}:{seq}:{name}");
        Some(Self {
            dev,
            id,
            name,
            size,
            parent,
            backing,
            kind,
            start: sectors(&path, "start"),
            model: attr(&path, "device/model").unwrap_or_default(),
        })
    }
}

// Kernel device events invalidate the snapshot even when a device number
// is reused. Without an event sequence, keep the uncached behavior.
#[derive(Default)]
pub(super) struct LayoutCache(Option<(Option<u64>, Instant, Layout)>);

impl LayoutCache {
    pub fn refresh(&mut self) -> &Layout {
        let seq = fs::read_to_string("/sys/kernel/uevent_seqnum")
            .ok()
            .and_then(|s| s.trim().parse().ok());
        self.get(seq, Instant::now(), Layout::read)
    }

    fn get(&mut self, seq: Option<u64>, now: Instant, read: impl FnOnce() -> Layout) -> &Layout {
        if self.0.as_ref().is_none_or(|(old, time, _)| {
            seq.is_none() || *old != seq || now.duration_since(*time) >= Duration::from_secs(10)
        }) {
            self.0 = Some((seq, now, read()));
        }
        let layout = &mut self.0.as_mut().unwrap().2;
        // Mount changes need not emit a device event. Re-read the fallback
        // mapping once per sample, only if sysinfo has no device id.
        layout.mounts.take();
        layout
    }
}

pub(super) struct Layout {
    blocks: Vec<Block>,
    mounts: OnceCell<HashMap<PathBuf, u64>>,
}

impl Layout {
    pub fn read() -> Self {
        let mut blocks: Vec<_> = fs::read_dir("/sys/class/block")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| Block::read(&entry.path()))
            .collect();
        blocks.sort_by_key(|b| b.dev);
        Self {
            blocks,
            mounts: OnceCell::new(),
        }
    }

    pub fn parent(&self, path: &Path, dev: Option<u64>) -> Option<String> {
        let dev = dev.or_else(|| {
            self.mounts
                .get_or_init(|| {
                    mounts(&fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())
                })
                .get(path)
                .copied()
        })?;
        let index = self.blocks.binary_search_by_key(&dev, |b| b.dev).ok()?;
        Some(self.blocks[index].id.clone())
    }

    pub fn combine(
        &self,
        volumes: Vec<DiskCounters>,
        stats: &HashMap<u64, DiskStats>,
    ) -> Vec<DiskCounters> {
        let mut rows = Vec::with_capacity(self.blocks.len() + volumes.len());
        let mut ids = HashMap::new();
        let mut partitions = HashMap::<_, Vec<_>>::new();
        for b in &self.blocks {
            ids.insert(&b.name, &b.id);
            if let Some(parent) = &b.parent {
                partitions
                    .entry(parent)
                    .or_default()
                    .push((b.start, b.size));
            }
        }
        for b in &self.blocks {
            let parts = partitions.remove(&b.name).unwrap_or_default();
            let io = stats.get(&b.dev);
            rows.push(DiskCounters {
                id: b.id.clone(),
                name: format!("{} {}", b.name, b.model).trim_end().to_owned(),
                layout: DiskLayout {
                    short_name: Some(b.name.clone()),
                    kind: b.kind,
                    parent: b.parent.as_ref().and_then(|p| ids.get(p).copied()).cloned(),
                    backing: b.backing.clone(),
                    unallocated: gaps(b.size, parts),
                    ..Default::default()
                },
                total: b.size,
                read_bytes: io.map(|v| v.bytes.0),
                write_bytes: io.map(|v| v.bytes.1),
                time: io.and_then(|v| v.busy_ms).map(DiskTime::BusyMs),
                ..Default::default()
            });
        }
        rows.extend(volumes);
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_refreshes_on_events_expiry_or_missing_sequence() {
        let mut cache = LayoutCache::default();
        let mut reads = 0;
        let start = Instant::now();
        for (seconds, seq, expected) in [
            (0, Some(1), 1),
            (1, Some(1), 1),
            (2, Some(2), 2),
            (12, Some(2), 3),
            (13, None, 4),
            (14, None, 5),
        ] {
            cache.get(seq, start + Duration::from_secs(seconds), || {
                reads += 1;
                Layout {
                    blocks: vec![],
                    mounts: OnceCell::new(),
                }
            });
            assert_eq!(reads, expected);
        }
    }

    #[test]
    fn mount_aliases_and_stacked_devices_keep_their_links() {
        let block = |name: &str, dev: &str| Block {
            dev: number(dev).unwrap(),
            id: format!("id-{name}"),
            name: name.into(),
            size: 100,
            parent: None,
            start: None,
            backing: vec![],
            kind: DiskKind::Device,
            model: String::new(),
        };
        let layout = Layout {
            blocks: vec![
                Block {
                    model: "Example SSD".into(),
                    ..block("sda", "8:0")
                },
                Block {
                    parent: Some("sda".into()),
                    kind: DiskKind::Partition,
                    start: Some(5),
                    size: 90,
                    ..block("sda1", "8:1")
                },
                block("sdb", "8:16"),
                Block {
                    kind: DiskKind::Virtual,
                    backing: vec!["sda1".into(), "sdb".into()],
                    ..block("dm-0", "253:0")
                },
            ],
            mounts: mounts(
                "1 0 253:0 / /data rw - ext4 /dev/dm-0 rw\n2 0 253:0 / /my\\040data rw - ext4 /dev/dm-0 rw\nbad",
            ).into(),
        };
        for path in ["/data", "/my data"] {
            assert_eq!(
                layout.parent(Path::new(path), None).as_deref(),
                Some("id-dm-0")
            );
        }
        assert_eq!(layout.parent(Path::new("/other"), None), None);
        let rows = layout.combine(
            vec![],
            &HashMap::from([(
                number("8:0").unwrap(),
                DiskStats {
                    bytes: (123, 456),
                    busy_ms: Some(30),
                },
            )]),
        );
        assert_eq!(rows[0].layout.short_name.as_deref(), Some("sda"));
        assert_eq!(rows[0].name, "sda Example SSD");
        assert_eq!(rows[0].layout.unallocated, Some(10));
        assert_eq!(rows[0].read_bytes, Some(123));
        assert_eq!(rows[0].time, Some(DiskTime::BusyMs(30)));
        assert_eq!(rows[1].layout.parent.as_deref(), Some("id-sda"));
        assert_eq!(rows[1].read_bytes, None);
        assert_eq!(rows[3].layout.backing, ["sda1", "sdb"]);
    }
}

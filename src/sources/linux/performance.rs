use super::storage::{DiskStats, LayoutCache};
use crate::core::{
    DiskCounters, DiskLayout, Duplex, GpuInfo, LinkSpeed, NetworkCounters, SourceError, SystemInfo,
};
use crate::sources::io_error;
use crate::sources::{
    DiskSource, GpuSource, NetworkSource, SystemSource,
    performance::{gpu_rows, init, system_info},
    storage::volume,
};

#[derive(Default)]
pub(in crate::sources) struct System(Option<sysinfo::System>);

#[derive(Default)]
pub(in crate::sources) struct Disks(Option<sysinfo::Disks>, LayoutCache);

#[derive(Default)]
pub(in crate::sources) struct Networks {
    links: std::collections::HashMap<String, Option<LinkSpeed>>,
    refreshed: Option<std::time::Instant>,
}

#[derive(Default)]
pub(in crate::sources) struct Gpus(Option<sysinfo::Gpus>);

impl SystemSource for System {
    fn sample(&mut self) -> Result<SystemInfo, SourceError> {
        std::fs::File::open("/proc/stat").map_err(io_error)?;
        std::fs::File::open("/proc/meminfo").map_err(io_error)?;
        let s = init(&mut self.0, sysinfo::System::new)?;
        s.refresh_cpu_usage();
        s.refresh_memory();
        system_info(s)
    }
}

impl NetworkSource for Networks {
    fn sample(&mut self) -> Result<Vec<NetworkCounters>, SourceError> {
        self.read(std::path::Path::new("/sys/class/net"))
    }
}

impl Networks {
    fn read(&mut self, root: &std::path::Path) -> Result<Vec<NetworkCounters>, SourceError> {
        use std::{
            fs, io,
            time::{Duration, Instant},
        };
        if self
            .refreshed
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
        {
            self.links.clear();
            self.refreshed = Some(Instant::now());
        }
        let mut rows = Vec::new();
        for entry in fs::read_dir(root).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let path = entry.path();
            let read = || -> io::Result<_> {
                let counter = |field: &str| {
                    fs::read_to_string(path.join("statistics").join(field))?
                        .trim()
                        .parse::<u64>()
                        .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
                };
                Ok((
                    fs::read_to_string(path.join("ifindex"))?,
                    fs::read_to_string(path.join("address"))?,
                    counter("rx_bytes")?,
                    counter("tx_bytes")?,
                ))
            };
            let (index, mac, rx_bytes, tx_bytes) = match read() {
                Ok(data) => data,
                Err(e)
                    if e.kind() == io::ErrorKind::NotFound
                        && matches!(path.try_exists(), Ok(false)) =>
                {
                    continue;
                }
                Err(e) => return Err(io_error(e)),
            };
            let name = entry.file_name();
            let id = format!("{}:{}", index.trim(), mac.trim());
            let speed = *self.links.entry(id.clone()).or_insert_with(|| {
                if !path.join("device").exists() {
                    return None;
                }
                let speed = fs::read_to_string(path.join("speed")).ok();
                let duplex = fs::read_to_string(path.join("duplex")).ok();
                link(speed.as_deref(), duplex.as_deref())
            });
            rows.push(NetworkCounters {
                id,
                name: name.to_string_lossy().into_owned(),
                rx_bytes,
                tx_bytes,
                link: speed,
            });
        }
        rows.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        if self.links.len() != rows.len() {
            self.links
                .retain(|id, _| rows.binary_search_by(|r| r.id.cmp(id)).is_ok());
        }
        Ok(rows)
    }
}

fn link(speed: Option<&str>, duplex: Option<&str>) -> Option<LinkSpeed> {
    let mbps = speed?.trim().parse::<u32>().ok()?;
    if mbps == 0 || mbps == u32::MAX {
        return None;
    }
    let bps = u64::from(mbps) * 1_000_000;
    let duplex = match duplex.map(str::trim) {
        Some("full") => Some(Duplex::Full),
        Some("half") => Some(Duplex::Half),
        _ => None,
    };
    Some(LinkSpeed {
        rx: bps,
        tx: bps,
        duplex,
    })
}

impl GpuSource for Gpus {
    fn sample(&mut self) -> Result<Vec<GpuInfo>, SourceError> {
        let s = init(&mut self.0, sysinfo::Gpus::new)?;
        s.refresh(true);
        Ok(gpu_rows(s))
    }
}

impl DiskSource for Disks {
    fn sample(&mut self) -> Result<Vec<DiskCounters>, SourceError> {
        std::fs::File::open("/proc/mounts").map_err(io_error)?;
        let s = init(&mut self.0, sysinfo::Disks::new)?;
        s.refresh(true);
        let stats = disk_stats(&std::fs::read_to_string("/proc/diskstats").unwrap_or_default());
        let layout = self.1.refresh();
        let rows = s
            .iter()
            .map(|d| {
                let parent = layout.parent(d.mount_point(), d.id());
                let io = d.id().and_then(|id| stats.get(&id).map(|s| s.bytes));
                volume(
                    d,
                    DiskLayout {
                        short_name: Some(d.mount_point().to_string_lossy().into_owned()),
                        parent,
                        ..Default::default()
                    },
                    io,
                )
            })
            .collect();
        Ok(layout.combine(rows, &stats))
    }
}

// Match st_dev to kernel device numbers. A mount may be visible even when
// its /dev entry is outside our namespace. Kernel sectors are 512 bytes.
fn disk_stats(text: &str) -> std::collections::HashMap<u64, DiskStats> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let major = fields.next()?.parse().ok()?;
            let minor = fields.next()?.parse().ok()?;
            let read = fields.nth(3)?.parse::<u64>().ok()?.checked_mul(512)?;
            let written = fields.nth(3)?.parse::<u64>().ok()?.checked_mul(512)?;
            // Field 10 follows write time and the number of in-flight requests.
            let busy_ms = fields.nth(2).and_then(|v| v.parse().ok());
            Some((
                libc::makedev(major, minor),
                DiskStats {
                    bytes: (read, written),
                    busy_ms,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_counters_match_mount_device_numbers_and_ignore_truncated_rows() {
        let stats = disk_stats("8 1 sda1 1 2 3 4 5 6 7 8 9 10 11\n8 2 sda2 1 2");
        assert_eq!(stats.len(), 1);
        let row = stats[&libc::makedev(8, 1)];
        assert_eq!(row.bytes, (1536, 3584));
        assert_eq!(row.busy_ms, Some(10));
    }

    #[test]
    fn counters_remain_live_and_links_expire_or_disappear() {
        use std::fs;
        let root = std::env::temp_dir().join(format!(
            "taskmgr-links-{}-{}",
            std::process::id(),
            crate::sources::revision(std::time::SystemTime::now())
        ));
        let path = root.join("eth0");
        fs::create_dir_all(path.join("statistics")).unwrap();
        fs::create_dir(path.join("device")).unwrap();
        for (name, value) in [
            ("ifindex", "5"),
            ("address", "00:11:22:33:44:55"),
            ("statistics/rx_bytes", "10"),
            ("statistics/tx_bytes", "20"),
            ("duplex", "half"),
            ("speed", "100"),
        ] {
            fs::write(path.join(name), value).unwrap();
        }
        let mut networks = Networks::default();
        let first = networks.read(&root).unwrap().remove(0);
        assert_eq!(
            first.link,
            Some(LinkSpeed {
                rx: 100_000_000,
                tx: 100_000_000,
                duplex: Some(Duplex::Half)
            })
        );
        fs::write(path.join("speed"), "1000").unwrap();
        fs::write(path.join("statistics/rx_bytes"), "42").unwrap();
        let next = networks.read(&root).unwrap().remove(0);
        assert_eq!(
            (next.rx_bytes, next.tx_bytes, next.link),
            (42, 20, first.link)
        );
        networks.refreshed = None;
        assert_eq!(
            networks.read(&root).unwrap()[0].link,
            Some(LinkSpeed {
                rx: 1_000_000_000,
                tx: 1_000_000_000,
                duplex: Some(Duplex::Half)
            })
        );
        // Recreating the same name and MAC must invalidate cached link metadata.
        fs::write(path.join("ifindex"), "6").unwrap();
        fs::write(path.join("duplex"), "full").unwrap();
        let replacement = networks.read(&root).unwrap().remove(0);
        assert_ne!(replacement.id, first.id);
        assert_eq!(replacement.link.unwrap().duplex, Some(Duplex::Full));
        assert_eq!(networks.links.len(), 1);
        fs::write(path.join("statistics/rx_bytes"), "invalid").unwrap();
        assert!(matches!(networks.read(&root), Err(SourceError::Io)));
        fs::remove_dir_all(path).unwrap();
        assert!(networks.read(&root).unwrap().is_empty());
        assert!(networks.links.is_empty());
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn link_preserves_known_speed_when_duplex_is_missing() {
        assert_eq!(
            link(Some("1000\n"), Some("full\n")),
            Some(LinkSpeed {
                duplex: Some(Duplex::Full),
                rx: 1_000_000_000,
                tx: 1_000_000_000
            })
        );
        assert_eq!(
            link(Some("100"), Some("half")),
            Some(LinkSpeed {
                rx: 100_000_000,
                tx: 100_000_000,
                duplex: Some(Duplex::Half)
            })
        );
        for speed in [None, Some("0"), Some("-1"), Some("4294967295")] {
            assert_eq!(link(speed, Some("full")), None);
        }
        assert_eq!(link(Some("1000"), None).unwrap().duplex, None);
    }
}

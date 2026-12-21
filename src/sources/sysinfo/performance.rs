use crate::core::{DiskCounters, GpuInfo, NetworkCounters, SourceError, SystemInfo};

pub trait SystemSource {
    fn sample(&mut self) -> Result<SystemInfo, SourceError>;
}
pub trait DiskSource {
    fn sample(&mut self) -> Result<Vec<DiskCounters>, SourceError>;
}
pub trait NetworkSource {
    fn sample(&mut self) -> Result<Vec<NetworkCounters>, SourceError>;
}
pub trait GpuSource {
    fn sample(&mut self) -> Result<Vec<GpuInfo>, SourceError>;
}
fn io_error(e: std::io::Error) -> SourceError {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => SourceError::Denied,
        std::io::ErrorKind::NotFound => SourceError::Unavailable,
        _ => SourceError::Io,
    }
}
fn error(e: sysinfo::Error) -> SourceError {
    match e {
        sysinfo::Error::Unsupported => SourceError::Unsupported,
        sysinfo::Error::Io(e) => io_error(e),
        _ => SourceError::Unavailable,
    }
}
struct System(Option<sysinfo::System>);
struct Disks(Option<sysinfo::Disks>);
struct Networks(Option<sysinfo::Networks>);
struct Gpus(Option<sysinfo::Gpus>);
pub fn system_source() -> impl SystemSource {
    System(None)
}
pub fn disk_source() -> impl DiskSource {
    Disks(None)
}
pub fn network_source() -> impl NetworkSource {
    Networks(None)
}
pub fn gpu_source() -> impl GpuSource {
    Gpus(None)
}
impl SystemSource for System {
    fn sample(&mut self) -> Result<SystemInfo, SourceError> {
        #[cfg(target_os = "linux")]
        {
            std::fs::File::open("/proc/stat").map_err(io_error)?;
            std::fs::File::open("/proc/meminfo").map_err(io_error)?;
        }
        if self.0.is_none() {
            self.0 = Some(sysinfo::System::new().map_err(error)?);
        }
        let s = self.0.as_mut().unwrap();
        s.refresh_cpu_usage();
        s.refresh_memory();
        if s.cpus().is_empty() || s.total_memory() == 0 {
            return Err(SourceError::Unavailable);
        }
        Ok(SystemInfo {
            cpu_percent: Some(s.global_cpu_usage()),
            cores: s.cpus().iter().map(|c| Some(c.usage())).collect(),
            memory_used: s.used_memory(),
            memory_total: s.total_memory(),
            memory_available: s.available_memory(),
            swap_used: s.used_swap(),
            swap_total: s.total_swap(),
        })
    }
}
impl DiskSource for Disks {
    fn sample(&mut self) -> Result<Vec<DiskCounters>, SourceError> {
        #[cfg(target_os = "linux")]
        std::fs::File::open("/proc/mounts").map_err(io_error)?;
        if self.0.is_none() {
            self.0 = Some(sysinfo::Disks::new().map_err(error)?);
        }
        let s = self.0.as_mut().unwrap();
        s.refresh(true);
        #[cfg(target_os = "linux")]
        let stats = disk_stats(&std::fs::read_to_string("/proc/diskstats").unwrap_or_default());
        #[cfg(target_os = "linux")]
        let layout = super::storage::Layout::read();
        #[cfg(windows)]
        let mut layout = super::windows_storage::Layout::read();
        let volumes = s
            .iter()
            .map(|d| {
                #[cfg(target_os = "linux")]
                let io = d.id().and_then(|id| stats.get(&id).copied());
                #[cfg(windows)]
                let io = disk_io(d);
                #[cfg(target_os = "linux")]
                let parent = layout.parent(d.mount_point(), d.id());
                #[cfg(windows)]
                let (parent, backing) = layout.mount(d.mount_point());
                DiskCounters {
                    layout: crate::core::DiskLayout {
                        parent,
                        #[cfg(windows)]
                        backing,
                        filesystem: d.file_system().to_string_lossy().into_owned(),
                        ..Default::default()
                    },
                    id: format!("{:?}:{:?}", d.id(), d.mount_point()),
                    name: format!(
                        "{}  {}",
                        d.mount_point().display(),
                        d.name().to_string_lossy()
                    ),
                    total: d.total_space(),
                    available: d.available_space(),
                    read_bytes: io.map(|v| v.0),
                    write_bytes: io.map(|v| v.1),
                }
            })
            .collect::<Vec<_>>();
        #[cfg(target_os = "linux")]
        let volumes = layout.combine(volumes, &stats);
        #[cfg(windows)]
        let volumes = layout.combine(volumes);
        Ok(volumes)
    }
}
impl NetworkSource for Networks {
    fn sample(&mut self) -> Result<Vec<NetworkCounters>, SourceError> {
        #[cfg(target_os = "linux")]
        {
            for entry in std::fs::read_dir("/sys/class/net").map_err(io_error)? {
                let p = entry.map_err(io_error)?.path();
                for field in ["rx_bytes", "tx_bytes"] {
                    std::fs::File::open(p.join("statistics").join(field)).map_err(io_error)?;
                }
            }
        }
        if self.0.is_none() {
            self.0 = Some(sysinfo::Networks::new().map_err(error)?);
        }
        let s = self.0.as_mut().unwrap();
        s.refresh(true);
        let mut rows: Vec<_> = s
            .iter()
            .map(|(n, d)| NetworkCounters {
                id: format!("{n:?}:{}", d.mac_address()),
                name: n.to_string_lossy().into_owned(),
                rx_bytes: d.total_received(),
                tx_bytes: d.total_transmitted(),
            })
            .collect();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(rows)
    }
}
impl GpuSource for Gpus {
    fn sample(&mut self) -> Result<Vec<GpuInfo>, SourceError> {
        if self.0.is_none() {
            self.0 = Some(sysinfo::Gpus::new().map_err(error)?);
        }
        let s = self.0.as_mut().unwrap();
        s.refresh(true);
        let mut rows: Vec<_> = s
            .iter()
            .map(|g| GpuInfo {
                id: g.pci().to_string(),
                name: g.model().unwrap_or("GPU").to_owned(),
                usage: g.usage(),
                memory_used: g.used_memory(),
                memory_total: g.total_memory(),
            })
            .collect();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(rows)
    }
}

// Match st_dev to kernel device numbers. A mount may be visible even when
// its /dev entry is outside our namespace. Kernel sectors are 512 bytes.
#[cfg(target_os = "linux")]
fn disk_stats(text: &str) -> std::collections::HashMap<u64, (u64, u64)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let major = fields.next()?.parse().ok()?;
            let minor = fields.next()?.parse().ok()?;
            let read = fields.nth(3)?.parse::<u64>().ok()?.checked_mul(512)?;
            let written = fields.nth(3)?.parse::<u64>().ok()?.checked_mul(512)?;
            Some((libc::makedev(major, minor), (read, written)))
        })
        .collect()
}

#[cfg(windows)]
fn disk_io(d: &sysinfo::Disk) -> Option<(u64, u64)> {
    let u = d.usage();
    Some((u.total_read_bytes, u.total_written_bytes))
}

// Partition gaps include alignment and partition-table metadata. A raw disk
// may itself hold a filesystem, so do not report it as entirely unallocated.
pub(super) fn gaps(size: u64, mut parts: Vec<(Option<u64>, u64)>) -> Option<u64> {
    if parts.is_empty() {
        return None;
    }
    parts.sort_unstable();
    let mut end = 0;
    let mut free = 0;
    for (start, len) in parts {
        let start = start?;
        free += start.checked_sub(end)?;
        end = start.checked_add(len)?;
        if end > size {
            return None;
        }
    }
    Some(free + (size - end))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partition_gaps_reject_missing_overlapping_and_out_of_bounds_extents() {
        assert_eq!(gaps(100, vec![(Some(60), 25), (Some(5), 50)]), Some(25));
        assert_eq!(gaps(100, vec![]), None);
        assert_eq!(gaps(100, vec![(None, 10)]), None);
        assert_eq!(gaps(100, vec![(Some(5), 50), (Some(30), 20)]), None);
        assert_eq!(gaps(100, vec![(Some(75), 40)]), None);
        assert_eq!(gaps(u64::MAX, vec![(Some(u64::MAX), 1)]), None);
    }

    #[test]
    fn errors_preserve_categories() {
        assert_eq!(error(sysinfo::Error::Unsupported), SourceError::Unsupported);
        assert_eq!(
            io_error(std::io::ErrorKind::PermissionDenied.into()),
            SourceError::Denied
        );
        assert_eq!(
            io_error(std::io::ErrorKind::NotFound.into()),
            SourceError::Unavailable
        );
    }
    #[test]
    #[cfg(target_os = "linux")]
    fn disk_counters_match_mount_device_numbers_and_ignore_truncated_rows() {
        let stats = disk_stats("8 1 sda1 1 2 3 4 5 6 7 8 9 10 11\n8 2 sda2 1 2");
        assert_eq!(stats.len(), 1);
        assert_eq!(stats[&libc::makedev(8, 1)], (1536, 3584));
    }
}

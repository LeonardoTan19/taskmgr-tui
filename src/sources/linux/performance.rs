use super::storage::Layout;
use crate::core::{DiskCounters, DiskLayout, GpuInfo, NetworkCounters, SourceError, SystemInfo};
use crate::sources::io_error;
use crate::sources::{
    DiskSource, GpuSource, NetworkSource, SystemSource,
    performance::{gpu_rows, init, network_rows, system_info},
    storage::volume,
};

#[derive(Default)]
pub(in crate::sources) struct System(Option<sysinfo::System>);

#[derive(Default)]
pub(in crate::sources) struct Disks(Option<sysinfo::Disks>);

#[derive(Default)]
pub(in crate::sources) struct Networks(Option<sysinfo::Networks>);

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
        for entry in std::fs::read_dir("/sys/class/net").map_err(io_error)? {
            let p = entry.map_err(io_error)?.path();
            for field in ["rx_bytes", "tx_bytes"] {
                std::fs::File::open(p.join("statistics").join(field)).map_err(io_error)?;
            }
        }
        let s = init(&mut self.0, sysinfo::Networks::new)?;
        s.refresh(true);
        Ok(network_rows(s))
    }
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
        let layout = Layout::read();
        let rows = s
            .iter()
            .map(|d| {
                let parent = layout.parent(d.mount_point(), d.id());
                let io = d.id().and_then(|id| stats.get(&id).copied());
                volume(
                    d,
                    DiskLayout {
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_counters_match_mount_device_numbers_and_ignore_truncated_rows() {
        let stats = disk_stats("8 1 sda1 1 2 3 4 5 6 7 8 9 10 11\n8 2 sda2 1 2");
        assert_eq!(stats.len(), 1);
        assert_eq!(stats[&libc::makedev(8, 1)], (1536, 3584));
    }
}

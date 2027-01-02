//! Byte counters are cumulative at the source boundary. The UI receives rates
//! in bytes per second and percentages normalized to the range 0..=100.
#[derive(Clone, Debug, Default)]
pub struct SystemInfo {
    pub cpu_percent: Option<f32>,
    pub cores: Vec<Option<f32>>,
    pub memory_used: u64,
    pub memory_total: u64,
    pub memory_available: u64,
    pub swap_used: u64,
    pub swap_total: u64,
}

fn usage_percent(used: u64, total: u64) -> Option<f32> {
    if total == 0 || used > total {
        return None;
    }
    Some((100. * used as f64 / total as f64) as f32)
}

impl SystemInfo {
    pub fn memory_percent(&self) -> Option<f32> {
        usage_percent(self.memory_used, self.memory_total)
    }

    pub fn swap_percent(&self) -> Option<f32> {
        usage_percent(self.swap_used, self.swap_total)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskKind {
    #[default]
    Volume,
    Device,
    Partition,
    Virtual,
}

#[derive(Clone, Debug, Default)]
pub struct DiskLayout {
    /// Device or mount path without the model or source in the full display name.
    pub short_name: Option<String>,
    pub kind: DiskKind,
    pub parent: Option<String>,
    pub backing: Vec<String>,
    pub unallocated: Option<u64>,
    pub filesystem: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskTime {
    #[cfg_attr(windows, allow(dead_code))]
    BusyMs(u64),
    // Windows reports both counters in the same 100 ns units.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Idle { idle: u64, query: u64 },
}

#[derive(Clone, Debug, Default)]
pub struct DiskCounters {
    pub layout: DiskLayout,
    pub id: String,
    pub name: String,
    pub total: u64,
    pub available: u64,
    pub read_bytes: Option<u64>,
    pub write_bytes: Option<u64>,
    pub time: Option<DiskTime>,
}

#[derive(Clone, Debug, Default)]
pub struct DiskInfo {
    pub layout: DiskLayout,
    pub id: String,
    pub name: String,
    pub total: u64,
    pub available: u64,
    pub read_bps: Option<u64>,
    pub write_bps: Option<u64>,
    pub active_percent: Option<f32>,
}

/// Negotiated link rates in bits per second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkSpeed {
    pub rx: u64,
    pub tx: u64,
    pub duplex: Option<Duplex>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Duplex {
    Full,
    Half,
}

#[derive(Clone, Debug, Default)]
pub struct NetworkCounters {
    pub id: String,
    pub name: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub link: Option<LinkSpeed>,
}

#[derive(Clone, Debug, Default)]
pub struct NetworkInfo {
    pub link: Option<LinkSpeed>,
    pub id: String,
    pub name: String,
    pub rx_bps: Option<u64>,
    pub tx_bps: Option<u64>,
    pub utilization: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct GpuInfo {
    pub id: String,
    pub name: String,
    pub usage: Option<f32>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
}

impl DiskInfo {
    pub fn used_bytes(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    pub fn used_percent(&self) -> Option<f32> {
        usage_percent(self.used_bytes(), self.total)
    }

    // A missing device rate makes that direction unknown for the whole sample.
    // Without device topology, callers retain the mount-level peak.
    pub fn device_total(rows: &[Self]) -> Option<(usize, [Option<u64>; 2])> {
        let mut seen = std::collections::HashSet::new();
        let mut total = [Some(0u64); 2];
        for disk in rows {
            if disk.layout.kind != DiskKind::Device || !seen.insert(&disk.id) {
                continue;
            }
            for (sum, rate) in total.iter_mut().zip([disk.read_bps, disk.write_bps]) {
                *sum = sum.and_then(|n| n.checked_add(rate?));
            }
        }
        (!seen.is_empty()).then_some((seen.len(), total))
    }
}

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

#[derive(Clone, Debug, Default)]
pub struct DiskCounters {
    pub id: String,
    pub name: String,
    pub total: u64,
    pub available: u64,
    pub read_bytes: Option<u64>,
    pub write_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct DiskInfo {
    pub id: String,
    pub name: String,
    pub total: u64,
    pub available: u64,
    pub read_bps: Option<u64>,
    pub write_bps: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct NetworkCounters {
    pub id: String,
    pub name: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct NetworkInfo {
    pub id: String,
    pub name: String,
    pub rx_bps: Option<u64>,
    pub tx_bps: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct GpuInfo {
    pub id: String,
    pub name: String,
    pub usage: Option<f32>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
}

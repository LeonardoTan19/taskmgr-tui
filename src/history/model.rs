//! Shared data types for automatic resource history.
//! History is strictly read-only: no command line, executable path, username,
//! connection address, or process-termination capability is stored here.
use std::path::PathBuf;

/// Runtime configuration for automatic resource history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryConfig {
    pub enabled: bool,
    pub interval_secs: u64,
    pub recent_minutes: u64,
    pub retention_days: u64,
    pub max_size_mb: u64,
    pub downsample_after_days: u64,
    pub process_limit: usize,
    pub record_processes: bool,
    pub record_disk: bool,
    pub record_network: bool,
    pub record_gpu: bool,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_secs: 5,
            recent_minutes: 10,
            retention_days: 30,
            max_size_mb: 2048,
            downsample_after_days: 7,
            process_limit: 20,
            record_processes: true,
            record_disk: true,
            record_network: true,
            record_gpu: true,
        }
    }
}

impl HistoryConfig {
    pub fn interval_ms(self) -> i64 {
        (self.interval_secs.max(1) as i64).saturating_mul(1000)
    }

    pub fn recent_ms(self) -> i64 {
        (self.recent_minutes.max(1) as i64).saturating_mul(60_000)
    }

    pub fn retention_ms(self) -> i64 {
        (self.retention_days.max(1) as i64).saturating_mul(86_400_000)
    }

    pub fn downsample_after_ms(self) -> i64 {
        (self.downsample_after_days.max(1) as i64).saturating_mul(86_400_000)
    }

    pub fn max_size_bytes(self) -> u64 {
        self.max_size_mb.max(1).saturating_mul(1024 * 1024)
    }
}

/// Storage granularity tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Granularity {
    /// Raw valid samples held in memory for recent zoom.
    Raw = 0,
    /// Short-term persisted windows (default 5s).
    Short = 1,
    /// Long-term downsampled windows (default 60s).
    Long = 2,
}

impl Granularity {
    pub fn from_db(value: i64) -> Option<Self> {
        match value {
            0 => Some(Self::Raw),
            1 => Some(Self::Short),
            2 => Some(Self::Long),
            _ => None,
        }
    }

    pub fn duration_ms(self, short_interval_ms: i64) -> i64 {
        match self {
            Self::Raw => 0,
            Self::Short => short_interval_ms.max(1000),
            Self::Long => 60_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MetricKind {
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
}

impl MetricKind {
    pub const ALL: [Self; 5] = [
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Network,
        Self::Gpu,
    ];

    pub fn next(self) -> Self {
        match self {
            Self::Cpu => Self::Memory,
            Self::Memory => Self::Disk,
            Self::Disk => Self::Network,
            Self::Network => Self::Gpu,
            Self::Gpu => Self::Cpu,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Cpu => Self::Gpu,
            Self::Memory => Self::Cpu,
            Self::Disk => Self::Memory,
            Self::Network => Self::Disk,
            Self::Gpu => Self::Network,
        }
    }
}

/// Sorted, disjoint half-open time spans `[start_ms, end_ms)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpanSet(Vec<(i64, i64)>);

impl SpanSet {
    pub fn add(&mut self, start: i64, end: i64) {
        if start >= end {
            return;
        }
        self.0.push((start, end));
        self.0.sort_unstable();
        let mut merged: Vec<(i64, i64)> = Vec::with_capacity(self.0.len());
        for (s, e) in self.0.drain(..) {
            if let Some(last) = merged.last_mut()
                && s <= last.1
            {
                last.1 = last.1.max(e);
                continue;
            }
            merged.push((s, e));
        }
        self.0 = merged;
    }

    pub fn overlaps(&self, start: i64, end: i64) -> bool {
        start < end && self.0.iter().any(|&(s, e)| s < end && e > start)
    }

    pub fn total_ms(&self) -> u64 {
        self.0.iter().fold(0u64, |acc, &(s, e)| {
            acc.saturating_add(e.saturating_sub(s).max(0) as u64)
        })
    }

    pub fn bounds(&self) -> Option<(i64, i64)> {
        let first = self.0.first()?.0;
        let last = self.0.last()?.1;
        Some((first, last))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Additive summary of valid readings.
/// Never average averages: always merge with total sum / total count.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stat {
    pub sum: f64,
    pub count: u32,
    pub max: f64,
    /// UTC milliseconds of the first sample reaching `max`.
    pub max_at_ms: i64,
}

impl Stat {
    #[cfg(test)]
    pub fn single(value: f64, at_ms: i64) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        Some(Self {
            sum: value,
            count: 1,
            max: value,
            max_at_ms: at_ms,
        })
    }

    pub fn push(&mut self, value: f64, at_ms: i64) {
        if !value.is_finite() {
            return;
        }
        if self.count == 0 {
            self.sum = value;
            self.count = 1;
            self.max = value;
            self.max_at_ms = at_ms;
            return;
        }
        self.sum += value;
        self.count = self.count.saturating_add(1);
        // Preserve the earliest peak timestamp on ties.
        if value > self.max || (value == self.max && at_ms < self.max_at_ms) {
            self.max = value;
            self.max_at_ms = at_ms;
        }
    }

    pub fn merge(&mut self, other: &Self) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = *other;
            return;
        }
        self.sum += other.sum;
        self.count = self.count.saturating_add(other.count);
        if other.max > self.max || (other.max == self.max && other.max_at_ms < self.max_at_ms) {
            self.max = other.max;
            self.max_at_ms = other.max_at_ms;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn avg(&self) -> Option<f64> {
        (self.count > 0).then(|| self.sum / f64::from(self.count))
    }

    pub fn peak(&self) -> Option<(f64, i64)> {
        (self.count > 0).then_some((self.max, self.max_at_ms))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum DeviceKind {
    Disk = 0,
    Network = 1,
    Gpu = 2,
}

impl DeviceKind {
    pub fn from_db(value: i64) -> Option<Self> {
        match value {
            0 => Some(Self::Disk),
            1 => Some(Self::Network),
            2 => Some(Self::Gpu),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceFrame {
    pub kind: DeviceKind,
    pub device_id: String,
    pub name: String,
    /// Disk read_bps, Network rx_bps, or GPU usage %.
    pub primary: Stat,
    /// Disk write_bps, Network tx_bps, or GPU memory used bytes.
    pub secondary: Stat,
    /// Disk active_percent, Network utilization %, or GPU memory total bytes.
    pub tertiary: Stat,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessFrame {
    pub instance_key: String,
    pub pid: u32,
    pub start_time: u64,
    pub name: String,
    pub identity_verified: bool,
    pub cpu: Stat,
    pub memory: Stat,
    pub disk_bps: Stat,
    pub disk_bytes_est: u64,
    pub network_bps: Stat,
    pub network_bytes_est: u64,
    pub network_partial: bool,
    pub gpu: Stat,
    pub recorded_ms: u64,
    pub partial: bool,
    pub exited: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    pub recorded_ms: u64,
    pub expected_ms: u64,
    pub partial: bool,
    pub dropped: u64,
}

/// A persisted half-open time frame `[window_start_ms, window_end_ms)`.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemFrame {
    pub session_id: String,
    pub segment_id: u64,
    pub granularity: Granularity,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub coverage: Coverage,
    pub cpu: Stat,
    pub memory_used: Stat,
    pub memory_total: u64,
    pub swap_used: Stat,
    pub swap_total: u64,
    pub disk_read: Stat,
    pub disk_write: Stat,
    pub disk_total: Stat,
    pub network_rx: Stat,
    pub network_tx: Stat,
    pub network_total: Stat,
    pub gpu: Stat,
    pub gpu_mem_used: Stat,
    pub gpu_mem_total: u64,
    pub devices: Vec<DeviceFrame>,
    pub processes: Vec<ProcessFrame>,
}

impl SystemFrame {
    pub fn metric_stat(&self, metric: MetricKind) -> Stat {
        match metric {
            MetricKind::Cpu => self.cpu,
            MetricKind::Memory => self.memory_used,
            MetricKind::Disk => self.disk_total,
            MetricKind::Network => self.network_total,
            MetricKind::Gpu => self.gpu,
        }
    }
}

/// Exact combined directional rate for a single sample instant.
pub fn combine_pair(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.saturating_add(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

#[derive(Clone, Debug)]
pub struct RawSystemSample {
    pub cpu_percent: Option<f64>,
    pub memory_used: u64,
    pub memory_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
}

#[derive(Clone, Debug)]
pub struct RawDeviceSample {
    pub kind: DeviceKind,
    pub device_id: String,
    pub name: String,
    pub primary: Option<f64>,
    pub secondary: Option<f64>,
    pub tertiary: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct RawProcessSample {
    pub instance_key: String,
    pub pid: u32,
    pub start_time: u64,
    pub name: String,
    pub identity_verified: bool,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: u64,
    pub disk_bps: Option<u64>,
    pub network_bps: Option<u64>,
    pub network_partial: bool,
    pub gpu_percent: Option<f64>,
    pub exited: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RawSource {
    System,
    Disks,
    Networks,
    Gpus,
    Processes,
}

#[derive(Clone, Debug)]
pub enum RawPayload {
    System(RawSystemSample),
    Disks {
        total_read_bps: Option<u64>,
        total_write_bps: Option<u64>,
        devices: Vec<RawDeviceSample>,
    },
    Networks {
        total_rx_bps: Option<u64>,
        total_tx_bps: Option<u64>,
        devices: Vec<RawDeviceSample>,
    },
    Gpus {
        peak_usage: Option<f64>,
        mem_used_total: Option<u64>,
        mem_total: Option<u64>,
        devices: Vec<RawDeviceSample>,
    },
    Processes(Vec<RawProcessSample>),
}

#[derive(Clone, Debug)]
pub struct RawEvent {
    pub source: RawSource,
    pub wall_ms: i64,
    pub mono_ms: u64,
    pub interval_ms: u64,
    pub payload: RawPayload,
}

/// Why a recorded history timeline has an empty gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum GapReason {
    Sleep = 1,
    NotRunning = 2,
    Disabled = 3,
    ClockJump = 4,
    Unknown = 5,
}

impl GapReason {
    pub fn from_db(value: i64) -> Option<Self> {
        match value {
            1 => Some(Self::Sleep),
            2 => Some(Self::NotRunning),
            3 => Some(Self::Disabled),
            4 => Some(Self::ClockJump),
            5 => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// An explicit recorded interruption span `[start_ms, end_ms)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GapMarker {
    pub start_ms: i64,
    pub end_ms: i64,
    pub reason: GapReason,
}

/// Output of `Collector::accept` carrying the verified segment ID and true
/// monotonic duration `[wall_ms - covered_ms, wall_ms)` covered by this sample.
#[derive(Clone, Debug)]
pub struct AcceptedEvent {
    pub segment_id: u64,
    pub segmented: bool,
    pub covered_ms: u64,
    pub gap: Option<GapMarker>,
    pub event: RawEvent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriterMode {
    Disabled,
    Writing,
    ReadOnlyOtherWriter,
    ReadOnlyError,
    QuotaPaused,
}

#[derive(Clone, Debug)]
pub struct HistoryStatus {
    pub enabled: bool,
    pub mode: WriterMode,
    pub db_path: Option<PathBuf>,
    pub storage_bytes: u64,
    pub max_size_bytes: u64,
    pub range_start_ms: Option<i64>,
    pub range_end_ms: Option<i64>,
    pub dropped_samples: u64,
    pub owner_pid: Option<u32>,
    pub last_error: Option<String>,
}

impl Default for HistoryStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: WriterMode::Disabled,
            db_path: None,
            storage_bytes: 0,
            max_size_bytes: HistoryConfig::default().max_size_bytes(),
            range_start_ms: None,
            range_end_ms: None,
            dropped_samples: 0,
            owner_pid: None,
            last_error: None,
        }
    }
}

/// Zoom presets defined in docs/HISTORY.md.
pub const ZOOM_PRESETS_MS: &[i64] = &[
    5 * 60_000,      // 5m
    15 * 60_000,     // 15m
    60 * 60_000,     // 1h
    6 * 3_600_000,   // 6h
    24 * 3_600_000,  // 1d
    3 * 86_400_000,  // 3d
    7 * 86_400_000,  // 7d
    30 * 86_400_000, // 30d
];

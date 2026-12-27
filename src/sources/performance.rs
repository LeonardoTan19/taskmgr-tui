use super::{io_error, platform::performance as native};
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

pub fn system_source() -> impl SystemSource {
    native::System::default()
}

pub fn disk_source() -> impl DiskSource {
    native::Disks::default()
}

pub fn network_source() -> impl NetworkSource {
    native::Networks::default()
}

pub fn gpu_source() -> impl GpuSource {
    native::Gpus::default()
}

fn error(e: sysinfo::Error) -> SourceError {
    match e {
        sysinfo::Error::Unsupported => SourceError::Unsupported,
        sysinfo::Error::Io(e) => io_error(e),
        _ => SourceError::Unavailable,
    }
}

pub(crate) fn machine_info() -> crate::core::MachineInfo {
    use sysinfo::System;
    let processor = System::new().map_err(error).and_then(|mut system| {
        system.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
        system
            .cpus()
            .iter()
            .map(|cpu| cpu.brand().trim())
            .find(|brand| !brand.is_empty())
            .map(str::to_owned)
            .ok_or(SourceError::Unavailable)
    });
    crate::core::MachineInfo {
        os: System::long_os_version().map_err(error),
        kernel: System::kernel_version().map_err(error),
        arch: System::cpu_arch(),
        processor,
        physical: System::physical_core_count().map_err(error),
        uptime: System::uptime().map_err(error),
    }
}

pub(super) fn init<T>(
    slot: &mut Option<T>,
    new: impl FnOnce() -> Result<T, sysinfo::Error>,
) -> Result<&mut T, SourceError> {
    if slot.is_none() {
        *slot = Some(new().map_err(error)?);
    }
    slot.as_mut().ok_or(SourceError::Unavailable)
}

pub(super) fn system_info(s: &sysinfo::System) -> Result<SystemInfo, SourceError> {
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

pub(super) fn network_rows(s: &sysinfo::Networks) -> Vec<NetworkCounters> {
    let mut rows: Vec<_> = s
        .iter()
        .map(|(n, d)| NetworkCounters {
            id: format!("{n:?}:{}", d.mac_address()),
            name: n.to_string_lossy().into_owned(),
            rx_bytes: d.total_received(),
            tx_bytes: d.total_transmitted(),
            ..Default::default()
        })
        .collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    rows
}

pub(super) fn gpu_rows(s: &sysinfo::Gpus) -> Vec<GpuInfo> {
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
    rows
}
#[cfg(test)]
mod tests {
    use super::*;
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
}

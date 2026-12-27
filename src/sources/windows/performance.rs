use super::storage::Layout;
use crate::core::{DiskCounters, DiskLayout, GpuInfo, NetworkCounters, SourceError, SystemInfo};
use crate::sources::{
    DiskSource, GpuSource, NetworkSource, SystemSource,
    performance::{gpu_rows, init, network_rows, system_info},
    storage::volume,
};

#[derive(Default)]
pub(in crate::sources) struct System(Option<sysinfo::System>);

#[derive(Default)]
pub(in crate::sources) struct Disks(Option<sysinfo::Disks>, Layout);

#[derive(Default)]
pub(in crate::sources) struct Networks(Option<sysinfo::Networks>);

#[derive(Default)]
pub(in crate::sources) struct Gpus(Option<sysinfo::Gpus>);

impl SystemSource for System {
    fn sample(&mut self) -> Result<SystemInfo, SourceError> {
        let s = init(&mut self.0, sysinfo::System::new)?;
        s.refresh_cpu_usage();
        s.refresh_memory();
        system_info(s)
    }
}

impl NetworkSource for Networks {
    fn sample(&mut self) -> Result<Vec<NetworkCounters>, SourceError> {
        let s = init(&mut self.0, sysinfo::Networks::new)?;
        s.refresh(true);
        let mut rows = network_rows(s);
        for row in &mut rows {
            row.link = super::link::read(&row.name);
        }
        Ok(rows)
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
        let s = init(&mut self.0, sysinfo::Disks::new)?;
        s.refresh(true);
        let layout = &mut self.1;
        layout.refresh();
        let rows = s
            .iter()
            .map(|d| {
                let (parent, backing) = layout.mount(d.mount_point());
                let io = d.usage();
                volume(
                    d,
                    DiskLayout {
                        parent,
                        backing,
                        ..Default::default()
                    },
                    Some((io.total_read_bytes, io.total_written_bytes)),
                )
            })
            .collect();
        Ok(layout.combine(rows))
    }
}

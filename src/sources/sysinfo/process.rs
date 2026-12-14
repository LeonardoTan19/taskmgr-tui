use super::{ProcessSource, can_target, native};
use crate::core::{ProcessKey, ProcessRow, ProcessTarget, SourceError};
use std::collections::HashSet;
use sysinfo::{CpuRefreshKind, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};

#[derive(Default)]
pub(super) struct Sampler {
    system: Option<System>,
    previous: HashSet<(ProcessKey, Option<u64>)>,
}

impl ProcessSource for Sampler {
    fn sample(&mut self) -> Result<Vec<ProcessRow>, SourceError> {
        // Retry initialization after transient failures on the sampling thread.
        if self.system.is_none() {
            let mut system = System::new().map_err(|_| SourceError::Unavailable)?;
            system.refresh_cpu_list(CpuRefreshKind::nothing());
            self.system = Some(system);
        }
        let system = self.system.as_mut().ok_or(SourceError::Unavailable)?;
        let identities = native::Identities::before_refresh();
        let count = system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cpu()
                .with_memory(),
        );
        // A successful local enumeration must include at least this process.
        if count == 0 || system.processes().is_empty() {
            self.previous.clear();
            return Err(SourceError::Unavailable);
        }

        let mut seen = HashSet::with_capacity(count);
        let mut rows = Vec::with_capacity(count);
        for p in system.processes().values() {
            let key = ProcessKey {
                pid: p.pid().as_u32(),
                start_time: p.start_time(),
            };
            let target = if can_target(key.pid)
                && !matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead)
            {
                identities
                    .instance(key)
                    .map(|instance| ProcessTarget { key, instance })
            } else {
                None
            };
            let identity = (key, target.map(|target| target.instance));
            let cpu = p.cpu_usage();
            let cpu_percent =
                (self.previous.contains(&identity) && !system.cpus().is_empty() && cpu.is_finite())
                    .then(|| (cpu / system.cpus().len() as f32).clamp(0.0, 100.0));

            let mut name = p.name().to_string_lossy().into_owned();
            name.retain(|c| !c.is_control());
            rows.push(ProcessRow {
                parent: p.parent().map(|pid| pid.as_u32()),
                key,
                target,
                name,
                cpu_percent,
                memory_bytes: p.memory(),
            });
            seen.insert(identity);
        }
        self.previous = seen;
        rows.sort_unstable_by_key(|row| row.key.pid);
        Ok(rows)
    }
}

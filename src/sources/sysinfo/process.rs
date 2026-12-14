use super::{ProcessSource, can_target, native};
use crate::core::{ProcessKey, ProcessRow, ProcessTarget, SourceError};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use sysinfo::{CpuRefreshKind, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};

#[derive(Default)]
pub(super) struct Sampler {
    system: Option<System>,
    last: Option<Instant>,
    users: HashMap<sysinfo::Uid, String>,
    users_updated: Option<Instant>,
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
        // Account enumeration is more expensive than looking up a process UID.
        if self
            .users_updated
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(60))
        {
            self.users.clear();
            if let Ok(users) = sysinfo::Users::new_with_refreshed_list() {
                for user in users.iter().filter(|u| !u.name().is_empty()) {
                    self.users.insert(user.id().clone(), user.name().to_owned());
                }
            }
            self.users_updated = Some(Instant::now());
        }
        let identities = native::Identities::before_refresh();
        let count = system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cpu()
                .with_memory()
                .with_user(sysinfo::UpdateKind::Always)
                .with_exe(sysinfo::UpdateKind::Always)
                .with_disk_usage(),
        );
        // A successful local enumeration must include at least this process.
        if count == 0 || system.processes().is_empty() {
            self.previous.clear();
            return Err(SourceError::Unavailable);
        }

        let now = Instant::now();
        let elapsed = self.last.replace(now).map(|t| now.duration_since(t));
        let mut seen = HashSet::with_capacity(count);
        let mut rows = Vec::with_capacity(count);
        for p in system.processes().values() {
            let key = ProcessKey {
                pid: p.pid().as_u32(),
                start_time: p.start_time(),
            };
            let exited = matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead);
            let instance = if exited {
                None
            } else {
                identities.instance(key)
            };
            let target = instance
                .filter(|_| can_target(key.pid))
                .map(|instance| ProcessTarget { key, instance });
            let identity = (key, instance);
            let rate = |bytes: u64| -> Option<u64> {
                if instance.is_none() || !self.previous.contains(&identity) {
                    return None;
                }
                (u128::from(bytes) * 1_000_000_000)
                    .checked_div(elapsed?.as_nanos())?
                    .try_into()
                    .ok()
            };
            let io = p.disk_usage();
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
                user: p.effective_user_id().or_else(|| p.user_id()).map(|id| {
                    self.users
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.to_string())
                }),
                cpu_percent,
                metrics: crate::core::ProcessMetrics {
                    instance,
                    exited,
                    exe: p.exe().map(|v| v.to_string_lossy().into_owned()),
                    virtual_memory: p.virtual_memory(),
                    read_bps: rate(io.read_bytes),
                    write_bps: rate(io.written_bytes),
                },
                memory_bytes: p.memory(),
            });
            seen.insert(identity);
        }
        self.previous = seen;
        rows.sort_unstable_by_key(|row| row.key.pid);
        Ok(rows)
    }
}

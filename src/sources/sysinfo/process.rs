use super::{ProcessDemand, ProcessSource, can_target, native};
use crate::core::{ProcessKey, ProcessMetrics, ProcessRow, SourceError};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use sysinfo::{CpuRefreshKind, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};

#[derive(Default)]
pub(super) struct Sampler {
    #[cfg(windows)]
    applications: bool,
    system: Option<System>,
    details: Option<Details>,
    users: HashMap<sysinfo::Uid, Arc<str>>,
    users_updated: Option<Instant>,
    previous: HashSet<(ProcessKey, Option<u64>)>,
}

impl ProcessSource for Sampler {
    #[cfg(windows)]
    fn applications(&mut self, enabled: bool) {
        self.applications = enabled;
    }

    fn sample(&mut self, demand: ProcessDemand) -> Result<Vec<ProcessRow>, SourceError> {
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
                    self.users.insert(user.id().clone(), Arc::from(user.name()));
                }
            }
            self.users_updated = Some(Instant::now());
        }
        let identities = native::Identities::before_refresh();
        let mut refresh = ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cpu()
            .with_memory()
            .with_user(sysinfo::UpdateKind::Always);
        if matches!(demand, ProcessDemand::Discover) {
            refresh = refresh.with_exe(sysinfo::UpdateKind::Always);
        }
        let count = system.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);
        // A successful local enumeration must include at least this process.
        if count == 0 || system.processes().is_empty() {
            self.previous.clear();
            self.details = None;
            return Err(SourceError::Unavailable);
        }

        // Keep targeted I/O refreshes separate from the full list's CPU baseline.
        let mut previous_details = self.details.take();
        let mut seen = HashSet::with_capacity(count);
        let mut rows = Vec::with_capacity(count);
        #[cfg(windows)]
        let desktop = self.applications.then(native::Desktop::capture).flatten();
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
            let identity = (key, instance);
            let metrics = match demand {
                ProcessDemand::Discover => Some(Box::new(ProcessMetrics {
                    exe: p.exe().map(|v| v.to_string_lossy().into_owned()),
                    virtual_memory: p.virtual_memory(),
                    ..Default::default()
                })),
                ProcessDemand::Details {
                    pid,
                    instance: expected,
                } if key.pid == pid
                    && instance.is_some()
                    && expected.is_none_or(|id| Some(id) == instance) =>
                {
                    self.details = previous_details
                        .take()
                        .filter(|d| d.pid == pid)
                        .or_else(|| Details::new(pid));
                    let extra = self
                        .details
                        .as_mut()
                        .and_then(|d| d.refresh(instance, &identities));
                    Some(Box::new(ProcessMetrics {
                        virtual_memory: p.virtual_memory(),
                        ..extra.unwrap_or_default()
                    }))
                }
                _ => None,
            };
            #[cfg(windows)]
            let metrics = {
                let mut metrics = metrics;
                if let (Some(desktop), Some(instance), Some(uid)) =
                    (&desktop, instance, p.user_id())
                    && let Some(app) = desktop.application(key.pid, instance, uid.to_string())
                {
                    metrics.get_or_insert_with(Default::default).application = Some(app);
                }
                metrics
            };
            let cpu = p.cpu_usage();
            let cpu_percent =
                (self.previous.contains(&identity) && !system.cpus().is_empty() && cpu.is_finite())
                    .then(|| (cpu / system.cpus().len() as f32).clamp(0.0, 100.0));

            let mut name = p.name().to_string_lossy().into_owned();
            name.retain(|c| !c.is_control());
            rows.push(ProcessRow {
                parent: p.parent().map(|pid| pid.as_u32()),
                key,
                instance,
                exited,
                can_terminate: can_target(key.pid),
                name,
                user: p.effective_user_id().or_else(|| p.user_id()).map(|id| {
                    if let Some(name) = self.users.get(id) {
                        return name.clone();
                    }
                    let name: Arc<str> = id.to_string().into();
                    self.users.insert(id.clone(), name.clone());
                    name
                }),
                cpu_percent,
                metrics,
                memory_bytes: p.memory(),
            });
            seen.insert(identity);
        }
        // The one-off name search cached every executable in sysinfo.
        // Don't retain those paths for the lifetime of a headless session.
        if matches!(demand, ProcessDemand::Discover) {
            self.system = None;
            seen.clear();
        }
        self.previous = seen;
        rows.sort_unstable_by_key(|row| row.key.pid);
        Ok(rows)
    }
}

struct Details {
    pid: u32,
    system: System,
    last: Option<(u64, Instant)>,
}

impl Details {
    fn new(pid: u32) -> Option<Self> {
        Some(Self {
            pid,
            system: System::new().ok()?,
            last: None,
        })
    }

    fn refresh(
        &mut self,
        expected: Option<u64>,
        identities: &native::Identities,
    ) -> Option<ProcessMetrics> {
        let previous = self.last.take();
        let pid = sysinfo::Pid::from_u32(self.pid);
        let count = self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_exe(sysinfo::UpdateKind::Always)
                .with_disk_usage(),
        );
        if count == 0 {
            return None;
        }
        let p = self.system.process(pid)?;
        let instance = identities.instance(ProcessKey {
            pid: self.pid,
            start_time: p.start_time(),
        })?;
        if expected != Some(instance) {
            return None;
        }
        let now = Instant::now();
        self.last = Some((instance, now));
        let elapsed = previous
            .filter(|(id, _)| *id == instance)
            .map(|(_, t)| now.duration_since(t));
        let rate = |bytes: u64| -> Option<u64> {
            (u128::from(bytes) * 1_000_000_000)
                .checked_div(elapsed?.as_nanos())?
                .try_into()
                .ok()
        };
        let io = p.disk_usage();
        Some(ProcessMetrics {
            application: None,
            exe: p.exe().map(|v| v.to_string_lossy().into_owned()),
            read_bps: rate(io.read_bytes),
            write_bps: rate(io.written_bytes),
            ..Default::default()
        })
    }
}

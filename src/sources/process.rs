use super::{ProcessDemand, can_target};
use crate::core::{ProcessKey, ProcessMetrics, ProcessRow};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use sysinfo::{ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};

#[derive(Default)]
pub(super) struct History {
    users: HashMap<sysinfo::Uid, Arc<str>>,
    users_updated: Option<Instant>,
    previous: HashSet<(ProcessKey, Option<u64>)>,
    details: Option<Details>,
}

impl History {
    pub fn refresh_users(&mut self) {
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
    }

    pub fn clear(&mut self) {
        self.previous.clear();
        self.details = None;
    }

    pub fn batch(&mut self, demand: ProcessDemand, cores: usize) -> Batch<'_> {
        // Only a verified detail request carries the I/O baseline into the next sample.
        let previous_details = self.details.take();
        Batch {
            history: self,
            previous_details,
            demand,
            cores,
        }
    }
}

pub(super) fn refresh_kind(discover: bool) -> ProcessRefreshKind {
    let mut refresh = ProcessRefreshKind::nothing()
        .without_tasks()
        .with_cpu()
        .with_memory()
        .with_user(sysinfo::UpdateKind::Always);
    if discover {
        refresh = refresh.with_exe(sysinfo::UpdateKind::Always);
    }
    refresh
}

pub(super) struct Batch<'a> {
    history: &'a mut History,
    previous_details: Option<Details>,
    demand: ProcessDemand,
    cores: usize,
}

impl Batch<'_> {
    pub fn row(
        &mut self,
        p: &sysinfo::Process,
        identify: impl Fn(ProcessKey) -> Option<u64>,
    ) -> ProcessRow {
        let cores = self.cores;
        let key = ProcessKey {
            pid: p.pid().as_u32(),
            start_time: p.start_time(),
        };
        let exited = matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead);

        let instance = if exited { None } else { identify(key) };
        let cpu = p.cpu_usage();
        let cpu_percent =
            (self.history.previous.contains(&(key, instance)) && cores > 0 && cpu.is_finite())
                .then(|| (cpu / cores as f32).clamp(0.0, 100.0));
        let metrics = match self.demand {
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
                // Keep targeted I/O refreshes separate from the full list's CPU baseline.
                self.history.details = self
                    .previous_details
                    .take()
                    .filter(|d| d.pid == pid)
                    .or_else(|| Details::new(pid));
                let extra = self
                    .history
                    .details
                    .as_mut()
                    .and_then(|d| d.refresh(instance, identify));
                Some(Box::new(ProcessMetrics {
                    virtual_memory: p.virtual_memory(),
                    ..extra.unwrap_or_default()
                }))
            }
            _ => None,
        };
        let users = &mut self.history.users;
        let mut name = p.name().to_string_lossy().into_owned();
        name.retain(|c| !c.is_control());
        ProcessRow {
            parent: p.parent().map(|pid| pid.as_u32()),
            key,
            instance,
            exited,
            can_terminate: can_target(key.pid),
            name,
            user: p.effective_user_id().or_else(|| p.user_id()).map(|id| {
                if let Some(name) = users.get(id) {
                    return name.clone();
                }
                let name: Arc<str> = id.to_string().into();
                users.insert(id.clone(), name.clone());
                name
            }),
            cpu_percent,
            metrics,
            memory_bytes: p.memory(),
        }
    }

    pub fn finish(self, rows: &mut [ProcessRow]) {
        rows.sort_unstable_by_key(|row| row.key.pid);
        self.history.previous.clear();
        if !matches!(self.demand, ProcessDemand::Discover) {
            self.history
                .previous
                .extend(rows.iter().map(|r| (r.key, r.instance)));
        }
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
        identify: impl FnOnce(ProcessKey) -> Option<u64>,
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
        let instance = identify(ProcessKey {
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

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
    #[cfg(test)]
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
        #[cfg(test)]
        {
            self.details = None;
        }
    }

    pub fn batch(&mut self, demand: ProcessDemand, cores: usize) -> Batch<'_> {
        // Only a verified detail request carries the I/O baseline into the next sample.
        #[cfg(test)]
        let previous_details = self.details.take();
        Batch {
            history: self,
            #[cfg(test)]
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
    #[cfg(test)]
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
            #[cfg(test)]
            ProcessDemand::Discover => Some(Box::new(ProcessMetrics {
                exe: p.exe().map(|v| v.to_string_lossy().into_owned()),
                virtual_memory: p.virtual_memory(),
                ..Default::default()
            })),
            #[cfg(test)]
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
                    .and_then(|d| d.refresh(instance, identify, false));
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
        if !self.demand.is_discovery() {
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
    last_disk: Option<[u64; 2]>,
}

impl Details {
    fn new(pid: u32) -> Option<Self> {
        Some(Self {
            pid,
            system: System::new().ok()?,
            last: None,
            last_disk: None,
        })
    }

    fn refresh(
        &mut self,
        expected: Option<u64>,
        identify: impl FnOnce(ProcessKey) -> Option<u64>,
        inspect: bool,
    ) -> Option<ProcessMetrics> {
        let previous = self.last.take();
        let previous_disk = self.last_disk.take();
        let pid = sysinfo::Pid::from_u32(self.pid);
        let mut kind = ProcessRefreshKind::nothing()
            .without_tasks()
            .with_exe(sysinfo::UpdateKind::Always);
        if inspect {
            kind = kind
                .with_cmd(sysinfo::UpdateKind::Always)
                .with_cwd(sysinfo::UpdateKind::Always);
        } else {
            kind = kind.with_disk_usage();
        }
        let count =
            self.system
                .refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, kind);
        if count == 0 {
            return None;
        }
        let p = self.system.process(pid)?;
        // Read before the final instance check. Generic Windows I/O includes
        // non-disk operations and must not feed the interactive disk graph.
        let disk = inspect.then(|| super::disk_reader()(self.pid));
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
        let rate = |bytes: u64| crate::common::bytes_per_second(bytes.into(), elapsed?);
        let (read_bps, write_bps, disk_error) = match disk {
            Some(Ok(current)) => {
                self.last_disk = Some(current);
                let direction = |i: usize| rate(current[i].checked_sub(previous_disk?[i])?);
                (direction(0), direction(1), None)
            }
            Some(Err(error)) => (None, None, Some(error)),
            None => {
                let io = p.disk_usage();
                (rate(io.read_bytes), rate(io.written_bytes), None)
            }
        };
        Some(ProcessMetrics {
            profile: inspect.then(|| {
                Box::new(crate::core::Profile {
                    disk_error,
                    exe: p.exe().map(|v| v.to_string_lossy().into_owned()),
                    read_bps,
                    write_bps,
                    status: p.status().to_string(),
                    cwd: p.cwd().map(|path| path.to_string_lossy().into_owned()),
                    command: (!p.cmd().is_empty()).then(|| {
                        p.cmd()
                            .iter()
                            .map(|arg| arg.to_string_lossy())
                            .collect::<Vec<_>>()
                            .join(" ")
                    }),
                })
            }),
            application: None,
            #[cfg(test)]
            exe: p
                .exe()
                .filter(|_| !inspect)
                .map(|v| v.to_string_lossy().into_owned()),
            #[cfg(test)]
            read_bps,
            #[cfg(test)]
            write_bps,
            ..Default::default()
        })
    }
}

// Keep the interactive baseline independent of a concurrent recording.
#[derive(Default)]
pub(crate) struct Inspector(Option<(crate::core::ProcessTarget, Details)>);

impl Inspector {
    pub fn enrich(&mut self, rows: &mut [ProcessRow], target: Option<crate::core::ProcessTarget>) {
        let previous = self.0.take();
        let Some(target) = target else { return };
        let Some(row) = rows
            .iter_mut()
            .find(|r| r.key == target.key && r.instance == Some(target.instance) && !r.exited)
        else {
            return;
        };
        let Some(mut details) = previous
            .filter(|(id, _)| *id == target)
            .map(|(_, d)| d)
            .or_else(|| Details::new(target.key.pid))
        else {
            return;
        };
        let ids = super::platform::process::Identities::before_refresh();
        if let Some(extra) = details.refresh(row.instance, |key| ids.instance(key), true) {
            let metrics = row.metrics.get_or_insert_with(Default::default);
            metrics.profile = extra.profile;
            self.0 = Some((target, details));
        }
    }
}

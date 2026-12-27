use std::{
    io,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};

use crate::{
    common::{Interval, Intervals, Sampling, join_until},
    sources::{ProcessDemand, ProcessSource, process_source},
};

use super::{Snapshot, diff, store::Store, worker::Worker};
use crate::{
    core::Domain,
    sources::{Native, ServiceSource, SessionSource, StartupSource},
};

impl Sampling {
    fn active_on(self, page: Domain) -> bool {
        self.domain() == page
            || (page == Domain::System && self.domain() == Domain::Performance)
            || (page == Domain::Processes
                && matches!(self, Self::System | Self::Disks | Self::Networks))
    }

    fn domain(self) -> Domain {
        match self {
            Self::System | Self::Disks | Self::Networks | Self::Gpus => Domain::Performance,
            Self::Processes | Self::Traffic => Domain::Processes,
            Self::Services => Domain::Services,
            Self::Startup => Domain::Startup,
            Self::Sessions => Domain::Sessions,
            Self::Endpoints => Domain::Network,
        }
    }
}

#[derive(Clone, Copy)]
pub struct SamplingConfig {
    pub intervals: Intervals,
    pub background_multiplier: u32,
}

#[derive(Clone, Copy)]
struct Schedule {
    sampling: SamplingConfig,
    active: Domain,
    recording: bool,
}

impl Schedule {
    fn interval(self, kind: Sampling) -> Duration {
        if kind == Sampling::Traffic {
            return super::worker::PAUSED;
        }
        let active = kind.active_on(self.active)
            || self.recording && matches!(kind.domain(), Domain::Performance | Domain::Processes);
        match self.sampling.intervals.get(kind) {
            Interval::Periodic(base) | Interval::Foreground(base) if active => base,
            Interval::Periodic(base) if kind != Sampling::Endpoints => {
                base.saturating_mul(self.sampling.background_multiplier)
            }
            _ => super::worker::PAUSED,
        }
    }

    fn worker(
        self,
        kind: Sampling,
        spawn: impl FnOnce(Duration) -> io::Result<Worker>,
    ) -> io::Result<(Sampling, Worker)> {
        Ok((kind, spawn(self.interval(kind))?))
    }
}

// The recording owns this request. Dropping it restores list-only sampling
// even when the writer exits with an error.
pub struct Tracking {
    pid: u32,
    instance: u64,
    first: Mutex<Option<SyncSender<Option<String>>>>,
}
type Requests = Arc<Mutex<Weak<Tracking>>>;

pub struct Sampler {
    requests: Requests,
    store: Arc<Store>,
    workers: Vec<(Sampling, Worker)>,
}

impl Sampler {
    pub fn track(&self, pid: u32, instance: u64) -> (Arc<Tracking>, Receiver<Option<String>>) {
        let (tx, rx) = sync_channel(1);
        let tracking = Arc::new(Tracking {
            pid,
            instance,
            first: Mutex::new(Some(tx)),
        });
        *self.requests.lock().unwrap() = Arc::downgrade(&tracking);
        self.refresh(Domain::Processes);
        (tracking, rx)
    }

    pub fn store(&self) -> Arc<Store> {
        self.store.clone()
    }

    pub fn start(sampling: SamplingConfig, points: usize) -> io::Result<Self> {
        let plan = Schedule {
            sampling,
            active: Domain::default(),
            recording: false,
        };
        let mut sampler = Self::performance(plan, points.max(1))?;
        let store = &sampler.store;
        store
            .subscriptions
            .process_rates
            .store(true, std::sync::atomic::Ordering::Relaxed);
        sampler.workers.extend([
            plan.worker(Sampling::Processes, |interval| {
                Self::processes(
                    store,
                    interval,
                    None,
                    sampler.requests.clone(),
                    process_source,
                    ProcessDemand::List,
                )
            })?,
            plan.worker(Sampling::Services, |interval| {
                Worker::spawn(
                    store,
                    "services",
                    interval,
                    0,
                    |s| &mut s.services,
                    None,
                    || |_| Native.services(),
                )
            })?,
            plan.worker(Sampling::Startup, |interval| {
                Worker::spawn(
                    store,
                    "startup",
                    interval,
                    0,
                    |s| &mut s.startup,
                    None,
                    || |_| Native.startup(),
                )
            })?,
            plan.worker(Sampling::Sessions, |interval| {
                Worker::spawn(
                    store,
                    "sessions",
                    interval,
                    0,
                    |s| &mut s.sessions,
                    None,
                    || |_| Native.sessions(),
                )
            })?,
            plan.worker(Sampling::Traffic, |interval| {
                let request = store.subscriptions.inspection.clone();
                Worker::spawn(
                    store,
                    "process-traffic",
                    interval,
                    0,
                    |s| &mut s.traffic,
                    None,
                    move || super::traffic::sampler(request),
                )
            })?,
            plan.worker(Sampling::Endpoints, |interval| {
                let inspection = store.subscriptions.inspection.clone();
                Worker::spawn(
                    store,
                    "endpoints",
                    interval,
                    0,
                    |s| &mut s.endpoints,
                    None,
                    move || move |_| super::endpoints::sample_with_inspection(&inspection),
                )
            })?,
        ]);
        Ok(sampler)
    }

    pub fn headless(
        sampling: SamplingConfig,
        first: Option<SyncSender<Snapshot>>,
        pid: Option<u32>,
    ) -> io::Result<Self> {
        let plan = Schedule {
            sampling,
            active: Domain::Processes,
            recording: true,
        };
        let mut sampler = Self::performance(plan, 0)?;
        if first.is_some() {
            sampler
                .workers
                .push(plan.worker(Sampling::Processes, |interval| {
                    Self::processes(
                        &sampler.store,
                        interval,
                        first,
                        sampler.requests.clone(),
                        process_source,
                        pid.map_or(ProcessDemand::Discover, |pid| ProcessDemand::Details {
                            pid,
                            instance: None,
                        }),
                    )
                })?);
        }
        Ok(sampler)
    }

    #[cfg(test)]
    pub(crate) fn sample_once<S: ProcessSource + 'static>(
        store: &Arc<Store>,
        factory: impl FnOnce() -> S + Send + std::panic::UnwindSafe + 'static,
    ) {
        let (tx, rx) = sync_channel(1);
        let worker = Self::processes(
            store,
            Duration::from_secs(60),
            Some(tx),
            Requests::default(),
            factory,
            ProcessDemand::List,
        )
        .unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        worker.disconnect().join().unwrap();
    }

    fn processes<S: ProcessSource + 'static>(
        store: &Arc<Store>,
        interval: Duration,
        first: Option<SyncSender<Snapshot>>,
        requests: Requests,
        factory: impl FnOnce() -> S + Send + std::panic::UnwindSafe + 'static,
        mut initial: ProcessDemand,
    ) -> io::Result<Worker> {
        let subscriptions = store.subscriptions.clone();
        Worker::spawn(
            store,
            "processes",
            interval,
            0,
            |s| &mut s.processes,
            first,
            move || {
                let mut source = factory();
                let mut inspector = crate::sources::Inspector::default();
                let mut rates = super::traffic::ListRates::default();
                move |interval| {
                    let request = requests.lock().unwrap().upgrade();
                    let demand = request
                        .as_ref()
                        .map_or(initial, |r| ProcessDemand::Details {
                            pid: r.pid,
                            instance: Some(r.instance),
                        });
                    source.applications(subscriptions.applications());
                    let mut result = source.sample(demand);
                    if let Ok(rows) = &mut result {
                        let target = subscriptions.inspection.lock().unwrap().target;
                        inspector.enrich(rows, target);
                        if target.is_none()
                            && subscriptions
                                .process_rates
                                .load(std::sync::atomic::Ordering::Relaxed)
                        {
                            rates.enrich(rows, interval);
                        } else {
                            rates = Default::default();
                        }
                    } else {
                        rates = Default::default();
                    }
                    if result.is_ok() {
                        initial = ProcessDemand::List;
                    }
                    if let Some(r) = request
                        && let Some(tx) = r.first.lock().unwrap().take()
                    {
                        let exe = result
                            .as_ref()
                            .ok()
                            .and_then(|rows| {
                                rows.iter().find(|row| {
                                    row.key.pid == r.pid && row.instance == Some(r.instance)
                                })
                            })
                            .and_then(|row| row.metrics.as_ref()?.exe.clone());
                        let _ = tx.try_send(exe);
                    }
                    result
                }
            },
        )
    }

    fn gpu_worker(
        plan: Schedule,
        store: &Arc<Store>,
        points: usize,
    ) -> io::Result<(Sampling, Worker)> {
        let worker = plan.worker(Sampling::Gpus, |interval| {
            Worker::spawn(store, "gpus", interval, points, |s| &mut s.gpus, None, {
                let reset = store.subscriptions.reset_gpu_baseline.clone();
                move || diff::gpus(reset)
            })
        })?;
        // Recording can read its header before the first wake. Never publish
        // the worker's PAUSED sentinel as a recording period.
        if let Interval::Foreground(period) = plan.sampling.intervals.gpus {
            store.update(|s| &mut s.gpus, |view| view.interval = period);
        }
        Ok(worker)
    }

    fn performance(plan: Schedule, points: usize) -> io::Result<Self> {
        let store = Arc::new(Store::default());
        let workers = vec![
            plan.worker(Sampling::System, |interval| {
                Worker::spawn(
                    &store,
                    "system",
                    interval,
                    points,
                    |s| &mut s.system,
                    None,
                    {
                        let store = store.clone();
                        move || {
                            let mut sample = diff::system();
                            move |interval| {
                                store.refresh_machine();
                                sample(interval)
                            }
                        }
                    },
                )
            })?,
            plan.worker(Sampling::Disks, |interval| {
                Worker::spawn(
                    &store,
                    "disks",
                    interval,
                    points,
                    |s| &mut s.disks,
                    None,
                    diff::disks,
                )
            })?,
            plan.worker(Sampling::Networks, |interval| {
                Worker::spawn(
                    &store,
                    "networks",
                    interval,
                    points,
                    |s| &mut s.networks,
                    None,
                    diff::networks,
                )
            })?,
            Self::gpu_worker(plan, &store, points)?,
        ];
        Ok(Self {
            store,
            workers,
            requests: Default::default(),
        })
    }

    pub fn update_frame(&self, frame: &mut Snapshot, domain: Domain, window: Duration) -> bool {
        let mut changed = self.store.update_frame(frame, domain, window);
        if domain == Domain::Processes {
            let request = self.store.subscriptions.inspection.lock().unwrap();
            let view = &request.endpoints;
            if view.state != frame.endpoints.state
                || !super::same_data(&view.data, &frame.endpoints.data)
            {
                frame.endpoints = view.clone();
                changed = true;
            }
        }
        changed
    }

    pub fn refresh(&self, domain: Domain) {
        if domain == Domain::System {
            self.store
                .machine_requested
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        for (kind, worker) in self
            .workers
            .iter()
            .filter(|(group, _)| group.active_on(domain))
        {
            if matches!(
                kind,
                Sampling::Startup | Sampling::Services | Sampling::Sessions
            ) {
                worker.refresh_once();
            } else {
                worker.refresh();
            }
        }
    }

    pub fn configure(
        &self,
        sampling: SamplingConfig,
        points: usize,
        active: Domain,
        recording: bool,
        switched: bool,
        inspection: (Option<crate::core::ProcessTarget>, bool),
    ) {
        let plan = Schedule {
            sampling,
            active,
            recording,
        };
        self.store.subscriptions.process_rates.store(
            active == Domain::Processes,
            std::sync::atomic::Ordering::Relaxed,
        );
        if switched && active == Domain::System && !self.store.machine_loaded() {
            self.store
                .machine_requested
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let (target, connections) = inspection;
        let mut request = self.store.subscriptions.inspection.lock().unwrap();
        let changed_target = request.target != target;
        let changed = changed_target || request.connections != connections;
        if changed {
            *request = super::store::Inspection {
                generation: request.generation.wrapping_add(u64::from(changed_target)),
                target,
                connections,
                ..Default::default()
            };
        }
        drop(request);
        for (kind, worker) in &self.workers {
            if sampling.intervals.get(*kind) == Interval::OnDemand {
                worker.configure(super::worker::PAUSED, 0, false);
                if switched && kind.active_on(active) {
                    worker.refresh_once();
                }
                continue;
            }
            let domain = kind.domain();
            if *kind == Sampling::Gpus
                && let Interval::Foreground(period) = sampling.intervals.gpus
            {
                // Keep the recording header current even on a reload while paused.
                self.store
                    .update(|s| &mut s.gpus, |view| view.interval = period);
                if plan.interval(*kind) == super::worker::PAUSED {
                    self.store
                        .subscriptions
                        .reset_gpu_baseline
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            worker.configure(
                if (connections && *kind == Sampling::Endpoints)
                    || (target.is_some() && *kind == Sampling::Traffic)
                {
                    sampling.intervals.networks
                } else {
                    plan.interval(*kind)
                },
                if domain == Domain::Performance {
                    points
                } else {
                    0
                },
                if *kind == Sampling::Traffic {
                    changed_target && target.is_some()
                } else if *kind == Sampling::Gpus && recording {
                    false
                } else {
                    (switched && kind.active_on(active)) || (changed && domain == active)
                },
            );
        }
    }

    pub fn stopped(&self) -> impl Iterator<Item = &str> {
        self.workers
            .iter()
            .filter_map(|(_, worker)| worker.stopped_name())
    }

    pub fn stop(self) {
        let deadline = Instant::now() + Duration::from_millis(250);
        let workers: Vec<_> = self
            .workers
            .into_iter()
            .map(|(_, worker)| worker.disconnect())
            .collect();

        for worker in workers {
            join_until(worker, deadline);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_success_retries_with_the_original_process_demand() {
        struct Retry(bool);
        impl ProcessSource for Retry {
            fn sample(
                &mut self,
                demand: ProcessDemand,
            ) -> Result<Vec<crate::core::ProcessRow>, crate::core::SourceError> {
                assert!(matches!(demand, ProcessDemand::Discover));
                if std::mem::replace(&mut self.0, true) {
                    Ok(vec![])
                } else {
                    Err(crate::core::SourceError::Io)
                }
            }
        }
        let store = Arc::new(Store::default());
        let (tx, rx) = sync_channel(1);
        let worker = Sampler::processes(
            &store,
            Duration::from_secs(60),
            Some(tx),
            Requests::default(),
            || Retry(false),
            ProcessDemand::Discover,
        )
        .unwrap();
        worker.refresh();
        let view = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        worker.disconnect().join().unwrap();
        assert_eq!(view.processes.state, crate::collect::SampleState::Ready);
        assert!(view.processes.data.unwrap().is_empty());
    }

    fn list_intervals(mode: Interval) -> Intervals {
        let period = Duration::from_secs(1);
        Intervals {
            system: period,
            processes: period,
            disks: period,
            networks: period,
            gpus: Interval::Periodic(period),
            services: mode,
            startup: mode,
            sessions: mode,
        }
    }

    #[test]
    fn startup_refreshes_only_on_entry_manual_request_and_command_completion() {
        let sampling = SamplingConfig {
            intervals: list_intervals(Interval::OnDemand),
            background_multiplier: 1,
        };
        let plan = Schedule {
            sampling,
            active: Domain::Processes,
            recording: false,
        };
        let store = Arc::new(Store::default());
        let (tx, rx) = sync_channel(8);
        let startup = plan
            .worker(Sampling::Startup, |interval| {
                Worker::spawn(
                    &store,
                    "startup",
                    interval,
                    0,
                    |s| &mut s.startup,
                    None,
                    move || {
                        move |_| {
                            tx.try_send(()).unwrap();
                            Ok(Vec::new())
                        }
                    },
                )
            })
            .unwrap();
        let sampler = Sampler {
            requests: Default::default(),
            store,
            workers: vec![startup],
        };
        let configure = |active, recording, switched| {
            sampler.configure(sampling, 1, active, recording, switched, (None, false));
        };
        let idle = || {
            assert_eq!(
                rx.recv_timeout(Duration::from_millis(500)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            )
        };
        let sample = || rx.recv_timeout(Duration::from_secs(3)).unwrap();

        configure(Domain::Processes, true, false);
        idle();
        configure(Domain::Startup, true, true);
        sample();
        configure(Domain::Startup, false, false);
        idle();
        sampler.refresh(Domain::Startup);
        sample();
        configure(Domain::Processes, false, true);
        // A command can finish after the user has left the page.
        sampler.refresh(Domain::Startup);
        sample();
        idle();
        configure(Domain::Startup, false, true);
        sample();
        sampler.stop();
    }

    #[test]
    fn gpu_foreground_interval_includes_system_info_and_recording() {
        let period = Duration::from_millis(750);
        let mut intervals = list_intervals(Interval::OnDemand);
        intervals.gpus = Interval::Foreground(period);
        let mut plan = Schedule {
            sampling: SamplingConfig {
                intervals,
                background_multiplier: 3,
            },
            active: Domain::Processes,
            recording: false,
        };
        for page in [Domain::Processes, Domain::Services, Domain::Network] {
            plan.active = page;
            assert_eq!(plan.interval(Sampling::Gpus), super::super::worker::PAUSED);
            assert_eq!(
                Schedule {
                    recording: true,
                    ..plan
                }
                .interval(Sampling::Gpus),
                period
            );
        }
        for page in [Domain::Performance, Domain::System] {
            plan.active = page;
            assert_eq!(plan.interval(Sampling::Gpus), period);
        }
    }

    #[test]
    fn inactive_domains_scale_their_own_intervals_except_during_recording() {
        use Sampling::*;
        let secs = Duration::from_secs;
        let intervals = Intervals {
            system: secs(1),
            processes: secs(3),
            disks: secs(7),
            networks: secs(2),
            gpus: Interval::Periodic(secs(4)),
            services: Interval::Periodic(secs(9)),
            startup: Interval::Periodic(secs(60)),
            sessions: Interval::Periodic(secs(30)),
        };
        for multiplier in [1u32, 2, 3] {
            let scale = u64::from(multiplier);
            let sampling = SamplingConfig {
                intervals,
                background_multiplier: multiplier,
            };
            for (kind, base) in [
                (Processes, 3),
                (System, 1),
                (Gpus, 4),
                (Disks, 7),
                (Networks, 2),
            ] {
                let mut plan = Schedule {
                    sampling,
                    active: Domain::Network,
                    recording: false,
                };
                assert_eq!(plan.interval(kind), secs(base * scale));
                assert_eq!(plan.interval(Endpoints), secs(2));
                plan.recording = true;
                assert_eq!(plan.interval(kind), secs(base));
                plan.active = kind.domain();
                plan.recording = false;
                assert_eq!(plan.interval(kind), secs(base));
                assert_eq!(plan.interval(Endpoints), super::super::worker::PAUSED);
            }
            let process_page = Schedule {
                sampling,
                active: Domain::Processes,
                recording: false,
            };
            for recording in [false, true] {
                for (kind, base) in [(Services, 9), (Sessions, 30), (Startup, 60)] {
                    let mut plan = Schedule {
                        recording,
                        ..process_page
                    };
                    assert_eq!(plan.interval(kind), secs(base) * multiplier);
                    plan.active = kind.domain();
                    assert_eq!(plan.interval(kind), secs(base));
                    for (mode, expected) in [
                        (Interval::OnDemand, super::super::worker::PAUSED),
                        (Interval::Foreground(secs(7)), secs(7)),
                    ] {
                        plan.sampling.intervals = list_intervals(mode);
                        plan.active = Domain::Processes;
                        assert_eq!(plan.interval(kind), super::super::worker::PAUSED);
                        plan.active = kind.domain();
                        assert_eq!(plan.interval(kind), expected);
                    }
                }
            }
            assert_eq!(process_page.interval(System), secs(1));
            assert_eq!(process_page.interval(Disks), secs(7));
            assert_eq!(process_page.interval(Networks), secs(2));
        }
    }
}

#[cfg(all(test, windows))]
#[path = "gpu_experiment.rs"]
mod gpu_experiment;

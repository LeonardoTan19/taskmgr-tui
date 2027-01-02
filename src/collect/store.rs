use super::feed::{FeedSender, IntoSamplePayload, SampleFeed};
use super::history::{Project, Rates, SystemPoint, Usage};
use std::{
    collections::VecDeque,
    sync::{Arc, RwLock, Weak},
    time::{Duration, Instant, SystemTime},
};

use crate::core::{DiskInfo, Domain, Entry, GpuInfo, NetworkInfo, SourceError, SystemInfo};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SampleState {
    #[default]
    Pending,
    Ready,
    Failed(SourceError),
    Stopped,
}

#[derive(Clone, Debug)]
pub struct DomainView<T, H = ()> {
    pub data: Option<Arc<T>>,
    pub state: SampleState,
    pub sampled_at: Option<SystemTime>,
    pub sampled_instant: Option<Instant>,
    pub interval: Duration,
    pub history: VecDeque<(Instant, Arc<H>)>,
}
impl<T, H> Default for DomainView<T, H> {
    fn default() -> Self {
        Self {
            data: None,
            state: SampleState::Pending,
            sampled_at: None,
            sampled_instant: None,
            interval: Duration::ZERO,
            history: VecDeque::new(),
        }
    }
}
#[cfg(feature = "query")]
impl<R: crate::query::field::Searchable, H> DomainView<Vec<R>, H> {
    pub fn query<'a>(&'a self, query: &'a crate::query::Query<R>) -> impl Iterator<Item = &'a R> {
        self.data
            .iter()
            .flat_map(|rows| rows.iter())
            .filter(|row| query.matches(row))
    }
}

impl<T, H> DomainView<T, H> {
    fn latest(&self) -> Self {
        Self {
            data: self.data.clone(),
            state: self.state,
            sampled_at: self.sampled_at,
            sampled_instant: self.sampled_instant,
            interval: self.interval,
            history: VecDeque::new(),
        }
    }

    fn sync_latest(&self, dest: &mut Self) -> bool {
        if !self.changed(dest) {
            return false;
        }
        *dest = self.latest();
        true
    }

    fn changed(&self, old: &Self) -> bool {
        self.interval != old.interval
            || self.state != old.state
            || !same_data(&self.data, &old.data)
    }

    // Return the evicted point for destruction outside the write lock.
    fn publish(
        &mut self,
        result: Result<Arc<T>, SourceError>,
        point: Option<Arc<H>>,
        capacity: usize,
        clock: impl FnOnce() -> (Instant, SystemTime),
    ) -> (Option<Arc<T>>, Option<Arc<H>>) {
        match result {
            Ok(data) => {
                let (now, wall) = clock();
                let previous = self.data.replace(data);
                self.state = SampleState::Ready;
                self.sampled_at = Some(wall);
                self.sampled_instant = Some(now);
                // Process lists are latest-value only. Never retain all rows in history.
                let Some(point) = point else {
                    return (previous, None);
                };
                let evicted = if self.history.len() >= capacity {
                    self.history.pop_front().map(|(_, item)| item)
                } else {
                    None
                };
                self.history.push_back((now, point));
                (previous, evicted)
            }
            Err(error) => {
                self.state = SampleState::Failed(error);
                (None, None)
            }
        }
    }
}

pub(crate) fn same_data<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// A frame owns its handles. Neither rendering nor input processing needs a lock.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub machine: DomainView<crate::core::MachineInfo>,
    pub system: DomainView<SystemInfo, SystemPoint>,
    pub disks: DomainView<Vec<DiskInfo>, Rates>,
    pub networks: DomainView<Vec<NetworkInfo>, Rates>,
    pub gpus: DomainView<Vec<GpuInfo>, Usage>,
    pub services: DomainView<Vec<Entry>>,
    pub startup: DomainView<Vec<Entry>>,
    pub endpoints: DomainView<Vec<crate::core::EndpointRow>>,
    pub traffic: DomainView<super::traffic::Traffic>,
    pub processes: DomainView<Vec<crate::core::ProcessRow>>,
}

#[derive(Default)]
pub struct Store {
    pub(super) machine_requested: std::sync::atomic::AtomicBool,
    snapshot: RwLock<Snapshot>,
    pub(crate) subscriptions: Subscriptions,
    history_feed: std::sync::Mutex<Option<FeedSender>>,
}

impl Store {
    pub(super) fn subscribe_history(&self, capacity: usize) -> SampleFeed {
        let (sender, feed) = FeedSender::pair(capacity);
        *self.history_feed.lock().unwrap_or_else(|e| e.into_inner()) = Some(sender);
        feed
    }

    pub(super) fn close_history_feed(&self) {
        *self.history_feed.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub(super) fn emit_sample<T: IntoSamplePayload>(
        &self,
        data: &Arc<T>,
        mono: Instant,
        wall: SystemTime,
        interval: Duration,
    ) {
        let guard = self.history_feed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sender) = guard.as_ref()
            && let Some(event) = T::into_sample_event(data, mono, wall, interval)
        {
            sender.publish(event);
        }
    }
    pub(super) fn machine_loaded(&self) -> bool {
        self.snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .machine
            .data
            .is_some()
    }

    pub(super) fn refresh_machine(&self) {
        if self
            .machine_requested
            .swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            let info = Arc::new(crate::sources::machine_info());
            self.update(
                |s| &mut s.machine,
                |view| view.publish(Ok(info), None, 0, || (Instant::now(), SystemTime::now())),
            );
        }
    }

    /// Only clone current handles under the lock. History stays in the store.
    pub fn view(&self) -> Snapshot {
        let s = self.snapshot.read().unwrap_or_else(|e| e.into_inner());
        Snapshot {
            system: s.system.latest(),
            disks: s.disks.latest(),
            networks: s.networks.latest(),
            gpus: s.gpus.latest(),
            processes: s.processes.latest(),
            ..Snapshot::default()
        }
    }

    #[cfg(test)]
    pub(super) fn frame_view(&self) -> Snapshot {
        self.snapshot.read().unwrap().clone()
    }

    /// Update only changed domains under one read lock. The UI clears the
    /// frame when switching tabs or changing the requested history window.
    pub fn update_frame(&self, frame: &mut Snapshot, domain: Domain, window: Duration) -> bool {
        self.update_frame_with_clock(frame, domain, window, Instant::now)
    }

    fn update_frame_with_clock(
        &self,
        frame: &mut Snapshot,
        domain: Domain,
        window: Duration,
        clock: impl FnOnce() -> Instant,
    ) -> bool {
        fn sync<T, H>(
            source: &DomainView<T, H>,
            dest: &mut DomainView<T, H>,
            since: Option<Instant>,
        ) -> bool {
            if !source.changed(dest) {
                return false;
            }
            if !same_data(&source.data, &dest.data) {
                dest.data.clone_from(&source.data);
                dest.sampled_at = source.sampled_at;
                dest.sampled_instant = source.sampled_instant;
                let start = source
                    .history
                    .partition_point(|(time, _)| since.is_some_and(|t| *time < t));
                // Both queues are chronological. Keep the overlap even when
                // the producer has evicted points or the UI missed samples.
                if let Some((_, first)) = source.history.get(start) {
                    // A clock tick may cover multiple publications. Each point
                    // has a unique Arc and only the front can be evicted.
                    while dest
                        .history
                        .front()
                        .is_some_and(|(_, p)| !Arc::ptr_eq(p, first))
                    {
                        dest.history.pop_front();
                    }
                    let next = start + dest.history.len();
                    dest.history.extend(source.history.range(next..).cloned());
                } else {
                    dest.history.clear();
                }
            }
            dest.interval = source.interval;
            dest.state = source.state;
            true
        }
        let view = self.snapshot.read().unwrap_or_else(|e| e.into_inner());
        let since = clock().checked_sub(window);
        // Release potentially large old process and entry lists outside the lock.
        macro_rules! latest {
            ($field:ident) => {{
                if !view.$field.changed(&frame.$field) {
                    return false;
                }
                let next = view.$field.clone();
                drop(view);
                frame.$field = next;
                true
            }};
        }
        match domain {
            // Evaluate every update even when the first one changed.
            Domain::Performance => {
                sync(&view.system, &mut frame.system, since)
                    | sync(&view.disks, &mut frame.disks, since)
                    | sync(&view.networks, &mut frame.networks, since)
                    | sync(&view.gpus, &mut frame.gpus, since)
            }
            Domain::Processes => {
                let resources = view.system.sync_latest(&mut frame.system)
                    | view.disks.sync_latest(&mut frame.disks)
                    | view.networks.sync_latest(&mut frame.networks);
                let generation = self.subscriptions.inspection.lock().unwrap().generation;
                let traffic = if view
                    .traffic
                    .data
                    .as_ref()
                    .is_some_and(|v| v.generation == generation)
                {
                    sync(&view.traffic, &mut frame.traffic, None)
                } else {
                    frame.traffic.data.take().is_some()
                };
                if !view.processes.changed(&frame.processes) {
                    return resources || traffic;
                }
                latest!(processes)
            }
            Domain::Services => latest!(services),
            Domain::Startup => latest!(startup),
            Domain::Network => latest!(endpoints),
            Domain::History => false,
            Domain::System => {
                view.machine.sync_latest(&mut frame.machine)
                    | view.system.sync_latest(&mut frame.system)
                    | view.disks.sync_latest(&mut frame.disks)
                    | view.networks.sync_latest(&mut frame.networks)
                    | view.gpus.sync_latest(&mut frame.gpus)
            }
        }
    }

    pub(super) fn update<T, H, R>(
        &self,
        domain: fn(&mut Snapshot) -> &mut DomainView<T, H>,
        update: impl FnOnce(&mut DomainView<T, H>) -> R,
    ) -> R {
        let mut frame = self.snapshot.write().unwrap_or_else(|e| e.into_inner());
        update(domain(&mut frame))
    }

    pub fn publish_domain<T: Project<H> + IntoSamplePayload, H>(
        &self,
        domain: fn(&mut Snapshot) -> &mut DomainView<T, H>,
        result: Result<T, SourceError>,
        capacity: usize,
        ids: &mut Arc<[String]>,
    ) {
        self.publish_with_clock(domain, result, capacity, ids, || {
            (Instant::now(), SystemTime::now())
        });
    }

    fn publish_with_clock<T: Project<H> + IntoSamplePayload, H>(
        &self,
        domain: fn(&mut Snapshot) -> &mut DomainView<T, H>,
        result: Result<T, SourceError>,
        capacity: usize,
        ids: &mut Arc<[String]>,
        clock: impl FnOnce() -> (Instant, SystemTime),
    ) {
        let point = result
            .as_ref()
            .ok()
            .filter(|_| capacity > 0)
            .map(|v| Arc::new(v.project(ids)));
        let result = result.map(Arc::new);
        let feed_sample = if let Ok(data) = &result {
            let (mono, wall) = clock();
            let (prev, interval) = self.update(domain, |view| {
                let interval = view.interval;
                let (prev, evicted) =
                    view.publish(Ok(data.clone()), point, capacity, || (mono, wall));
                ((prev, evicted), interval)
            });
            drop(prev);
            Some((data.clone(), mono, wall, interval))
        } else {
            drop(self.update(domain, |view| view.publish(result, point, capacity, clock)));
            None
        };
        if let Some((data, mono, wall, interval)) = feed_sample {
            self.emit_sample(&data, mono, wall, interval);
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Subscriptions {
    pub(super) reset_gpu_baseline: Arc<std::sync::atomic::AtomicBool>,
    pub(super) process_rates: Arc<std::sync::atomic::AtomicBool>,
    applications: Arc<()>,
    pub(super) inspection: Arc<std::sync::Mutex<Inspection>>,
}

#[derive(Default)]
pub(super) struct Inspection {
    pub generation: u64,
    pub target: Option<crate::core::ProcessTarget>,
    pub connections: bool,
    pub endpoints: DomainView<Vec<crate::core::EndpointRow>>,
}

/// Keep this guard alive while application metadata is needed.
#[must_use]
pub struct ApplicationSubscription {
    _request: Weak<()>,
}

impl Store {
    pub fn subscribe_applications(&self) -> Option<ApplicationSubscription> {
        cfg!(windows).then(|| self.subscriptions.subscribe())
    }
}

impl Subscriptions {
    fn subscribe(&self) -> ApplicationSubscription {
        ApplicationSubscription {
            _request: Arc::downgrade(&self.applications),
        }
    }

    pub(crate) fn applications(&self) -> bool {
        Arc::weak_count(&self.applications) > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscriptions_are_independent() {
        let requests = Subscriptions::default();
        let a = requests.subscribe();
        let b = requests.subscribe();
        drop(a);
        assert!(requests.applications());
        drop(b);
        assert!(!requests.applications());
    }

    #[test]
    fn domain_history_is_bounded_and_failures_keep_last_success() {
        let mut domain = DomainView::default();
        for value in 0..305 {
            domain.publish(Ok(Arc::new(value)), Some(Arc::new(value)), 300, || {
                (Instant::now(), SystemTime::now())
            });
        }
        assert_eq!(domain.history.len(), 300);
        assert_eq!(*domain.history[0].1, 5);
        let data = domain.data.clone().unwrap();
        let sampled = domain.sampled_instant;
        domain.publish(Err(SourceError::Io), None, 300, || {
            panic!("failed samples must not read the clock")
        });
        assert_eq!(domain.history.len(), 300);
        assert!(Arc::ptr_eq(&data, domain.data.as_ref().unwrap()));
        assert_eq!(domain.sampled_instant, sampled);
    }

    #[test]
    fn process_frames_skip_performance_histories() {
        let store = Store::default();
        store.publish_domain(
            |s| &mut s.system,
            Ok(SystemInfo::default()),
            1,
            &mut Arc::default(),
        );
        let recording = store.view();
        assert!(recording.system.history.is_empty());
        assert!(recording.system.data.is_some());
        let mut process = Snapshot::default();
        let mut perf = Snapshot::default();
        let window = Duration::from_secs(60);
        assert!(store.update_frame(&mut process, Domain::Processes, window));
        assert!(same_data(&recording.system.data, &process.system.data));
        assert!(process.system.history.is_empty());
        assert!(!store.update_frame(&mut process, Domain::Processes, window));
        store.publish_domain(|s| &mut s.disks, Ok(vec![]), 1, &mut Arc::default());
        assert!(store.update_frame(&mut process, Domain::Processes, window));
        assert!(process.disks.data.is_some() && process.disks.history.is_empty());
        store.publish_domain(|s| &mut s.networks, Ok(vec![]), 1, &mut Arc::default());
        assert!(store.update_frame(&mut process, Domain::Processes, window));
        assert!(process.networks.data.is_some() && process.networks.history.is_empty());
        assert!(store.update_frame(&mut perf, Domain::Performance, window));
        assert!(Arc::ptr_eq(
            &store.frame_view().system.history[0].1,
            &perf.system.history[0].1
        ));
        assert!(!store.update_frame(&mut perf, Domain::Performance, window));
        store.publish_domain(
            |s| &mut s.system,
            Err(SourceError::Io),
            1,
            &mut Arc::default(),
        );
        assert!(store.update_frame(&mut process, Domain::Processes, window));
        assert_eq!(process.system.state, SampleState::Failed(SourceError::Io));
        assert!(process.system.history.is_empty());
        assert!(store.update_frame(&mut perf, Domain::Performance, window));
        assert_eq!(perf.system.state, SampleState::Failed(SourceError::Io));
        assert_eq!(perf.system.history.len(), 1);
    }

    #[test]
    fn empty_success_failure_and_recovery_are_distinct() {
        let store = Store::default();
        let publish =
            |sample| store.publish_domain(|s| &mut s.processes, sample, 0, &mut Arc::default());
        assert_eq!(store.frame_view().processes.state, SampleState::Pending);
        publish(Err(SourceError::Unsupported));
        let unsupported = store.frame_view().processes;
        assert_eq!(
            unsupported.state,
            SampleState::Failed(SourceError::Unsupported)
        );
        assert!(unsupported.data.is_none());
        assert!(unsupported.sampled_at.is_none());

        publish(Ok(vec![]));
        let first = store.frame_view().processes;
        let data = first.data.as_ref().unwrap();
        assert!(data.is_empty());
        assert!(first.sampled_at.is_some());
        assert!(first.history.is_empty());
        assert!(first.sampled_instant.is_some());

        publish(Err(SourceError::Denied));
        let failed = store.frame_view().processes;
        assert_eq!(failed.state, SampleState::Failed(SourceError::Denied));
        assert!(Arc::ptr_eq(data, failed.data.as_ref().unwrap()));
        assert_eq!(failed.sampled_at, first.sampled_at);
        assert_eq!(failed.sampled_instant, first.sampled_instant);

        publish(Ok(vec![]));
        let recovered = store.frame_view().processes;
        assert_eq!(recovered.state, SampleState::Ready);
        assert!(!Arc::ptr_eq(data, recovered.data.as_ref().unwrap()));
        assert_eq!(first.state, SampleState::Ready);
    }

    #[test]
    fn performance_frame_limits_history_and_catches_up_after_eviction() {
        let store = Store::default();
        let mut frame = Snapshot::default();
        let window = Duration::from_secs(60);
        let start = Instant::now();
        let now = start + window + Duration::from_secs(1);
        let publish = |n, at| {
            store.publish_with_clock(
                |s| &mut s.system,
                Ok(SystemInfo {
                    memory_used: n,
                    ..Default::default()
                }),
                3,
                &mut Arc::default(),
                || (at, SystemTime::UNIX_EPOCH + Duration::from_secs(10 - n)),
            )
        };
        publish(1, start);
        publish(2, now - window);
        store.publish_domain(|s| &mut s.processes, Ok(vec![]), 0, &mut Arc::default());
        assert!(store.update_frame_with_clock(&mut frame, Domain::Performance, window, || now));
        assert!(frame.processes.data.is_none());
        assert_eq!(frame.system.history.len(), 1);
        assert_eq!(
            frame.system.sampled_at,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(8))
        );
        let retained = frame.system.history[0].1.clone();
        store.publish_with_clock(
            |s| &mut s.disks,
            Ok(vec![]),
            3,
            &mut Arc::default(),
            || (now, SystemTime::UNIX_EPOCH),
        );
        publish(3, now);
        assert!(store.update_frame_with_clock(&mut frame, Domain::Performance, window, || now));
        assert!(Arc::ptr_eq(&retained, &frame.system.history[0].1));
        assert_eq!(frame.system.history.len(), 2);
        assert_eq!(frame.disks.history.len(), 1);
        for i in 4..=8 {
            publish(i, now);
        }
        assert!(store.update_frame_with_clock(&mut frame, Domain::Performance, window, || now));
        assert_eq!(
            frame
                .system
                .history
                .iter()
                .map(|(_, s)| s.memory_used)
                .collect::<Vec<_>>(),
            [6, 7, 8]
        );
    }

    #[test]
    fn same_timestamp_preserves_distinct_samples_across_eviction() {
        let store = Store::default();
        let mut frame = Snapshot::default();
        let time = Instant::now();
        for n in 1..=4 {
            store.publish_with_clock(
                |s| &mut s.system,
                Ok(SystemInfo {
                    memory_used: n,
                    ..Default::default()
                }),
                2,
                &mut Arc::default(),
                || (time, SystemTime::UNIX_EPOCH),
            );
            assert!(store.update_frame_with_clock(
                &mut frame,
                Domain::Performance,
                Duration::from_secs(60),
                || time
            ));
            assert_eq!(
                frame
                    .system
                    .history
                    .iter()
                    .map(|(_, p)| p.memory_used)
                    .collect::<Vec<_>>(),
                (n.saturating_sub(1).max(1)..=n).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn machine_cache_is_lazy_and_only_replaced_on_request() {
    use std::sync::atomic::Ordering;
    let store = Store::default();
    store.refresh_machine();
    assert!(!store.machine_loaded());
    let mut frame = Snapshot::default();
    for _ in 0..2 {
        store.machine_requested.store(true, Ordering::Relaxed);
        store.refresh_machine();
        assert!(store.machine_loaded());
        assert!(store.update_frame(&mut frame, Domain::System, Duration::ZERO));
        assert!(frame.machine.data.is_some());
        assert!(frame.machine.history.is_empty());
        store.refresh_machine();
        assert!(!store.update_frame(&mut frame, Domain::System, Duration::ZERO));
    }
}

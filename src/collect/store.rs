use std::{
    collections::VecDeque,
    sync::{Arc, RwLock},
    time::{Duration, Instant, SystemTime},
};

use crate::core::{
    DiskInfo, Domain, Entry, GpuInfo, NetworkInfo, ProcessRow, SourceError, SystemInfo,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SampleState {
    #[default]
    Pending,
    Ready,
    Failed(SourceError),
    Stopped,
}

#[derive(Clone, Debug)]
pub struct DomainView<T> {
    pub data: Option<Arc<T>>,
    pub state: SampleState,
    pub sampled_at: Option<SystemTime>,
    pub sampled_instant: Option<Instant>,
    pub interval: Duration,
    pub history: VecDeque<(Instant, Arc<T>)>,
}
impl<T> Default for DomainView<T> {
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
impl<T> DomainView<T> {
    fn changed(&self, old: &Self) -> bool {
        self.state != old.state || !same_data(&self.data, &old.data)
    }

    // Return the evicted point for destruction outside the write lock.
    fn publish(&mut self, result: Result<Arc<T>, SourceError>, capacity: usize) -> Option<Arc<T>> {
        match result {
            Ok(data) => {
                let now = Instant::now();
                let previous = self.data.replace(data.clone());
                self.state = SampleState::Ready;
                self.sampled_at = Some(SystemTime::now());
                self.sampled_instant = Some(now);
                // Process lists are latest-value only. Never retain all rows in history.
                if capacity == 0 {
                    return previous;
                }
                let evicted = if self.history.len() >= capacity {
                    self.history.pop_front().map(|(_, item)| item)
                } else {
                    None
                };
                self.history.push_back((now, data));
                evicted
            }
            Err(error) => {
                self.state = SampleState::Failed(error);
                None
            }
        }
    }
}

fn same_data<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// A frame owns its handles. Neither rendering nor input processing needs a lock.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub system: DomainView<SystemInfo>,
    pub disks: DomainView<Vec<DiskInfo>>,
    pub networks: DomainView<Vec<NetworkInfo>>,
    pub gpus: DomainView<Vec<GpuInfo>>,
    pub services: DomainView<Vec<Entry>>,
    pub startup: DomainView<Vec<Entry>>,
    pub sessions: DomainView<Vec<Entry>>,
    pub processes: DomainView<Vec<ProcessRow>>,
}

#[derive(Default)]
pub struct Store(RwLock<Snapshot>);

impl Store {
    /// Only clone current handles under the lock. History stays in the store.
    pub fn view(&self) -> Snapshot {
        fn latest<T>(v: &DomainView<T>) -> DomainView<T> {
            DomainView {
                data: v.data.clone(),
                state: v.state,
                sampled_at: v.sampled_at,
                sampled_instant: v.sampled_instant,
                interval: v.interval,
                history: VecDeque::new(),
            }
        }
        let s = self.0.read().unwrap_or_else(|e| e.into_inner());
        Snapshot {
            system: latest(&s.system),
            disks: latest(&s.disks),
            networks: latest(&s.networks),
            gpus: latest(&s.gpus),
            processes: latest(&s.processes),
            ..Snapshot::default()
        }
    }

    #[cfg(test)]
    pub(super) fn frame_view(&self) -> Snapshot {
        self.0.read().unwrap().clone()
    }

    /// Test for changes and take a coherent frame in one read lock. Idle
    /// ticks do not clone histories, nor do frames for the process tab.
    pub(super) fn frame_if_changed(
        &self,
        previous: Option<&Snapshot>,
        domain: Domain,
    ) -> Option<Snapshot> {
        let view = self.0.read().unwrap_or_else(|e| e.into_inner());
        if domain == Domain::Performance {
            if previous.is_some_and(|old| {
                !view.system.changed(&old.system)
                    && !view.disks.changed(&old.disks)
                    && !view.networks.changed(&old.networks)
                    && !view.gpus.changed(&old.gpus)
            }) {
                return None;
            }
            return Some(view.clone());
        }
        macro_rules! latest {
            ($field:ident) => {
                if previous.is_some_and(|old| !view.$field.changed(&old.$field)) {
                    None
                } else {
                    Some(Snapshot {
                        $field: view.$field.clone(),
                        ..Snapshot::default()
                    })
                }
            };
        }
        match domain {
            Domain::Processes => latest!(processes),
            Domain::Services => latest!(services),
            Domain::Startup => latest!(startup),
            Domain::Sessions => latest!(sessions),
            Domain::Performance => unreachable!(),
        }
    }

    pub(super) fn update<T, R>(
        &self,
        domain: fn(&mut Snapshot) -> &mut DomainView<T>,
        update: impl FnOnce(&mut DomainView<T>) -> R,
    ) -> R {
        let mut frame = self.0.write().unwrap_or_else(|e| e.into_inner());
        update(domain(&mut frame))
    }

    pub(super) fn publish_domain<T>(
        &self,
        domain: fn(&mut Snapshot) -> &mut DomainView<T>,
        result: Result<T, SourceError>,
        capacity: usize,
    ) {
        let result = result.map(Arc::new);
        drop(self.update(domain, |view| view.publish(result, capacity)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_history_is_bounded_and_failures_keep_last_success() {
        let mut domain = DomainView::default();
        for value in 0..305 {
            domain.publish(Ok(Arc::new(value)), 300);
        }
        assert_eq!(domain.history.len(), 300);
        assert_eq!(*domain.history[0].1, 5);
        let data = domain.data.clone().unwrap();
        let sampled = domain.sampled_instant;
        domain.publish(Err(SourceError::Io), 300);
        assert_eq!(domain.history.len(), 300);
        assert!(Arc::ptr_eq(&data, domain.data.as_ref().unwrap()));
        assert_eq!(domain.sampled_instant, sampled);
    }

    #[test]
    fn process_frames_skip_performance_histories() {
        let store = Store::default();
        store.publish_domain(|s| &mut s.system, Ok(SystemInfo::default()), 1);
        let recording = store.view();
        assert!(recording.system.history.is_empty());
        assert!(recording.system.data.is_some());
        let process = store.frame_if_changed(None, Domain::Processes).unwrap();
        assert!(process.system.history.is_empty());
        let perf = store.frame_if_changed(None, Domain::Performance).unwrap();
        assert!(Arc::ptr_eq(
            perf.system.data.as_ref().unwrap(),
            &perf.system.history[0].1
        ));
        assert!(
            store
                .frame_if_changed(Some(&perf), Domain::Performance)
                .is_none()
        );
        store.publish_domain(|s| &mut s.system, Err(SourceError::Io), 1);
        assert!(
            store
                .frame_if_changed(Some(&process), Domain::Processes)
                .is_none()
        );
        let failed = store
            .frame_if_changed(Some(&perf), Domain::Performance)
            .unwrap();
        assert_eq!(failed.system.state, SampleState::Failed(SourceError::Io));
        assert_eq!(failed.system.history.len(), 1);
    }

    #[test]
    fn empty_success_failure_and_recovery_are_distinct() {
        let store = Store::default();
        let publish = |sample| store.publish_domain(|s| &mut s.processes, sample, 0);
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
}

//! Bounded, non-blocking sample publication for downstream consumers (such as
//! automatic history) without introducing a reverse dependency from `collect`.
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    common::Sampling,
    core::{DiskInfo, GpuInfo, NetworkInfo, ProcessRow, SystemInfo},
};

/// Which history-relevant data sources should stay sampled even off-tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryDemand {
    pub enabled: bool,
    pub processes: bool,
    pub disk: bool,
    pub network: bool,
    pub gpu: bool,
}

impl HistoryDemand {
    pub fn wants(self, kind: Sampling) -> bool {
        if !self.enabled {
            return false;
        }
        match kind {
            Sampling::System => true,
            Sampling::Processes => self.processes,
            Sampling::Disks => self.disk,
            Sampling::Networks => self.network,
            Sampling::Gpus => self.gpu,
            Sampling::Services | Sampling::Startup | Sampling::Endpoints | Sampling::Traffic => {
                false
            }
        }
    }

    pub fn wants_process_rates(self) -> bool {
        self.enabled && self.processes && (self.disk || self.network)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SampleSource {
    System,
    Disks,
    Networks,
    Gpus,
    Processes,
}

#[derive(Clone, Debug)]
pub enum SamplePayload {
    System(Arc<SystemInfo>),
    Disks(Arc<Vec<DiskInfo>>),
    Networks(Arc<Vec<NetworkInfo>>),
    Gpus(Arc<Vec<GpuInfo>>),
    Processes(Arc<Vec<ProcessRow>>),
}

#[derive(Clone, Debug)]
pub struct SampleEvent {
    pub source: SampleSource,
    pub wall_ms: i64,
    pub mono: Instant,
    pub interval: Duration,
    pub payload: SamplePayload,
}

pub struct SampleFeed {
    pub rx: Receiver<SampleEvent>,
    pub dropped: Arc<AtomicU64>,
}

#[derive(Clone)]
pub(super) struct FeedSender {
    tx: SyncSender<SampleEvent>,
    dropped: Arc<AtomicU64>,
}

impl FeedSender {
    pub(super) fn pair(capacity: usize) -> (Self, SampleFeed) {
        let (tx, rx) = sync_channel(capacity.max(1));
        let dropped = Arc::new(AtomicU64::new(0));
        (
            Self {
                tx,
                dropped: dropped.clone(),
            },
            SampleFeed { rx, dropped },
        )
    }

    pub(super) fn publish(&self, event: SampleEvent) {
        match self.tx.try_send(event) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }
}

pub fn wall_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => {
            let ms = i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX);
            ms.saturating_neg()
        }
    }
}

pub trait IntoSamplePayload {
    fn into_sample_event(
        data: &Arc<Self>,
        mono: Instant,
        wall: SystemTime,
        interval: Duration,
    ) -> Option<SampleEvent>;
}

impl IntoSamplePayload for SystemInfo {
    fn into_sample_event(
        data: &Arc<Self>,
        mono: Instant,
        wall: SystemTime,
        interval: Duration,
    ) -> Option<SampleEvent> {
        Some(SampleEvent {
            source: SampleSource::System,
            wall_ms: wall_ms(wall),
            mono,
            interval,
            payload: SamplePayload::System(data.clone()),
        })
    }
}

impl IntoSamplePayload for Vec<DiskInfo> {
    fn into_sample_event(
        data: &Arc<Self>,
        mono: Instant,
        wall: SystemTime,
        interval: Duration,
    ) -> Option<SampleEvent> {
        Some(SampleEvent {
            source: SampleSource::Disks,
            wall_ms: wall_ms(wall),
            mono,
            interval,
            payload: SamplePayload::Disks(data.clone()),
        })
    }
}

impl IntoSamplePayload for Vec<NetworkInfo> {
    fn into_sample_event(
        data: &Arc<Self>,
        mono: Instant,
        wall: SystemTime,
        interval: Duration,
    ) -> Option<SampleEvent> {
        Some(SampleEvent {
            source: SampleSource::Networks,
            wall_ms: wall_ms(wall),
            mono,
            interval,
            payload: SamplePayload::Networks(data.clone()),
        })
    }
}

impl IntoSamplePayload for Vec<GpuInfo> {
    fn into_sample_event(
        data: &Arc<Self>,
        mono: Instant,
        wall: SystemTime,
        interval: Duration,
    ) -> Option<SampleEvent> {
        Some(SampleEvent {
            source: SampleSource::Gpus,
            wall_ms: wall_ms(wall),
            mono,
            interval,
            payload: SamplePayload::Gpus(data.clone()),
        })
    }
}

impl IntoSamplePayload for Vec<ProcessRow> {
    fn into_sample_event(
        data: &Arc<Self>,
        mono: Instant,
        wall: SystemTime,
        interval: Duration,
    ) -> Option<SampleEvent> {
        Some(SampleEvent {
            source: SampleSource::Processes,
            wall_ms: wall_ms(wall),
            mono,
            interval,
            payload: SamplePayload::Processes(data.clone()),
        })
    }
}

impl IntoSamplePayload for Vec<crate::core::Entry> {
    fn into_sample_event(
        _: &Arc<Self>,
        _: Instant,
        _: SystemTime,
        _: Duration,
    ) -> Option<SampleEvent> {
        None
    }
}

impl IntoSamplePayload for Vec<crate::core::EndpointRow> {
    fn into_sample_event(
        _: &Arc<Self>,
        _: Instant,
        _: SystemTime,
        _: Duration,
    ) -> Option<SampleEvent> {
        None
    }
}

impl IntoSamplePayload for super::traffic::Traffic {
    fn into_sample_event(
        _: &Arc<Self>,
        _: Instant,
        _: SystemTime,
        _: Duration,
    ) -> Option<SampleEvent> {
        None
    }
}

impl IntoSamplePayload for crate::core::MachineInfo {
    fn into_sample_event(
        _: &Arc<Self>,
        _: Instant,
        _: SystemTime,
        _: Duration,
    ) -> Option<SampleEvent> {
        None
    }
}

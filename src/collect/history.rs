//! History keeps only graph values. Each sampler owns its current device order.
use crate::core::{DiskInfo, Entry, GpuInfo, NetworkInfo, ProcessRow, SystemInfo};
use std::sync::Arc;

pub trait Project<H> {
    fn project(&self, ids: &mut Arc<[String]>) -> H;
}

impl Project<()> for Vec<ProcessRow> {
    fn project(&self, _: &mut Arc<[String]>) {}
}
impl Project<()> for Vec<crate::core::EndpointRow> {
    fn project(&self, _: &mut Arc<[String]>) {}
}
impl Project<()> for Vec<Entry> {
    fn project(&self, _: &mut Arc<[String]>) {}
}

/// Hundredths of a percent. Missing readings must not turn into zeroes.
#[derive(Clone, Copy, Debug)]
#[repr(transparent)]
pub struct Percent(u16);

impl Percent {
    fn encode(value: Option<f32>) -> Self {
        Self(
            value
                .filter(|v| v.is_finite())
                .map_or(u16::MAX, |v| (v.clamp(0., 100.) * 100.).round() as u16),
        )
    }

    pub fn get(self) -> Option<f64> {
        (self.0 != u16::MAX).then(|| f64::from(self.0) / 100.)
    }
}

#[derive(Clone, Debug)]
pub struct SystemPoint {
    pub cpu_percent: Percent,
    pub cores: Box<[Percent]>,
    pub memory_used: u64,
    pub swap_used: u64,
}

impl Project<SystemPoint> for SystemInfo {
    fn project(&self, _: &mut Arc<[String]>) -> SystemPoint {
        SystemPoint {
            cpu_percent: Percent::encode(self.cpu_percent),
            cores: self.cores.iter().copied().map(Percent::encode).collect(),
            memory_used: self.memory_used,
            swap_used: self.swap_used,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Devices<V> {
    pub total: Option<V>,
    ids: Arc<[String]>,
    values: Box<[V]>,
}

pub type Rates = Devices<[Option<u64>; 2]>;
pub type Usage = Devices<Percent>;

impl<V> Devices<V> {
    pub fn selected(&self, id: Option<&str>) -> impl Iterator<Item = &V> {
        self.ids
            .iter()
            .zip(&self.values)
            .filter_map(move |(key, v)| id.is_none_or(|i| i == key).then_some(v))
    }
    fn sample<T>(
        rows: &[T],
        ids: &mut Arc<[String]>,
        id: fn(&T) -> &str,
        value: fn(&T) -> V,
    ) -> Self {
        if !rows.iter().map(id).eq(ids.iter().map(String::as_str)) {
            *ids = rows.iter().map(|r| id(r).to_owned()).collect();
        }
        Self {
            total: None,
            ids: ids.clone(),
            values: rows.iter().map(value).collect(),
        }
    }
}

impl Project<Rates> for Vec<DiskInfo> {
    fn project(&self, ids: &mut Arc<[String]>) -> Rates {
        let mut point = Devices::sample(self, ids, |v| &v.id, |v| [v.read_bps, v.write_bps]);
        point.total = DiskInfo::device_total(self).map(|(_, rates)| rates);
        point
    }
}
impl Project<Rates> for Vec<NetworkInfo> {
    fn project(&self, ids: &mut Arc<[String]>) -> Rates {
        Devices::sample(self, ids, |v| &v.id, |v| [v.rx_bps, v.tx_bps])
    }
}
impl Project<Usage> for Vec<GpuInfo> {
    fn project(&self, ids: &mut Arc<[String]>) -> Usage {
        Devices::sample(self, ids, |v| &v.id, |v| Percent::encode(v.usage))
    }
}

#[test]
fn id_table_is_shared_until_device_order_changes() {
    let mut ids = Arc::default();
    let disk = |id: &str, n| DiskInfo {
        id: id.into(),
        read_bps: Some(n),
        ..Default::default()
    };
    let mut rows = vec![disk("a", 1), disk("b", 2)];
    let a = rows.project(&mut ids);
    rows[0].read_bps = None;
    let b = rows.project(&mut ids);
    assert!(Arc::ptr_eq(&a.ids, &b.ids));
    rows.reverse();
    let c = rows.project(&mut ids);
    assert!(!Arc::ptr_eq(&a.ids, &c.ids));
    assert_eq!(a.selected(Some("a")).next().unwrap()[0], Some(1));
    assert_eq!(c.selected(Some("a")).next().unwrap()[0], None);
    rows.clear();
    assert_eq!(rows.project(&mut ids).selected(None).count(), 0);
    assert_eq!(c.selected(Some("b")).next().unwrap()[0], Some(2));
}

#[test]
fn only_history_rounds_and_missing_is_distinct_from_zero() {
    assert_eq!(std::mem::size_of::<Percent>(), 2);
    let source = SystemInfo {
        cpu_percent: Some(12.3456),
        cores: vec![None, Some(f32::NAN), Some(0.), Some(100.)],
        ..Default::default()
    };
    let point = source.project(&mut Arc::default());
    assert_eq!(source.cpu_percent, Some(12.3456));
    assert_eq!(point.cpu_percent.get(), Some(12.35));
    assert_eq!(
        point.cores.iter().map(|p| p.get()).collect::<Vec<_>>(),
        [None, None, Some(0.), Some(100.)]
    );
    let gpu = vec![GpuInfo {
        usage: Some(54.321),
        ..Default::default()
    }];
    assert_eq!(
        gpu.project(&mut Arc::default()).values[0].get(),
        Some(54.32)
    );
    assert_eq!(gpu[0].usage, Some(54.321));
}

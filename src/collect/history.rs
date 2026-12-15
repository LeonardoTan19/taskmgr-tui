//! History keeps only graph values. Each sampler owns its current device order.
use crate::core::{DiskInfo, Entry, GpuInfo, NetworkInfo, ProcessRow, SystemInfo};
use std::sync::Arc;

pub trait Project<H> {
    fn project(&self, ids: &mut Arc<[String]>) -> H;
}

impl Project<()> for Vec<ProcessRow> {
    fn project(&self, _: &mut Arc<[String]>) {}
}
impl Project<()> for Vec<Entry> {
    fn project(&self, _: &mut Arc<[String]>) {}
}

#[derive(Clone, Debug)]
pub struct SystemPoint {
    pub cpu_percent: Option<f32>,
    pub cores: Box<[Option<f32>]>,
    pub memory_used: u64,
    pub swap_used: u64,
}

impl Project<SystemPoint> for SystemInfo {
    fn project(&self, _: &mut Arc<[String]>) -> SystemPoint {
        SystemPoint {
            cpu_percent: self.cpu_percent,
            cores: self.cores.as_slice().into(),
            memory_used: self.memory_used,
            swap_used: self.swap_used,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Devices<V> {
    ids: Arc<[String]>,
    values: Box<[V]>,
}

pub type Rates = Devices<[Option<u64>; 2]>;
pub type Usage = Devices<Option<f32>>;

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
            ids: ids.clone(),
            values: rows.iter().map(value).collect(),
        }
    }
}

impl Project<Rates> for Vec<DiskInfo> {
    fn project(&self, ids: &mut Arc<[String]>) -> Rates {
        Devices::sample(self, ids, |v| &v.id, |v| [v.read_bps, v.write_bps])
    }
}
impl Project<Rates> for Vec<NetworkInfo> {
    fn project(&self, ids: &mut Arc<[String]>) -> Rates {
        Devices::sample(self, ids, |v| &v.id, |v| [v.rx_bps, v.tx_bps])
    }
}
impl Project<Usage> for Vec<GpuInfo> {
    fn project(&self, ids: &mut Arc<[String]>) -> Usage {
        Devices::sample(self, ids, |v| &v.id, |v| v.usage)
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

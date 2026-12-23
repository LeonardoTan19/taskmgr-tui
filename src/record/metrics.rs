//! JSONL v2 numeric projections shared by recording and replay.
use crate::core::{DiskInfo, GpuInfo, NetworkInfo, ProcessRow, SystemInfo};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub enum Unit {
    Percent,
    Bytes,
    Rate,
}

impl Unit {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Percent => "%",
            Self::Bytes => "B",
            Self::Rate => "B/s",
        }
    }
}

#[derive(Clone, Copy)]
enum Scope {
    All,
    Volume,
    Device,
}

pub struct Metric {
    pub name: &'static str,
    pub unit: Unit,
    scope: Scope,
}

impl Metric {
    pub fn applies(&self, data: &Value) -> bool {
        self.scope.applies(data)
    }
}

impl Scope {
    fn applies(self, data: &Value) -> bool {
        match self {
            Scope::All => true,
            Scope::Volume => data["kind"] == "volume",
            Scope::Device => matches!(data["kind"].as_str(), Some("device" | "virtual")),
        }
    }
}

// Only explicitly listed measurements are written. Identity and topology stay in format.rs.
macro_rules! metrics {
    ($($domain:ident($row:ident: $ty:ty) {
        $($name:ident: $unit:ident $( [$scope:ident] )? => $value:expr,)+
    })+) => {
        pub const DOMAINS: &[(&str, &[Metric])] = &[
            $((stringify!($domain), &[$(Metric {
                name: stringify!($name),
                unit: Unit::$unit,
                scope: metrics!(@scope $($scope)?),
            },)+])),+
        ];

        $(pub(super) fn $domain($row: &$ty, mut data: Value) -> Value {
            $(data[stringify!($name)] = if metrics!(@scope $($scope)?).applies(&data) {
                json!($value)
            } else { Value::Null };)+
            data
        })+
    };
    (@scope) => { Scope::All };
    (@scope $scope:ident) => { Scope::$scope };
}

metrics! {
    system(d: SystemInfo) {
        cpu: Percent => d.cpu_percent,
        memory_used: Bytes => d.memory_used,
        memory_total: Bytes => d.memory_total,
        memory_available: Bytes => d.memory_available,
        swap_used: Bytes => d.swap_used,
        swap_total: Bytes => d.swap_total,
    }
    process(r: ProcessRow) {
        cpu: Percent => r.cpu_percent,
        memory: Bytes => r.memory_bytes,
        virtual_memory: Bytes => r.metrics.as_ref().map(|m| m.virtual_memory),
        read_bps: Rate => r.metrics.as_ref().and_then(|m| m.read_bps),
        write_bps: Rate => r.metrics.as_ref().and_then(|m| m.write_bps),
    }
    disks(d: DiskInfo) {
        read_bps: Rate => d.read_bps,
        write_bps: Rate => d.write_bps,
        total: Bytes => d.total,
        available: Bytes [Volume] => d.available,
        unallocated: Bytes [Device] => d.layout.unallocated,
    }
    networks(d: NetworkInfo) {
        rx_bps: Rate => d.rx_bps,
        tx_bps: Rate => d.tx_bps,
    }
    gpus(d: GpuInfo) {
        usage: Percent => d.usage,
        memory_used: Bytes => d.memory_used,
        memory_total: Bytes => d.memory_total,
    }
}

pub const CORE: Metric = Metric {
    name: "cpu",
    unit: Unit::Percent,
    scope: Scope::All,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_projection_and_replay_use_the_same_scope() {
        let disk = DiskInfo {
            available: 15,
            layout: crate::core::DiskLayout {
                unallocated: Some(42),
                ..Default::default()
            },
            ..Default::default()
        };
        let fields = DOMAINS.iter().find(|d| d.0 == "disks").unwrap().1;
        for (kind, available, unallocated) in [
            ("volume", Some(15), None),
            ("device", None, Some(42)),
            ("virtual", None, Some(42)),
            ("partition", None, None),
        ] {
            let row = disks(&disk, json!({"kind":kind}));
            for (name, expected) in [("available", available), ("unallocated", unallocated)] {
                let field = fields.iter().find(|f| f.name == name).unwrap();
                assert_eq!(field.unit.symbol(), "B");
                assert_eq!(row.get(name), Some(&json!(expected)));
                assert_eq!(field.applies(&row), expected.is_some());
            }
        }
    }
}

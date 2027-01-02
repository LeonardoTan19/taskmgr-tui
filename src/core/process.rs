use crate::query::field::{Accessor, Field, Searchable, Unit, Value};
use std::cmp::Ordering;

/// Used for presentation only. Two successive instances may share a start second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProcessKey {
    pub pid: u32,
    pub start_time: u64,
}

/// Only the platform adapter interprets the opaque instance identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProcessTarget {
    pub key: ProcessKey,
    pub instance: u64,
}

#[derive(Clone, Debug)]
pub struct ProcessRow {
    pub parent: Option<u32>,
    pub key: ProcessKey,
    pub instance: Option<u64>,
    pub can_terminate: bool,
    pub exited: bool,
    pub name: String,
    pub user: Option<std::sync::Arc<str>>,
    pub cpu_percent: Option<f32>,
    pub metrics: Option<Box<ProcessMetrics>>,
    pub memory_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Termination {
    Exited,
    Skipped,
    Cancelled,
}

#[derive(Clone, Debug, Default)]
pub struct ProcessMetrics {
    // List rates have a separate baseline from inspection and recording.
    pub disk_bps: Option<u64>,
    pub network_bps: Option<u64>,
    pub network_partial: bool,
    pub profile: Option<Box<Profile>>,
    pub application: Option<Application>,
    // Extended sampling is tested internally. Keep these fields on exported ProcessRow metrics.
    #[cfg(any(test, feature = "query", feature = "bench"))]
    pub exe: Option<String>,
    #[cfg(any(test, feature = "query", feature = "bench"))]
    pub virtual_memory: u64,
    #[cfg(any(test, feature = "query", feature = "bench"))]
    pub read_bps: Option<u64>,
    #[cfg(any(test, feature = "query", feature = "bench"))]
    pub write_bps: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub disk_error: Option<super::SourceError>,
    pub exe: Option<String>,
    pub read_bps: Option<u64>,
    pub write_bps: Option<u64>,
    pub status: String,
    pub cwd: Option<String>,
    pub command: Option<String>,
}

impl ProcessRow {
    pub fn disk_bps(&self) -> Option<u64> {
        self.metrics.as_ref()?.disk_bps
    }

    pub fn network_bps(&self) -> Option<u64> {
        self.metrics.as_ref()?.network_bps
    }

    pub fn target(&self) -> Option<ProcessTarget> {
        if self.exited || !self.can_terminate {
            return None;
        }
        Some(ProcessTarget {
            key: self.key,
            instance: self.instance?,
        })
    }
}

/// Only populated for verified instances in the current desktop session.
#[derive(Clone, Debug)]
pub struct Application {
    pub owner_sid: String,
    pub id: Option<String>,
    pub window: bool,
}

// Generate typed keys and searchable fields from the same declaration.
macro_rules! process_fields {
    ($($(#[$attr:meta])* $key:ident => $id:literal $(| $alias:literal)*, $get:expr;)+
        @named $($named:ident => $name:literal $(| $other:literal)*, $extra:expr;)* ) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
        pub enum ProcessField { $($(#[$attr])* $key,)+ $($named,)* }

        impl ProcessField {
            const fn field(self) -> Field<ProcessRow> {
                match self {
                    $(Self::$key => Field::<ProcessRow>::new($id, $get).aliases(&[$($alias),*]),)+
                    $(Self::$named => Field::<ProcessRow>::new($name, $extra).aliases(&[$($other),*]),)*
                }
            }
            pub fn id(self) -> &'static str { self.field().name }
            fn accessor(self) -> Accessor<ProcessRow> { self.field().accessor }
        }
        impl Searchable for ProcessRow {
            const FIELDS: &'static [Field<Self>] = &[$(ProcessField::$key.field(),)+];
            const NAMED_ONLY: &'static [Field<Self>] = &[$(ProcessField::$named.field(),)*];
        }
    };
}

process_fields! {
    #[default] Pid => "pid", Accessor::Identifier(|r| Some(r.key.pid));
    Name => "name", Accessor::Text(|r| Some(r.name.as_str().into()));
    Cpu => "cpu", Accessor::Percent(|r| r.cpu_percent);
    Memory => "memory" | "mem", Accessor::Bytes(|r| Some(r.memory_bytes));
    User => "user" | "owner", Accessor::Text(|r| r.user.as_deref().map(Into::into));
    @named
    Disk => "disk", Accessor::Bytes(ProcessRow::disk_bps);
    Network => "network" | "net", Accessor::Bytes(ProcessRow::network_bps);
    ParentPid => "ppid" | "parent", Accessor::Identifier(|r| r.parent);
}

impl ProcessField {
    pub fn unit(self) -> Unit {
        self.accessor().unit()
    }
    pub fn value(self, row: &ProcessRow) -> Option<Value<'_>> {
        self.accessor().value(row)
    }
    pub fn descending(self, reversed: bool) -> bool {
        matches!(self.unit(), Unit::Percent | Unit::Bytes) ^ reversed
    }
    pub fn compare(self, a: &ProcessRow, b: &ProcessRow, reversed: bool) -> Ordering {
        self.accessor()
            .compare(a, b, self.descending(reversed))
            .then_with(|| a.key.pid.cmp(&b.key.pid))
    }
}

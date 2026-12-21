use super::{Field, ProcessRow, Search, Snapshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Text,
    Identifier,
    Percent,
    Bytes,
}

impl Field {
    pub fn unit(self) -> Unit {
        match self {
            Self::Name | Self::User => Unit::Text,
            Self::Pid => Unit::Identifier,
            Self::Cpu => Unit::Percent,
            Self::Memory => Unit::Bytes,
        }
    }
}

pub enum Filter {
    Contains(Search),
    CpuAtLeast(f32),
    MemoryAtLeast(u64),
    All(Vec<Self>),
    Any(Vec<Self>),
}

impl Filter {
    pub fn search(text: &str) -> Self {
        Self::Contains(Search::new(text))
    }

    pub fn matches(&self, row: &ProcessRow) -> bool {
        match self {
            Self::CpuAtLeast(min) => row.cpu_percent.is_some_and(|v| v >= *min),
            Self::MemoryAtLeast(min) => row.memory_bytes >= *min,
            Self::All(parts) => parts.iter().all(|p| p.matches(row)),
            Self::Any(parts) => parts.iter().any(|p| p.matches(row)),
            Self::Contains(search) => search.matches(row),
        }
    }
}

impl Snapshot {
    pub fn query_processes<'a>(
        &'a self,
        filter: &'a Filter,
    ) -> impl Iterator<Item = &'a ProcessRow> {
        self.processes
            .data
            .iter()
            .flat_map(|rows| rows.iter())
            .filter(|row| filter.matches(row))
    }
}

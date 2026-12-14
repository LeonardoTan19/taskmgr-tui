mod metrics;
pub use metrics::{DiskCounters, DiskInfo, GpuInfo, NetworkCounters, NetworkInfo, SystemInfo};
mod process;

pub use process::{ProcessKey, ProcessRow, ProcessTarget, Termination};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceError {
    Unavailable,
    Denied,
    Unsupported,
    Io,
    Timeout,
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "数据源不可用",
            Self::Denied => "权限不足",
            Self::Unsupported => "系统不支持此操作",
            Self::Io => "系统读写失败",
            Self::Timeout => "操作超时，未确认退出",
        })
    }
}

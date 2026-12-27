pub(crate) mod endpoints;
mod link;
pub(crate) mod machine;
pub(super) mod performance;
pub(super) mod process;
pub(super) mod service;
pub(super) mod session;
pub(super) mod startup;
mod storage;
pub(crate) mod traffic;

use crate::core::SourceError;

fn win_error(error: windows::core::Error) -> SourceError {
    use windows::Win32::Foundation::*;
    match error.code() {
        E_ACCESSDENIED => SourceError::Denied,
        c if c == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => SourceError::Changed,
        c if c == ERROR_SERVICE_REQUEST_TIMEOUT.to_hresult() => SourceError::Timeout,
        _ => SourceError::Io,
    }
}

pub fn config_path() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("APPDATA")?);
    Some(dir.join("taskmgr-tui").join("config.toml"))
}

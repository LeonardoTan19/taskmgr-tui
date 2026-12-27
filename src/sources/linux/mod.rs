pub(crate) mod endpoints;
pub(crate) mod machine;
pub(super) mod performance;
pub(super) mod process;
pub(super) mod service;
pub(super) mod session;
pub(super) mod startup;
mod storage;
pub(crate) mod traffic;
mod user_units;

pub fn config_path() -> Option<std::path::PathBuf> {
    let dir = std::env::home_dir()?.join(".config");
    Some(dir.join("taskmgr-tui").join("config.toml"))
}

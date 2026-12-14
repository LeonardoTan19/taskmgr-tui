use std::{fs, process::Command};

#[test]
fn logging_precedes_terminal_setup_and_respects_cli_priority() {
    let dir = std::env::temp_dir().join(format!("taskmgr-diagnostics-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("config.toml");
    fs::write(
        &path,
        "[logging]\ndir='logs'\nlevel='off'\n[safety]\nreadonly='PRIVATE_VALUE'",
    )
    .unwrap();
    // No tty is attached. Even on early exit, startup diagnostics must flush.
    let output = Command::new(env!("CARGO_BIN_EXE_taskmgr-tui"))
        .current_dir(&dir)
        .env("RUST_LOG", "error")
        .env("TASKMGR_TEST_SECRET", "SECRET_VALUE")
        .args([
            "--config",
            "config.toml",
            "--lang",
            "en-US",
            "--log-level",
            "info",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let mut contents = String::new();
    for entry in fs::read_dir(dir.join("logs")).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(name.starts_with("taskmgr-tui.") && name.ends_with(".log"));
        contents.push_str(&fs::read_to_string(entry.path()).unwrap());
    }
    assert!(contents.contains("readonly=true") && contents.contains("en-US"));
    assert!(contents.contains("config.safety"));
    assert!(!contents.contains("PRIVATE_VALUE") && !contents.contains("SECRET_VALUE"));
    fs::remove_dir_all(dir).unwrap();
}

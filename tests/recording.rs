use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn headless_records_jsonl_without_a_terminal_or_overwriting_files() {
    let dir = std::env::temp_dir().join(format!("taskmgr-record-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("config.toml"),"[logging]\ndir='logs'\n[record]\noutput_dir='captures'\ninterval='50ms'\n[intervals]\nsystem='3s'").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_taskmgr-tui"))
            .current_dir(&dir)
            .args([
                "record",
                "--config",
                "config.toml",
                "--readonly",
                "--duration",
                "350ms",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    let args = ["--output", "test.jsonl", "--interval", "100ms"];
    let out = run(&args);
    assert!(out.status.success(), "{:?}", out);
    let path = dir.join("test.jsonl");
    let bytes = fs::read_to_string(&path).unwrap();
    assert!(bytes.ends_with('\n'));
    let lines: Vec<Value> = bytes
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let [header, samples @ .., footer] = lines.as_slice() else {
        panic!("incomplete file")
    };
    assert_eq!(header["kind"], "header");
    assert_eq!(header["schema"], 1);
    assert_eq!(header["interval_ms"], 100);
    assert_eq!(header["sampling_intervals_ms"]["system"], 250);
    assert_eq!(
        header["domains"],
        serde_json::json!(["system", "disks", "networks", "gpus"])
    );
    assert!(!samples.is_empty());
    for (i, line) in samples.iter().enumerate() {
        assert_eq!(line["kind"], "sample");
        assert_eq!(line["seq"], i + 1);
        assert!(line.get("process").is_none());
    }
    assert_eq!(footer["kind"], "footer");
    assert_eq!(footer["samples"], samples.len());
    assert_eq!(
        footer["dropped"].as_u64().unwrap() + samples.len() as u64,
        3
    );
    assert!(!run(&args).status.success());
    assert_eq!(bytes, fs::read_to_string(path).unwrap());
    assert!(!run(&["--interval", "0ms"]).status.success());
    assert!(
        !run(&["--process", "1", "--process-name", "init"])
            .status
            .success()
    );
    assert!(
        !run(&["--process-name", "taskmgr-nonexistent-name-0123456789"])
            .status
            .success()
    );
    assert!(!dir.join("captures").exists());
    assert!(run(&[]).status.success());
    let entry = fs::read_dir(dir.join("captures"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let text = fs::read_to_string(entry.path()).unwrap();
    let h: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(h["interval_ms"], 50);
    assert_eq!(h["sampling_intervals_ms"]["system"], 3000);
    fs::remove_dir_all(dir).unwrap();
}

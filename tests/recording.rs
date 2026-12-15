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

#[test]
fn recording_by_pid_populates_target_metrics_after_warmup() {
    // A Windows process created in the current second cannot yet be bound.
    std::thread::sleep(std::time::Duration::from_millis(if cfg!(windows) {
        1100
    } else {
        100
    }));
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("taskmgr-record-pid-{pid}"));
    fs::create_dir(&dir).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_taskmgr-tui"))
        .current_dir(&dir)
        .args([
            "record",
            "--log-level",
            "off",
            "--process",
            &pid.to_string(),
            "--interval",
            "250ms",
            "--duration",
            "1250ms",
            "--output",
            "pid.jsonl",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = fs::read_to_string(dir.join("pid.jsonl")).unwrap();
    let mut lines = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = lines.next().unwrap();
    assert_eq!(header["target"]["pid"], pid);
    assert!(header["target"].get("exe").is_some());
    let samples: Vec<_> = lines.filter(|v| v["kind"] == "sample").collect();
    assert!(
        samples
            .iter()
            .any(|v| v["process"]["virtual_memory"].is_u64())
    );
    for v in samples {
        let row = &v["process"];
        assert_eq!(row["pid"], pid);
        assert!(row.get("instance").is_none());
        for key in ["exe", "read_bps", "write_bps"] {
            assert!(row.get(key).is_some());
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

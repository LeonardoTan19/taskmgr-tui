use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("taskmgr-replay-{tag}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("config.toml"), "[logging]\ndir='logs'").unwrap();
        Self(path)
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_taskmgr-tui"))
            .current_dir(&self.0)
            .args([
                "--lang",
                "en-US",
                "--config",
                "config.toml",
                "replay",
                "a.jsonl",
            ])
            .args(args)
            .output()
            .unwrap()
    }
    fn success(&self, args: &[&str]) -> String {
        let result = self.run(args);
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
#[test]
fn relative_ranges_cross_sparse_blocks_and_ignore_duplicate_sources() {
    let dir = Fixture::new("range");
    for (name, start, offset) in [("a", 1000, 0), ("b", 99999, 10)] {
        let mut lines = vec![
            json!({"kind":"header","schema":2,"interval_ms":100,"domains":["system"]}).to_string(),
        ];
        for n in 0..140 {
            if n == 64 {
                lines.push("invalid".into())
            }
            lines.push(
                json!({"kind":"sample","seq":n+1,"t":start+n*100,
                "system":{"state":"ready","source_t":start+n/2*200,"data":{"cpu":n/2+offset}}})
                .to_string(),
            );
        }
        lines.push(json!({"kind":"footer","samples":140,"dropped":2}).to_string());
        fs::write(dir.0.join(format!("{name}.jsonl")), lines.join("\n")).unwrap();
    }
    let text = dir.success(&[
        "--compare",
        "b.jsonl",
        "--from-ms",
        "12800",
        "--to-ms",
        "13000",
        "--summary",
    ]);
    for line in [
        "A  system.cpu (%)  64.00 / 64.50 / 65.00 @ 13000   2",
        "B  system.cpu (%)  74.00 / 74.50 / 75.00 @ 13000   2",
    ] {
        assert!(text.lines().any(|s| s == line), "{text}");
    }
    assert_eq!(text.matches("dropped=2").count(), 2);
    assert_eq!(text.matches("Bad lines=1").count(), 2);
    let text = dir.success(&["--summary", "--from-ms", "6400", "--to-ms", "6400"]);
    assert!(text.contains("32.00 / 32.00 / 32.00 @ 6400   1"));
}
#[test]
fn damaged_tail_clock_changes_and_process_exit() {
    let dir = Fixture::new("damage");
    fs::write(dir.0.join("a.jsonl"),r#"{"kind":"header","schema":2,"interval_ms":100,"domains":["process","networks"],"target":{"pid":123}}
{"kind":"sample","seq":1,"t":200,"process_meta":{"state":"ready","source_t":190},"process":{"cpu":15},"networks":{"state":"ready","source_t":190,"items":[{"id":"eth,0","rx_bps":5}]}}
{"kind":"sample","seq":2,"t":150,"process_meta":{"state":"failed","source_t":190},"process":{"cpu":15}}
{"kind":"sample","seq":3,"t":650,"process_meta":{"state":"ready","source_t":640},"process":null}
{"kind":"sam"#).unwrap();
    let text = dir.success(&["--summary"]);
    for part in [
        "Missing/invalid footer",
        "Clock rollbacks=1",
        "Possible gaps=1",
        "Bad lines=1",
        "PID 123",
        "15.00 / 15.00 / 15.00 @ 0   1",
    ] {
        assert!(text.contains(part), "{text}")
    }
    dir.success(&["--csv", "out.csv"]);
    let csv = fs::read_to_string(dir.0.join("out.csv")).unwrap();
    assert!(csv.contains("A,500,3,650,process,640,exited,\"\",cpu,%,\n"));
    assert!(csv.contains("A,0,2,150,process,190,failed"));
    assert!(csv.contains("\"eth,0\",rx_bps,B/s,5"));
    assert!(!dir.run(&["--csv", "out.csv"]).status.success());
    assert_eq!(fs::read_to_string(dir.0.join("out.csv")).unwrap(), csv);
}
#[test]
fn rejects_unreadable_recordings() {
    let dir = Fixture::new("invalid");
    for (data, reason) in [
        ("", "EOF"),
        (
            r#"{"kind":"header","schema":2,"domains":[],"interval_ms":100}"#,
            "No readable samples",
        ),
        (
            r#"{"kind":"header","schema":3,"domains":[],"interval_ms":100}
{"kind":"sample","seq":1,"t":1}"#,
            "Unsupported recording schema 3",
        ),
    ] {
        fs::write(dir.0.join("a.jsonl"), data).unwrap();
        let result = dir.run(&["--summary"]);
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn rejects_v1_before_reading_samples_or_creating_csv() {
    let dir = Fixture::new("v1");
    let data = r#"{"kind":"header","schema":1,"domains":["system"],"interval_ms":100}
{"kind":"sample","seq":1,"t":1,"system":{"state":"ready","source_t":1,"data":{"cpu":10}}}
{"kind":"footer","samples":1,"dropped":0}"#;
    let path = dir.0.join("a.jsonl");
    fs::write(&path, data).unwrap();
    for args in [&["--summary"][..], &["--csv", "old.csv"]] {
        let result = dir.run(args);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Only JSONL v2"));
    }
    assert!(!dir.0.join("old.csv").exists());
    assert_eq!(fs::read_to_string(path).unwrap(), data);
}

#[test]
fn exports_partition_gaps_separately_from_volume_space() {
    let dir = Fixture::new("v2-disks");
    fs::write(dir.0.join("a.jsonl"), r#"{"kind":"header","schema":2,"domains":["disks"],"interval_ms":100}
{"kind":"sample","seq":1,"t":1,"disks":{"state":"ready","source_t":1,"items":[{"id":"sda","kind":"device","unallocated":1024},{"id":"root","kind":"volume","parent":"sda","available":2048}]}}
{"kind":"footer","samples":1,"dropped":0}"#).unwrap();
    dir.success(&["--csv", "disk.csv"]);
    let csv = fs::read_to_string(dir.0.join("disk.csv")).unwrap();
    assert!(csv.contains("\"sda\",unallocated,B,1024"));
    assert!(csv.contains("\"root\",available,B,2048"));
    assert!(!csv.contains("\"sda\",available,"));
    assert!(!csv.contains("\"root\",unallocated,"));
}

//! JSONL v2. Only explicitly projected fields may leave the process.
use crate::{
    collect::{DomainView, SampleState, Snapshot},
    core::{ProcessRow, SourceError},
};
use serde_json::{Value, json};
use std::time::{Duration, SystemTime};

fn epoch(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn meta(state: SampleState, time: Option<SystemTime>) -> Value {
    let mut obj = json!({"source_t":time.map(epoch)});
    obj["state"] = json!(match state {
        SampleState::Pending => "pending",
        SampleState::Ready => "ready",
        SampleState::Stopped => "stopped",
        SampleState::Failed(e) => {
            obj["error"] = json!(match e {
                SourceError::Unsupported => "unsupported",
                SourceError::Denied => "denied",
                SourceError::Io => "io",
                _ => "unavailable",
            });
            "failed"
        }
    });
    obj
}
fn domain<T, H>(v: &DomainView<T, H>, key: &str, data: impl FnOnce(&T) -> Value) -> Value {
    let mut obj = meta(v.state, v.sampled_at);
    obj[key] = v.data.as_deref().map_or(Value::Null, data);
    obj
}
fn identity(row: &ProcessRow) -> Value {
    json!({
        "pid": row.key.pid,
        "start_time": row.key.start_time.saturating_mul(1000),
        "name": row.name,
        "exe": row.metrics.as_ref().and_then(|m|m.exe.as_deref()),
    })
}

pub struct Target {
    pub(super) pid: u32,
    pub(super) instance: u64,
    identity: Value,
    last: Value,
    time: Option<SystemTime>,
    exited: bool,
}
impl Target {
    pub fn bind(row: &ProcessRow) -> Option<Self> {
        Some(Self {
            pid: row.key.pid,
            instance: row.instance?,
            identity: identity(row),
            last: Value::Null,
            time: None,
            exited: false,
        })
    }
    pub(super) fn needs_exe(&self) -> bool {
        self.identity["exe"].is_null()
    }
    pub(super) fn fill_exe(&mut self, exe: Option<String>) {
        self.identity["exe"] = json!(exe);
    }
    fn update(&mut self, v: &DomainView<Vec<ProcessRow>>) -> Value {
        let mut state = v.state;
        // A failed refresh retains the previous snapshot, including its timestamp.
        if self.exited {
            self.time = v.sampled_at;
        } else if let Some(rows) = v.data.as_ref() {
            match rows.iter().find(|r| r.key.pid == self.pid) {
                Some(r) if !r.exited && r.instance.is_none() => {
                    if state == SampleState::Ready {
                        state = SampleState::Failed(SourceError::Unavailable);
                    }
                }
                Some(r) if r.instance == Some(self.instance) => {
                    if self.time != v.sampled_at {
                        self.time = v.sampled_at;
                        self.last = identity(r);
                        self.last["cpu"] = json!(r.cpu_percent);
                        self.last["memory"] = json!(r.memory_bytes);
                        self.last["virtual_memory"] =
                            json!(r.metrics.as_ref().map(|m| m.virtual_memory));
                        self.last["read_bps"] = json!(r.metrics.as_ref().and_then(|m| m.read_bps));
                        self.last["write_bps"] =
                            json!(r.metrics.as_ref().and_then(|m| m.write_bps));
                    }
                }
                _ if state == SampleState::Ready => {
                    self.exited = true;
                    self.time = v.sampled_at;
                    self.last = Value::Null;
                }
                _ => {}
            }
        }
        meta(state, self.time)
    }
}

fn intervals(s: &Snapshot, process: bool) -> Value {
    let mut result = json!({
        "system": s.system.interval.as_millis(),
        "disks": s.disks.interval.as_millis(),
        "networks": s.networks.interval.as_millis(),
        "gpus": s.gpus.interval.as_millis(),
    });
    if process {
        result["process"] = json!(s.processes.interval.as_millis());
    }
    result
}
pub struct Session {
    target: Option<Target>,
    intervals: Value,
}
impl Session {
    pub fn new(s: &Snapshot, target: Option<Target>) -> Self {
        Self {
            intervals: intervals(s, target.is_some()),
            target,
        }
    }
    pub fn header(&self, interval: Duration) -> Value {
        let mut domains = vec!["system", "disks", "networks", "gpus"];
        if self.target.is_some() {
            domains.push("process");
        }
        json!({
            "kind": "header",
            "schema": super::SCHEMA,
            "app": concat!(env!("CARGO_PKG_NAME")," ",env!("CARGO_PKG_VERSION")),
            "started_at": epoch(SystemTime::now()),
            "interval_ms": interval.as_millis(),
            "sampling_intervals_ms": self.intervals,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "domains": domains,
            "target": self.target.as_ref().map(|t|&t.identity),
        })
    }

    pub fn sample(&mut self, s: &Snapshot, seq: u64) -> Value {
        let mut line = json!({"kind":"sample","seq":seq,"t":epoch(SystemTime::now())});
        line["system"] = domain(&s.system, "data", |d| {
            json!({
                "cpu": d.cpu_percent, "cores": d.cores,
                "memory_used": d.memory_used, "memory_total": d.memory_total,
                "memory_available": d.memory_available,
                "swap_used": d.swap_used, "swap_total": d.swap_total,
            })
        });
        line["disks"] = domain(&s.disks, "items", |items| {
            items
                .iter()
                .map(|d| {
                    json!({
                        "id": d.id, "name": d.name,
                        "read_bps": d.read_bps, "write_bps": d.write_bps,
                        "kind": d.layout.kind, "parent": d.layout.parent,
                        "backing": d.layout.backing,
                        "filesystem": (!d.layout.filesystem.is_empty()).then_some(&d.layout.filesystem),
                        "total": d.total, "unallocated": d.layout.unallocated,
                        "available": (d.layout.kind == crate::core::DiskKind::Volume).then_some(d.available),
                    })
                })
                .collect()
        });
        line["networks"] = domain(&s.networks, "items", |items| {
            items
                .iter()
                .map(|d| {
                    json!({
                        "id": d.id, "name": d.name,
                        "rx_bps": d.rx_bps, "tx_bps": d.tx_bps,
                    })
                })
                .collect()
        });
        line["gpus"] = domain(&s.gpus, "items", |items| {
            items
                .iter()
                .map(|d| {
                    json!({
                        "id": d.id, "name": d.name, "usage": d.usage,
                        "memory_used": d.memory_used, "memory_total": d.memory_total,
                    })
                })
                .collect()
        });
        if let Some(target) = &mut self.target {
            line["process_meta"] = target.update(&s.processes);
            line["process"] = target.last.clone();
        }
        let current = intervals(s, self.target.is_some());
        if current != self.intervals {
            self.intervals = current;
            line["sampling_intervals_ms"] = self.intervals.clone();
        }
        line
    }
}
pub fn footer(samples: u64, dropped: u64, elapsed: Duration) -> Value {
    json!({"kind":"footer","ended_at":epoch(SystemTime::now()),"samples":samples,"duration_ms":elapsed.as_millis(),"dropped":dropped})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{ProcessKey, ProcessMetrics};
    use std::sync::Arc;

    fn row(instance: Option<u64>) -> ProcessRow {
        ProcessRow {
            key: ProcessKey {
                pid: 1234,
                start_time: 1789999900,
            },
            name: "game".into(),
            can_terminate: false,
            exited: false,
            user: None,
            parent: None,
            memory_bytes: 100,
            cpu_percent: Some(23.0),
            instance,
            metrics: Some(Box::new(ProcessMetrics::default())),
        }
    }
    #[test]
    fn lost_identity_is_transient_but_pid_reuse_is_final() {
        let mut view = Snapshot::default();
        let mut session = Session::new(&view, Target::bind(&row(Some(1))));
        let mut sample = |n, state, instance| {
            view.processes.state = state;
            view.processes.sampled_at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(n));
            view.processes.data = Some(Arc::new(vec![row(instance)]));
            session.sample(&view, n)
        };
        let a = sample(1, SampleState::Ready, Some(1));
        assert_eq!(a["process"]["start_time"], 1789999900000u64);
        assert!(a["process"].get("instance").is_none());
        let b = sample(2, SampleState::Ready, None);
        assert_eq!(
            b["process_meta"],
            json!({"state":"failed","source_t":1000,"error":"unavailable"})
        );
        assert_eq!(a["process"], b["process"]);
        let c = sample(3, SampleState::Ready, Some(1));
        assert_eq!(c["process_meta"]["source_t"], 3000);
        assert_eq!(
            sample(4, SampleState::Ready, Some(2)).get("process"),
            Some(&Value::Null)
        );
        assert_eq!(
            sample(5, SampleState::Ready, Some(1)).get("process"),
            Some(&Value::Null)
        );
    }
    #[test]
    fn empty_failed_and_pending_domains_and_interval_reload() {
        let mut view = Snapshot::default();
        view.networks.interval = Duration::from_secs(2);
        let mut session = Session::new(&view, None);
        assert_eq!(
            session.header(Duration::from_secs(1))["sampling_intervals_ms"]["networks"],
            2000
        );
        view.networks.data = Some(Arc::new(vec![]));
        view.networks.sampled_at = Some(SystemTime::UNIX_EPOCH);
        view.networks.state = SampleState::Ready;
        let a = session.sample(&view, 1);
        assert_eq!(a["networks"]["items"], json!([]));
        assert_eq!(
            a["gpus"],
            json!({"state":"pending","source_t":null,"items":null})
        );
        assert!(a.get("process_meta").is_none() && a.get("process").is_none());
        view.networks.state = SampleState::Failed(SourceError::Denied);
        view.system.interval = Duration::from_millis(250);
        let b = session.sample(&view, 2);
        assert_eq!(
            b["networks"],
            json!({"state":"failed","source_t":0,"error":"denied","items":[]})
        );
        assert_eq!(b["sampling_intervals_ms"]["system"], 250);
        assert_eq!(b["sampling_intervals_ms"]["networks"], 2000);
        assert!(
            session
                .sample(&view, 3)
                .get("sampling_intervals_ms")
                .is_none()
        );
    }

    #[test]
    fn documented_session_reuses_network_point_and_keeps_recording_after_exit() {
        let lines: Vec<Value> = include_str!("../../docs/ARCHITECTURE.md")
            .lines()
            .skip_while(|s| *s != "```jsonl")
            .skip(1)
            .take_while(|s| !s.starts_with("```"))
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        let [header, a, b, end] = lines.as_slice() else {
            panic!("invalid example")
        };
        assert_eq!(
            header["sampling_intervals_ms"],
            json!({"networks":2000,"process":1000})
        );
        let source_t = a["networks"]["source_t"]
            .as_u64()
            .expect("first network timestamp");
        assert_eq!(b["networks"]["source_t"].as_u64(), Some(source_t));
        assert!(a["process"].is_object());
        assert_eq!(b.get("process"), Some(&Value::Null));
        assert_eq!(end["dropped"], 0);
    }

    #[test]
    fn v2_disk_items_preserve_topology_and_distinguish_free_space() {
        use crate::core::{DiskInfo, DiskKind, DiskLayout};
        let mut s = Snapshot::default();
        s.disks.data = Some(Arc::new(vec![
            DiskInfo {
                id: "block:device".into(),
                layout: DiskLayout {
                    kind: DiskKind::Device,
                    unallocated: Some(1024),
                    ..Default::default()
                },
                ..Default::default()
            },
            DiskInfo {
                id: "mount".into(),
                available: 2048,
                layout: DiskLayout {
                    parent: Some("block:device".into()),
                    filesystem: "ext4".into(),
                    ..Default::default()
                },
                ..Default::default()
            },
        ]));
        let line = Session::new(&s, None).sample(&s, 1);
        let items = line["disks"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["kind"], "device");
        assert_eq!(items[0]["unallocated"], 1024);
        assert!(items[0]["available"].is_null());
        assert_eq!(items[1]["kind"], "volume");
        assert_eq!(items[1]["parent"], items[0]["id"]);
        assert_eq!(items[1]["filesystem"], "ext4");
        assert_eq!(items[1]["available"], 2048);
        assert!(items[1]["unallocated"].is_null());
    }
}

use super::reader::{Frame, Recording};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    io::{self, Write},
    ops::RangeInclusive,
};

const SYSTEM: &[(&str, &str)] = &[
    ("cpu", "%"),
    ("memory_used", "B"),
    ("memory_total", "B"),
    ("memory_available", "B"),
    ("swap_used", "B"),
    ("swap_total", "B"),
];
const PROCESS: &[(&str, &str)] = &[
    ("cpu", "%"),
    ("memory", "B"),
    ("virtual_memory", "B"),
    ("read_bps", "B/s"),
    ("write_bps", "B/s"),
];
const DISKS: &[(&str, &str)] = &[
    ("read_bps", "B/s"),
    ("write_bps", "B/s"),
    ("total", "B"),
    ("available", "B"),
    ("unallocated", "B"),
];
const NETWORKS: &[(&str, &str)] = &[("rx_bps", "B/s"), ("tx_bps", "B/s")];
const GPUS: &[(&str, &str)] = &[("usage", "%"), ("memory_used", "B"), ("memory_total", "B")];

pub struct Point<'a> {
    pub domain: &'static str,
    pub id: std::borrow::Cow<'a, str>,
    pub metric: &'static str,
    pub unit: &'static str,
    pub state: &'static str,
    pub source: Option<u64>,
    pub value: &'a Value,
}
impl Point<'_> {
    pub fn label(&self) -> String {
        if self.metric.is_empty() {
            return self.domain.into();
        }
        let id = if self.id.is_empty() {
            String::new()
        } else {
            format!("[{}]", self.id)
        };
        format!("{}{id}.{} ({})", self.domain, self.metric, self.unit)
    }
}

fn state_of(meta: &Value) -> &'static str {
    match meta["state"].as_str() {
        Some("ready") => "ready",
        Some("failed") => "failed",
        Some("stopped") => "stopped",
        Some("pending") => "pending",
        _ => "unknown",
    }
}

pub fn points<'a>(row: &'a Value) -> Vec<Point<'a>> {
    let mut out = vec![];
    for (domain, fields) in [
        ("system", SYSTEM),
        ("process", PROCESS),
        ("disks", DISKS),
        ("networks", NETWORKS),
        ("gpus", GPUS),
    ] {
        let key = if domain == "process" {
            "process_meta"
        } else {
            domain
        };
        let Some(meta) = row.get(key) else { continue };
        let source = meta["source_t"].as_u64();
        let state = if domain == "process" && meta["state"] == "ready" && row["process"].is_null() {
            "exited"
        } else {
            state_of(meta)
        };
        let mut emit = |id, data: &'a Value| {
            for &(metric, unit) in fields {
                if domain == "disks"
                    && match metric {
                        "available" => data["kind"] != "volume",
                        "unallocated" => data["kind"] != "device" && data["kind"] != "virtual",
                        _ => false,
                    }
                {
                    continue;
                }
                out.push(Point {
                    domain,
                    id: std::borrow::Cow::Borrowed(id),
                    metric,
                    unit,
                    state,
                    source,
                    value: &data[metric],
                });
            }
        };
        match domain {
            "system" => emit("", &meta["data"]),
            "process" => emit("", &row["process"]),
            _ => {
                if let Some(items) = meta["items"].as_array().filter(|a| !a.is_empty()) {
                    for item in items {
                        emit(item["id"].as_str().unwrap_or("?"), item)
                    }
                } else {
                    out.push(Point {
                        domain,
                        id: "".into(),
                        metric: "",
                        unit: "",
                        state,
                        source,
                        value: &Value::Null,
                    })
                }
            }
        }
    }
    if let Some(cores) = row["system"]["data"]["cores"].as_array() {
        let meta = &row["system"];
        for (index, value) in cores.iter().enumerate() {
            out.push(Point {
                domain: "cores",
                id: std::borrow::Cow::Owned(index.to_string()),
                metric: "cpu",
                unit: "%",
                state: state_of(meta),
                source: meta["source_t"].as_u64(),
                value,
            });
        }
    }
    out
}

#[derive(Default)]
struct Stats {
    count: u64,
    sum: f64,
    min: f64,
    max: f64,
    peak: u64,
}
impl Stats {
    fn add(&mut self, v: f64, ms: u64) {
        if self.count == 0 || v > self.max {
            self.max = v;
            self.peak = ms
        }
        if self.count == 0 || v < self.min {
            self.min = v
        }
        self.sum += v;
        self.count += 1;
    }
}

fn csv_id(id: &str) -> String {
    let prefix = if id.trim_start().starts_with(['=', '+', '-', '@']) {
        "'"
    } else {
        ""
    };
    format!("\"{prefix}{}\"", id.replace('"', "\"\""))
}

pub const HEADER: &str =
    "recording,elapsed_ms,seq,t_ms,domain,source_ms,state,device_id,metric,unit,value";
#[derive(Default)]
pub struct Report {
    pub samples: usize,
    stats: BTreeMap<(u8, String), Stats>,
}

pub fn compare(a: &Report, b: Option<&Report>) -> Vec<String> {
    let mut lines = vec![crate::i18n::tr("replay.stats").to_string()];
    let mut keys = std::collections::BTreeSet::from_iter(a.stats.keys());
    if let Some(b) = b {
        keys.extend(b.stats.keys())
    }
    for key in keys {
        for (tag, r) in [("A", Some(a)), ("B", b)] {
            let Some(r) = r else { continue };
            let label = &key.1;
            lines.push(match r.stats.get(key) {
                Some(s) if s.count > 0 => format!(
                    "{tag}  {label}  {:.2} / {:.2} / {:.2} @ {}   {}",
                    s.min,
                    s.sum / s.count as f64,
                    s.max,
                    s.peak,
                    s.count
                ),
                _ => format!("{tag}  {label}  —"),
            });
        }
    }
    lines
}

pub fn analyze(
    rec: &mut Recording,
    name: &str,
    range: &RangeInclusive<u64>,
    mut csv: Option<&mut dyn Write>,
) -> io::Result<Report> {
    let mut report = Report::default();
    let mut last = HashMap::new();

    for index in rec.lower_bound(*range.start())?..rec.count {
        let Frame { ms, row } = rec.at(index)?;
        if ms > *range.end() {
            break;
        }
        report.samples += 1;
        let mut fresh = false;
        let mut domain = "";
        for p in points(&row) {
            if let Some(w) = csv.as_deref_mut() {
                let value = p
                    .value
                    .as_number()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let source = p.source.map(|v| v.to_string()).unwrap_or_default();
                writeln!(
                    w,
                    "{name},{ms},{},{},{},{source},{},{},{},{},{value}",
                    row["seq"],
                    row["t"],
                    p.domain,
                    p.state,
                    csv_id(&p.id),
                    p.metric,
                    p.unit
                )?;
                continue;
            }
            if domain != p.domain {
                domain = p.domain;
                fresh = p.state == "ready"
                    && p.source.is_some_and(|t| last.insert(domain, t) != Some(t));
            }
            if !p.metric.is_empty() {
                let order = match domain {
                    "system" => 0,
                    "process" => 1,
                    "cores" => 3,
                    _ => 2,
                };
                let stat = report.stats.entry((order, p.label())).or_default();
                if fresh && let Some(v) = p.value.as_f64() {
                    stat.add(v, ms)
                }
            }
        }
    }
    Ok(report)
}

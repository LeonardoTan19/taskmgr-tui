//! Synthetic samples only. Do not query the host or open the user's config.
use crate::{
    collect::{DomainView, SampleState, Snapshot, history::Project},
    core::{
        Application, DiskInfo, DiskKind, EndpointRow, Entry, EntryStatus, GpuInfo, NetworkInfo,
        Owner, ProcessKey, ProcessMetrics, ProcessRow, Protocol, ServiceState, SessionState,
        StartupInfo, SystemInfo,
    },
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn ready<T, H>(data: T) -> DomainView<T, H> {
    DomainView {
        state: SampleState::Ready,
        data: Some(Arc::new(data)),
        ..Default::default()
    }
}

fn series<T: Project<H>, H>(now: Instant, sample: impl Fn(u64) -> T) -> DomainView<T, H> {
    let mut domain = ready(sample(0));
    let mut ids = Arc::default();
    for i in (0..=240).rev() {
        let point = sample(i).project(&mut ids);
        domain
            .history
            .push_back((now - Duration::from_millis(i * 250), Arc::new(point)));
    }
    domain
}

fn processes() -> Vec<ProcessRow> {
    let mut rows = Vec::new();
    for (root, name, cpu, mib, count) in [
        (8720, "Code.exe", 16.3, 1940, 6),
        (12144, "msedge.exe", 8.2, 2740, 9),
        (3468, "rustc.exe", 11.6, 1288, 1),
        (4904, "MsMpEng.exe", 4.2, 330, 1),
        (17584, "WindowsTerminal.exe", 2.3, 197, 2),
        (12908, "OneDrive.exe", 1.8, 125, 1),
        (1164, "dwm.exe", 1.4, 86, 1),
        (3492, "explorer.exe", 1.2, 294, 1),
        (6396, "SearchHost.exe", 0.8, 116, 1),
        (12324, "taskmgr-tui.exe", 0.5, 23, 1),
        (8360, "pwsh.exe", 0.3, 61, 1),
        (2908, "svchost.exe", 0.2, 18, 1),
        (13456, "PhoneExperienceHost.exe", 0.1, 76, 1),
        (3260, "RuntimeBroker.exe", 0., 14, 1),
        (7504, "TextInputHost.exe", 0., 31, 1),
        (2284, "ctfmon.exe", 0., 9, 1),
        (13924, "Widgets.exe", 0., 108, 1),
        (9340, "Notepad.exe", 0., 36, 1),
        (2520, "sihost.exe", 0., 11, 1),
        (9976, "SnippingTool.exe", 0., 65, 1),
        (2448, "fontdrvhost.exe", 0., 16, 1),
        (9056, "SecurityHealthSystray.exe", 0., 7, 1),
    ] {
        for i in 0..count {
            let pid = root + i * 4;
            let user = match root {
                4904 | 2908 => "SYSTEM",
                1164 => "DWM-1",
                _ => "Leo",
            };
            rows.push(ProcessRow {
                key: ProcessKey {
                    pid,
                    start_time: 1_700_000_000 + u64::from(pid),
                },
                parent: (i > 0).then_some(root),
                instance: Some(pid.into()),
                can_terminate: user == "Leo" && name != "taskmgr-tui.exe",
                exited: false,
                name: name.into(),
                user: Some(user.into()),
                cpu_percent: Some(cpu / count as f32),
                memory_bytes: ((mib as u64) << 20) / u64::from(count),
                metrics: Some(Box::new(ProcessMetrics {
                    disk_bps: Some(u64::from(pid % 17) * 8192),
                    network_bps: Some(u64::from(pid % 5) * 1024),
                    application: (count > 1).then(|| Application {
                        owner_sid: "demo".into(),
                        window: i == 0,
                        id: None,
                    }),
                    ..Default::default()
                })),
            });
        }
    }
    rows
}

fn entry(name: &str, status: EntryStatus, detail: &str) -> Entry {
    Entry {
        name: name.into(),
        status,
        detail: detail.into(),
        change: None,
    }
}

pub(super) fn snapshot(now: Instant) -> Snapshot {
    // Integer waves keep the same chart buckets and peaks across platforms.
    let wave = |i: u64, period: u64| (i % period).abs_diff(period / 2) * 100 / (period / 2);
    let system = series(now, |i| {
        let cpu = if i == 0 {
            51.4
        } else {
            (12 + wave(i, 80) / 3 + wave(i, 26) / 5 + (i * 17 % 11)) as f32
        };
        let used = (10490 - i * 3 + (100 - wave(i, 36))) << 20;
        SystemInfo {
            cpu_percent: Some(cpu),
            cores: (0..12).map(|k| Some(cpu + (k as f32 - 5.5) * 2.)).collect(),
            memory_total: 16 << 30,
            memory_used: used,
            memory_available: (16 << 30) - used,
            swap_total: 4 << 30,
            swap_used: 540 << 20,
        }
    });
    let disks = series(now, |i| {
        let mut disk = DiskInfo {
            id: "0".into(),
            name: "NVMe SSD".into(),
            total: 512 << 30,
            available: 212 << 30,
            active_percent: Some(12.4),
            read_bps: Some(wave(i, 42) * 170_000),
            write_bps: Some(wave(i, 68) * 31_000),
            ..Default::default()
        };
        disk.layout.kind = DiskKind::Device;
        vec![disk]
    });
    let networks = series(now, |i| {
        vec![NetworkInfo {
            id: "1".into(),
            name: "Ethernet".into(),
            utilization: Some(6.2),
            rx_bps: Some(wave(i, 74) * 88_000),
            tx_bps: Some(wave(i, 30) * 12_000),
        }]
    });
    let gpus = series(now, |i| {
        vec![GpuInfo {
            id: "0".into(),
            name: "GPU 0".into(),
            usage: Some((wave(i, 94) / 4 + wave(i, 20) / 5) as f32),
            memory_used: Some(2410 << 20),
            memory_total: Some(8 << 30),
        }]
    });
    let services = ready(
        [
            ("AudioSrv", "Windows Audio", true),
            ("BITS", "Background Intelligent Transfer Service", false),
            ("Dhcp", "DHCP Client", true),
            ("Dnscache", "DNS Client", true),
            ("EventLog", "Windows Event Log", true),
            ("Spooler", "Print Spooler", false),
            ("WSearch", "Windows Search", true),
            ("wuauserv", "Windows Update", true),
        ]
        .map(|(name, detail, running)| {
            entry(
                name,
                EntryStatus::Service {
                    state: if running {
                        ServiceState::Running
                    } else {
                        ServiceState::Stopped
                    },
                    native: None,
                },
                detail,
            )
        })
        .to_vec(),
    );
    let startup = ready(
        [
            "OneDrive",
            "Teams",
            "Windows Security",
            "Terminal",
            "Phone Link",
            "Edge",
        ]
        .map(|name| {
            let info = StartupInfo {
                source: "Run",
                scope: if name == "Windows Security" {
                    "machine"
                } else {
                    "user"
                },
                state: StartupInfo::state(Some(matches!(name, "OneDrive" | "Windows Security"))),
                command: format!("{name}.exe"),
                context: String::new(),
                reason: None,
            };
            entry(name, EntryStatus::Startup(Box::new(info)), "")
        })
        .to_vec(),
    );
    let sessions = ready(vec![
        entry("Leo", EntryStatus::Session(SessionState::Active), "Console"),
        entry(
            "Alex",
            EntryStatus::Session(SessionState::Disconnected),
            "RDP-Tcp#1",
        ),
    ]);
    let endpoints = ready(
        [
            (8720, "Code.exe", 3000),
            (8360, "pwsh.exe", 8080),
            (12144, "msedge.exe", 51550),
            (12908, "OneDrive.exe", 51551),
            (6396, "SearchHost.exe", 51552),
        ]
        .map(|(pid, name, port)| {
            let connected = port > 50000;
            EndpointRow {
                protocol: Protocol::Tcp,
                local: ([192, 0, 2, 10], port).into(),
                remote: connected.then(|| ([203, 0, 113, 5], 443).into()),
                tcp_state: Some(if connected { "ESTABLISHED" } else { "LISTEN" }),
                owner: Some(Owner {
                    pid,
                    name: Some(name.into()),
                }),
            }
        })
        .to_vec(),
    );
    Snapshot {
        machine: ready(crate::core::MachineInfo {
            os: Ok("Windows 11 Pro".into()),
            kernel: Ok("10.0.26100".into()),
            arch: "x86_64".into(),
            processor: Ok("AMD Ryzen 5 7600".into()),
            physical: Ok(6),
            environment: Ok("Hyper-V"),
            topology: Ok([(0, (0..6).map(|i| vec![2 * i, 2 * i + 1]).collect())].into()),
            uptime: Ok(98214),
        }),
        system,
        disks,
        networks,
        gpus,
        processes: ready(processes()),
        services,
        startup,
        sessions,
        endpoints,
        ..Default::default()
    }
}

//! Run alone so other tests cannot contribute process I/O or TCP connections.
use super::{diff, store::Inspection, traffic};
use crate::{
    core::{DiskInfo, ProcessTarget},
    sources::{self, ProcessDemand, ProcessSource},
};
use std::{
    fs::OpenOptions,
    io::{Read, Seek, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

#[test]
#[ignore = "writes a temporary file and transfers data over loopback"]
fn live_process_io() {
    let pid = std::process::id();
    let path = std::env::temp_dir().join(format!("taskmgr-io-{pid}"));
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE);
    }
    let mut file = options
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    #[cfg(unix)]
    std::fs::remove_file(path).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    let mut source = sources::process_source();
    let mut inspector = sources::Inspector::default();
    let mut list = traffic::ListRates::default();
    let mut disks = diff::disks();
    let mut networks = diff::networks();
    // Windows defers identity checks until the next full second.
    let target = (0..40)
        .find_map(|_| {
            let rows = source.sample(ProcessDemand::List).unwrap();
            let row = rows.iter().find(|r| r.key.pid == pid).unwrap();
            if row.instance.is_none() {
                thread::sleep(Duration::from_millis(50));
            }
            Some(ProcessTarget {
                key: row.key,
                instance: row.instance?,
            })
        })
        .expect("verified test process");
    let request = Arc::new(Mutex::new(Inspection {
        target: Some(target),
        ..Default::default()
    }));
    let mut tcp = traffic::sampler(request);
    let interval = Duration::from_secs(1);
    let mut buf = vec![42; 16384];
    for phase in ["first", "tcp", "both", "both", "idle", "idle"] {
        for _ in 0..32 {
            if phase == "both" {
                file.rewind().unwrap();
                file.write_all(&buf).unwrap();
                file.sync_data().unwrap();
                #[cfg(target_os = "linux")]
                {
                    use std::os::fd::AsRawFd;
                    // SAFETY: the file stays open. Evict only its own clean pages.
                    unsafe {
                        libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
                    }
                }
                file.rewind().unwrap();
                file.read_exact(&mut buf).unwrap();
            }
            if matches!(phase, "tcp" | "both") {
                client.write_all(&buf).unwrap();
                server.read_exact(&mut buf).unwrap();
            }
            thread::sleep(Duration::from_millis(10));
        }
        let mut rows = source.sample(ProcessDemand::List).unwrap();
        rows.retain(|r| r.key.pid == pid);
        assert_eq!(rows[0].instance, Some(target.instance));
        list.enrich(&mut rows, interval);
        inspector.enrich(&mut rows, Some(target));
        let row = &rows[0];
        let profile = row.metrics.as_ref().unwrap().profile.as_ref().unwrap();
        let network = tcp(interval).unwrap().rates.map(|r| r.map(|v| v.bps));
        let devices = disks(interval).unwrap();
        let interfaces = networks(interval).unwrap();
        let links: Vec<_> = interfaces.iter().map(|n| [n.rx_bps, n.tx_bps]).collect();
        let disk = [profile.read_bps, profile.write_bps];
        let raw = sources::disk_reader()(pid);
        eprintln!(
            "{phase}: raw={:?} list={:?}/{:?} detail={disk:?}/{network:?} devices={:?} links={links:?}",
            raw,
            row.disk_bps(),
            row.network_bps(),
            DiskInfo::device_total(&devices)
        );
        assert_eq!(profile.disk_error, raw.err());
        if raw.is_err() {
            assert_eq!(row.disk_bps(), None);
            assert_eq!(disk, [None; 2]);
        } else if phase == "both" && cfg!(target_os = "linux") {
            assert!(row.disk_bps().unwrap() > 0 && profile.write_bps.unwrap() > 0);
        } else if phase == "idle" && cfg!(target_os = "linux") {
            assert_eq!(row.disk_bps(), Some(0));
            assert_eq!(disk, [Some(0); 2]);
        }
        if phase == "first" {
            assert_eq!(disk, [None; 2]);
            assert_eq!((row.disk_bps(), row.network_bps()), (None, None));
            assert!(matches!(network, Err(_) | Ok(None)));
            assert!(
                devices
                    .iter()
                    .all(|d| d.read_bps.is_none() && d.write_bps.is_none())
            );
            assert!(links.iter().all(|l| *l == [None; 2]));
        } else if network.is_err() {
            assert_eq!(row.network_bps(), None);
        } else if phase == "idle" {
            assert_eq!(network, Ok(Some([0, 0])));
            assert_eq!(row.network_bps(), Some(0));
        } else {
            let [rx, tx] = network.unwrap().unwrap();
            assert!(rx > 0 && tx > 0 && row.network_bps().unwrap() > 0);
        }
    }
}

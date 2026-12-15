use super::format::{self, Session, Target};
use crate::{
    collect::{Sampler, Store},
    config::Settings,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

fn directory(settings: &Settings) -> io::Result<PathBuf> {
    if !settings.output_dir.is_empty() {
        return Ok(settings.output_dir.clone().into());
    }
    #[cfg(windows)]
    let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os = "linux")]
    let root = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|p| p.join(".local/share")));
    Ok(root
        .ok_or_else(|| io::Error::other("Cannot locate data directory"))?
        .join("taskmgr-tui/recordings"))
}

fn create(settings: &Settings, output: Option<PathBuf>) -> io::Result<(PathBuf, File)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    if let Some(path) = output {
        return Ok((path.clone(), options.open(&path)?));
    }
    let dir = directory(settings)?;
    fs::create_dir_all(&dir)?;
    let t = time::OffsetDateTime::now_utc();
    let name = format!(
        "taskmgr-tui-{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    );
    for i in 0..1000 {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!("-{i}")
        };
        let path = dir.join(format!("{name}{suffix}.jsonl"));
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn write_line(file: &mut impl Write, line: serde_json::Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(&line)?;
    bytes.push(b'\n');
    file.write_all(&bytes)?;
    file.flush()
}

// Absolute slots keep formatting and disk latency out of the next deadline.
fn schedule(elapsed: Duration, interval: Duration, samples: u64) -> (Duration, u64) {
    let slots = (elapsed.as_millis() / interval.as_millis()) as u64;
    let next = Duration::from_millis((slots + 1).saturating_mul(interval.as_millis() as u64));
    (next, slots.saturating_sub(samples))
}
struct Writer {
    file: File,
    store: Arc<Store>,
    interval: Duration,
    duration: Option<Duration>,
    start: Instant,
    samples: Arc<AtomicU64>,
}
impl Writer {
    fn run(&mut self, target: Option<Target>, stop: Receiver<()>) -> io::Result<()> {
        let mut session = Session::new(&self.store.view(), target);
        write_line(&mut self.file, session.header(self.interval))?;
        let mut count = 0;
        let mut dropped = 0;
        let mut next = self.interval;
        loop {
            let deadline = self.duration.map_or(next, |d| d.min(next));
            let wait = deadline.saturating_sub(self.start.elapsed());
            if !matches!(stop.recv_timeout(wait), Err(RecvTimeoutError::Timeout)) {
                break;
            }
            if deadline < next {
                break;
            }
            let line = session.sample(&self.store.view(), count + 1);
            write_line(&mut self.file, line)?;
            count += 1;
            self.samples.store(count, Ordering::Relaxed);
            let elapsed = self.start.elapsed();
            (next, dropped) = schedule(
                self.duration.map_or(elapsed, |d| d.min(elapsed)),
                self.interval,
                count,
            );
            if self.duration.is_some_and(|d| elapsed >= d) {
                break;
            }
        }
        write_line(
            &mut self.file,
            format::footer(count, dropped, self.start.elapsed()),
        )
    }
}

pub struct Recorder {
    pub path: PathBuf,
    pub start: Instant,
    samples: Arc<AtomicU64>,
    stop: mpsc::Sender<()>,
    worker: Option<JoinHandle<io::Result<()>>>,
}
impl Recorder {
    pub fn start(
        sampler: &Sampler,
        settings: &Settings,
        mut target: Option<Target>,
        output: Option<PathBuf>,
        interval: Duration,
        duration: Option<Duration>,
    ) -> io::Result<Self> {
        let (path, file) = create(settings, output)
            .inspect_err(|error| tracing::error!(%error,"cannot create recording"))?;
        let (stop, rx) = mpsc::channel();
        let samples = Arc::new(AtomicU64::new(0));
        let start = Instant::now();
        let mut writer = Writer {
            file,
            store: sampler.store(),
            interval,
            duration,
            start,
            samples: samples.clone(),
        };
        let tracking = target.as_ref().map(|t| sampler.track(t.pid, t.instance));
        let dest = path.clone();
        let worker = thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                tracing::info!(path=?dest,?interval,"recording started");
                // Only the writer waits for the first targeted refresh. A slow
                // or inaccessible process may leave the optional path absent.
                if let (Some(t), Some((_, first))) = (&mut target, &tracking)
                    && t.needs_exe()
                {
                    t.fill_exe(
                        first
                            .recv_timeout(interval.min(Duration::from_millis(500)))
                            .ok()
                            .flatten(),
                    );
                }
                let result = writer.run(target, rx);
                drop(tracking);
                let samples = writer.samples.load(Ordering::Relaxed);
                match &result {
                    Ok(()) => tracing::info!(path=?dest,samples,"recording stopped"),
                    Err(error) => tracing::error!(path=?dest,samples,%error,"recording failed"),
                }
                result
            })?;
        Ok(Self {
            path,
            start,
            samples,
            stop,
            worker: Some(worker),
        })
    }
    pub fn samples(&self) -> u64 {
        self.samples.load(Ordering::Relaxed)
    }
    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(|w| w.is_finished())
    }
    pub fn stop(&mut self) -> io::Result<()> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        let _ = self.stop.send(());
        let deadline = Instant::now() + Duration::from_secs(2);
        while !worker.is_finished() {
            if Instant::now() >= deadline {
                tracing::error!(path=?self.path,"recording shutdown timed out");
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(Duration::from_millis(5));
        }
        worker
            .join()
            .map_err(|_| io::Error::other("recorder panicked"))?
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[test]
fn delayed_write_skips_one_slot_without_catching_up() {
    let interval = Duration::from_secs(1);
    assert_eq!(
        schedule(Duration::from_millis(2100), interval, 1),
        (Duration::from_secs(3), 1)
    );
    assert_eq!(
        schedule(Duration::from_millis(3030), interval, 2),
        (Duration::from_secs(4), 1)
    );
}

#[test]
fn flush_failure_is_reported() {
    struct FailedFlush;
    impl Write for FailedFlush {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::StorageFull.into())
        }
    }
    assert_eq!(
        write_line(
            &mut FailedFlush,
            format::footer(1, 0, Duration::from_secs(1))
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::StorageFull
    );
}

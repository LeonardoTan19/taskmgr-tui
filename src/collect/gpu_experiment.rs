//! Run this test alone so process CPU time isolates the GPU worker.
use super::*;
use crate::{config::Settings, record::Recorder};
use std::{fs, thread::sleep};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::Threading::{GetCurrentProcess, GetProcessTimes},
};

fn cpu() -> Duration {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the current process pseudo-handle is valid and outputs are distinct.
    assert_ne!(
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut start,
                &mut end,
                &mut kernel,
                &mut user,
            )
        },
        0
    );
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

#[test]
#[ignore = "requires a Windows GPU and an otherwise idle test process"]
fn gpu_idle_resume_recording() {
    let settings = Settings::load(None, false);
    let mut sampling = SamplingConfig {
        intervals: settings.intervals,
        background_multiplier: 2,
    };
    let secs = Duration::from_secs;
    sampling.intervals.gpus = Interval::Foreground(secs(1));
    let store = Arc::new(Store::default());
    let plan = Schedule {
        sampling,
        active: Domain::Processes,
        recording: false,
    };
    let gpu = Sampler::gpu_worker(plan, &store, 60).unwrap();
    let sampler = Sampler {
        requests: Default::default(),
        store: store.clone(),
        workers: vec![gpu],
    };
    let switch =
        |page, recording| sampler.configure(sampling, 60, page, recording, true, (None, false));
    let history = || store.frame_view().gpus.history;
    let measure = || {
        let n = history().len();
        let before = cpu();
        sleep(secs(12));
        let elapsed = cpu() - before;
        let count = history().len() - n;
        eprintln!("12s idle: cpu={elapsed:?}, samples={count}");
        count
    };
    assert_eq!(store.view().gpus.interval, secs(1));
    let mut periodic = sampling;
    periodic.intervals.gpus = Interval::Periodic(secs(1));
    sampler.configure(periodic, 60, Domain::Processes, false, false, (None, false));
    sleep(secs(3));
    assert!(measure() > 0);
    switch(Domain::Processes, false);
    sleep(secs(1));
    assert_eq!(measure(), 0);
    let previous = history().back().unwrap().0;
    let start = Instant::now();
    switch(Domain::Performance, false);
    let wait = |after| loop {
        let (t, data) = history().back().unwrap().clone();
        if t > after {
            let usage = data.selected(None).filter_map(|p| p.get()).reduce(f64::max);
            eprintln!("resume: {:?}, usage={usage:?}", t - start);
            return (t, usage);
        }
        assert!(start.elapsed() < secs(8));
        sleep(Duration::from_millis(10));
    };
    let (first, usage) = wait(previous);
    assert!(usage.is_none());
    let (_, usage) = wait(first);
    assert!(usage.is_some());
    switch(Domain::Processes, false);
    // Shorter than the normal four-interval continuity threshold.
    sleep(Duration::from_millis(1500));
    let path = std::env::temp_dir().join(format!("taskmgr-gpu-{}.jsonl", std::process::id()));
    let mut rec = Recorder::start(
        &sampler,
        &settings,
        None,
        Some(path.clone()),
        secs(1),
        Some(secs(6)),
    )
    .unwrap();
    for page in [
        Domain::Processes,
        Domain::System,
        Domain::Services,
        Domain::Performance,
        Domain::Processes,
    ] {
        switch(page, true);
        sleep(Duration::from_millis(1100));
    }
    sleep(secs(1));
    rec.stop().unwrap();
    sampler.stop();
    let raw = fs::read_to_string(&path).unwrap();
    fs::remove_file(path).unwrap();
    let lines: Vec<serde_json::Value> = raw
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines[0]["sampling_intervals_ms"]["gpus"], 1000);
    assert_eq!(lines.last().unwrap()["dropped"], 0);
    assert_eq!(lines.len(), 8);
    let first = lines[1]["gpus"]["items"].as_array().unwrap();
    assert!(!first.is_empty() && first.iter().all(|gpu| gpu["usage"].is_null()));
    assert!(lines[2..7].iter().any(|line| {
        line["gpus"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|gpu| gpu["usage"].is_number())
    }));
    let times: Vec<_> = lines[1..7]
        .iter()
        .map(|v| v["gpus"]["source_t"].as_u64().unwrap())
        .collect();
    eprintln!("GPU source times: {times:?}");
    assert!(times.windows(2).all(|pair| pair[0] < pair[1]));
}

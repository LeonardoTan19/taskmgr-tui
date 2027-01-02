//! Run this test alone so process CPU time isolates the GPU worker.
use super::*;
use crate::config::Settings;
use std::thread::sleep;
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
fn gpu_idle_resume() {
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
        history: HistoryDemand::default(),
    };
    let gpu = Sampler::gpu_worker(plan, &store, 60).unwrap();
    let sampler = Sampler {
        store: store.clone(),
        workers: vec![gpu],
        history: std::cell::Cell::new(HistoryDemand::default()),
    };
    let switch = |page| sampler.configure(sampling, 60, page, true, (None, false));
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
    sampler.configure(periodic, 60, Domain::Processes, false, (None, false));
    sleep(secs(3));
    assert!(measure() > 0);
    switch(Domain::Processes);
    sleep(secs(1));
    assert_eq!(measure(), 0);
    let previous = history().back().unwrap().0;
    let start = Instant::now();
    switch(Domain::Performance);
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
    sampler.stop();
}

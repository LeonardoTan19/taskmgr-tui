use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// A blocked OS read must not prevent the UI from restoring the terminal.
pub fn join_until(handle: JoinHandle<()>, deadline: Instant) {
    while !handle.is_finished() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        thread::sleep(remaining.min(Duration::from_millis(5)));
    }
    let _ = handle.join();
}

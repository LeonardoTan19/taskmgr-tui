use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(target_os = "linux")]
pub fn interrupt() -> io::Result<impl Fn() -> bool> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};

    let stop = std::sync::Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM, SIGHUP, SIGQUIT] {
        signal_hook::flag::register(signal, stop.clone())?;
    }
    Ok(move || stop.load(Ordering::Relaxed))
}
#[cfg(windows)]
pub fn interrupt() -> io::Result<impl Fn() -> bool> {
    use windows_sys::Win32::System::Console::{CTRL_C_EVENT, SetConsoleCtrlHandler};
    static STOP: AtomicBool = AtomicBool::new(false);
    unsafe extern "system" fn handler(event: u32) -> i32 {
        if event != CTRL_C_EVENT {
            return 0;
        }
        STOP.store(true, Ordering::Relaxed);
        1
    }
    // SAFETY: the callback has static lifetime and only touches an atomic.
    if unsafe { SetConsoleCtrlHandler(Some(handler), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(|| STOP.load(Ordering::Relaxed))
}

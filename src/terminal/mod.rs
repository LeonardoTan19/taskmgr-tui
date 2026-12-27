//! The application owns the panic hook. Only the UI thread changes terminal mode.
use std::{
    io::{self, IsTerminal, stdout},
    ops::{Deref, DerefMut},
    time::{Duration, Instant},
};

use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture},
    execute,
    terminal::{
        EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
        is_raw_mode_enabled,
    },
};
use ratatui::{DefaultTerminal, Terminal, backend::CrosstermBackend};

pub struct Session {
    // Drop the terminal first so ratatui restores its cursor on the alternate screen.
    terminal: DefaultTerminal,
    guard: Restore,
    interrupted: Box<dyn Fn() -> bool>,
}

struct Restore {
    disable_raw: bool,
    mouse: bool,
}

pub fn init(mouse: bool) -> io::Result<Session> {
    if !io::stdin().is_terminal() || !stdout().is_terminal() {
        return Err(io::Error::other("请在交互式终端中启动 taskmgr-tui"));
    }

    // Register before changing terminal modes so signals during setup are safe.
    let interrupted = Box::new(crate::sources::interrupt()?);
    let disable_raw = !is_raw_mode_enabled()?;
    if disable_raw {
        enable_raw_mode()?;
    }
    // Guard both fallible setup steps. ratatui::init would also install a
    // process-wide panic hook that restores the TUI on worker panics.
    let guard = Restore { disable_raw, mouse };
    execute!(stdout(), EnterAlternateScreen)?;
    if mouse {
        execute!(stdout(), EnableMouseCapture)?;
    }
    let terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
    Ok(Session {
        terminal,
        guard,
        interrupted,
    })
}

impl Session {
    pub(crate) fn interrupted(&self) -> bool {
        (self.interrupted)()
    }

    pub(crate) fn stop_mouse(&mut self) {
        self.guard.stop_mouse();
    }
}

impl Restore {
    fn stop_mouse(&mut self) {
        if !self.mouse {
            return;
        }
        if execute!(stdout(), DisableMouseCapture).is_ok() {
            self.mouse = false;
        }

        // Reports already in flight can otherwise reach the shell. Allow a
        // short quiet period, with a deadline even if input keeps arriving.
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(50)
            && matches!(event::poll(Duration::from_millis(10)), Ok(true))
        {
            if event::read().is_err() {
                break;
            }
        }
        // An edge-triggered poll can miss bytes left behind a full read buffer.
        #[cfg(target_os = "linux")]
        // SAFETY: stdin is the terminal checked in init, still in raw mode.
        unsafe {
            libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH);
        }
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        self.stop_mouse();
        let _ = execute!(stdout(), LeaveAlternateScreen);
        if self.disable_raw {
            let _ = disable_raw_mode();
        }
    }
}

impl Deref for Session {
    type Target = DefaultTerminal;
    fn deref(&self) -> &Self::Target {
        &self.terminal
    }
}

impl DerefMut for Session {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.terminal
    }
}

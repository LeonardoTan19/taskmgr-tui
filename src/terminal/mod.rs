//! The application owns the panic hook. Only the UI thread changes terminal mode.
use std::{
    io::{self, IsTerminal, stdout},
    ops::{Deref, DerefMut},
};

use crossterm::{
    event::{DisableMouseCapture, EnableMouseCapture},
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
    _guard: Restore,
}

struct Restore {
    disable_raw: bool,
    mouse: bool,
}

pub fn init(mouse: bool) -> io::Result<Session> {
    if !io::stdin().is_terminal() || !stdout().is_terminal() {
        return Err(io::Error::other("请在交互式终端中启动 taskmgr-tui"));
    }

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
        _guard: guard,
    })
}

impl Drop for Restore {
    fn drop(&mut self) {
        if self.mouse {
            let _ = execute!(stdout(), DisableMouseCapture);
        }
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

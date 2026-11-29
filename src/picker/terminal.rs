//! Taking over the terminal while the picker is open, and handing it to an
//! action that runs in it.

use std::io::{self, BufWriter, Write};

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use ratatui::backend::CrosstermBackend;
use ratatui::{Terminal, TerminalOptions, Viewport};

/// The picker's terminal. Drawing goes through a buffer and reaches the
/// terminal in one write per frame, when ratatui flushes at the end of it.
/// Written straight to stderr, every run of cells was a write of its own and
/// the screen could be seen filling in from the top.
pub(super) type Screen = Terminal<CrosstermBackend<BufWriter<io::Stderr>>>;

use super::Error;

/// The picker draws on stderr so stdout stays clean for the selected path.
/// Keep command output on a screen of its own, apart from the picker and the
/// shell history.
pub(super) struct ActionScreen;

impl ActionScreen {
    pub(super) fn enter() -> Result<Self, Error> {
        crossterm::execute!(io::stderr(), crossterm::terminal::EnterAlternateScreen)?;
        let screen = Self;
        crossterm::execute!(
            io::stderr(),
            crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
            crossterm::cursor::MoveTo(0, 0),
            crossterm::cursor::Show
        )?;
        Ok(screen)
    }
}

impl Drop for ActionScreen {
    fn drop(&mut self) {
        let _ = crossterm::execute!(io::stderr(), crossterm::terminal::LeaveAlternateScreen);
    }
}

pub(super) fn wait_for_return() -> Result<(), Error> {
    enable_raw_mode()?;
    let result = (|| -> Result<(), Error> {
        loop {
            if let Event::Key(key) = event::read()?
                && key.kind != KeyEventKind::Release
                && (matches!(key.code, KeyCode::Enter | KeyCode::Esc)
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL)))
            {
                return Ok(());
            }
        }
    })();
    let restored = disable_raw_mode();
    result?;
    restored?;
    Ok(())
}

/// Owns raw mode and the alternate screen, including error cleanup.
pub(super) struct TerminalGuard {
    terminal: Screen,
    mouse: bool,
    /// The console's output code page from before the picker set UTF-8.
    code_page: Option<u32>,
}

/// The console's output code page. On a console that is not UTF-8, std
/// converts what is written and hands it over at most 4 KB at a time, so a
/// frame would reach the terminal in pieces however it was buffered. The
/// shims switch to UTF-8 before starting the picker; one started directly,
/// as a launcher does, is in the system's code page instead.
#[cfg(windows)]
mod console {
    const UTF8: u32 = 65001;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleOutputCP() -> u32;
        fn SetConsoleOutputCP(code_page: u32) -> i32;
    }

    /// Switches the console to UTF-8, returning the code page to go back to.
    pub(super) fn use_utf8() -> Option<u32> {
        // SAFETY: both take and return plain integers.
        let old = unsafe { GetConsoleOutputCP() };
        if old == 0 || old == UTF8 {
            return None;
        }
        (unsafe { SetConsoleOutputCP(UTF8) } != 0).then_some(old)
    }

    pub(super) fn restore(code_page: u32) {
        // SAFETY: as above.
        unsafe { SetConsoleOutputCP(code_page) };
    }
}

#[cfg(not(windows))]
mod console {
    pub(super) fn use_utf8() -> Option<u32> {
        None
    }

    pub(super) fn restore(_: u32) {}
}

impl TerminalGuard {
    /// Takes the whole window on the terminal's alternate screen, as fzf does
    /// without --height, so the listing gets every row and the shell's screen
    /// comes back untouched on exit. Drawn inline over the shell's screen
    /// instead, the rows it scrolled away counted as the output of the `c`
    /// command, and a terminal that pins the command line of long output to
    /// its top edge, as the one in VS Code does, covered the tabs and prompt.
    pub(super) fn enter(mouse: bool) -> Result<Self, Error> {
        enable_raw_mode()?;
        let code_page = console::use_utf8();
        match Self::open() {
            Ok(terminal) => {
                let guard = Self {
                    terminal,
                    mouse,
                    code_page,
                };
                if mouse {
                    crossterm::execute!(io::stderr(), EnableMouseCapture)?;
                }
                Ok(guard)
            }
            Err(err) => {
                if let Some(code_page) = code_page {
                    console::restore(code_page);
                }
                let _ = disable_raw_mode();
                Err(err)
            }
        }
    }

    fn open() -> Result<Screen, Error> {
        crossterm::execute!(io::stderr(), crossterm::terminal::EnterAlternateScreen)?;
        let terminal = Terminal::with_options(
            CrosstermBackend::new(BufWriter::with_capacity(1 << 16, io::stderr())),
            TerminalOptions {
                viewport: Viewport::Fullscreen,
            },
        );
        match terminal {
            Ok(mut terminal) => {
                terminal.clear()?;
                terminal.backend_mut().flush()?;
                Ok(terminal)
            }
            Err(err) => {
                let _ =
                    crossterm::execute!(io::stderr(), crossterm::terminal::LeaveAlternateScreen);
                Err(err.into())
            }
        }
    }

    /// Clears the screen after the window changed size; the next draw takes
    /// the new size. Cells outside the old area would otherwise keep whatever
    /// the terminal put there.
    pub(super) fn reopen(&mut self) -> Result<(), Error> {
        self.terminal.clear()?;
        self.terminal.backend_mut().flush()?;
        Ok(())
    }

    /// Hands the terminal back to the shell's screen while `f` runs, as an
    /// action that runs in the terminal needs, and takes it again after.
    pub(super) fn suspended<T>(&mut self, f: impl FnOnce() -> T) -> Result<T, Error> {
        self.leave();
        let out = f();
        enable_raw_mode()?;
        self.code_page = console::use_utf8();
        self.terminal = Self::open()?;
        if self.mouse {
            crossterm::execute!(io::stderr(), EnableMouseCapture)?;
        }
        Ok(out)
    }

    /// Back to the shell's screen, with the prompt where the picker opened.
    fn leave(&mut self) {
        // What is still in the buffer belongs to the picker's screen, so it
        // has to reach the terminal before the screen is handed back.
        let _ = self.terminal.backend_mut().flush();
        if self.mouse {
            let _ = crossterm::execute!(io::stderr(), DisableMouseCapture);
        }
        let _ = crossterm::execute!(io::stderr(), crossterm::terminal::LeaveAlternateScreen);
        let _ = disable_raw_mode();
        let _ = io::stderr().flush();
        // After the last write in UTF-8, and before an action or the shell
        // writes in the code page it expects.
        if let Some(code_page) = self.code_page.take() {
            console::restore(code_page);
        }
    }
}

impl std::ops::Deref for TerminalGuard {
    type Target = Screen;
    fn deref(&self) -> &Self::Target {
        &self.terminal
    }
}

impl std::ops::DerefMut for TerminalGuard {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.terminal
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        self.leave();
    }
}

//! The loop the picker runs in: move the lists on, draw when something
//! changed, and act on the next key or click.

use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::terminal::{ActionScreen, TerminalGuard, wait_for_return};
use super::{Error, Outcome, Picker, mouse};
use crate::Mode;
use crate::scan::Entry;

/// How long the loop waits for input before moving the scans on again.
const POLL: Duration = Duration::from_millis(16);

impl Picker {
    pub(super) fn run_tui(&mut self) -> Result<Option<Entry>, Error> {
        let mut terminal = TerminalGuard::enter(self.config.mouse)?;
        // Redraw only when something actually changed. Drawing on every pass
        // kept a core busy for as long as the picker was open, with nothing
        // on screen moving.
        let mut dirty = true;
        loop {
            dirty |= self.tick();
            // Draw only once the input queue is empty. A burst of scroll
            // events then costs one redraw at the end instead of one per
            // notch, which is what made the picker stop answering during a
            // fast scroll through a large directory.
            if !event::poll(Duration::ZERO)? && dirty {
                // Only now, so a burst of input asks for one listing, for
                // where it ends. A quick folder is read by the time this
                // returns; a slow one is picked up by a later tick.
                self.refresh_preview();
                // The terminal shows the frame once it has all of it, rather
                // than painting it as it arrives.
                crossterm::queue!(
                    terminal.backend_mut(),
                    crossterm::terminal::BeginSynchronizedUpdate
                )?;
                terminal.draw(|frame| self.render(frame.area(), frame))?;
                crossterm::execute!(
                    terminal.backend_mut(),
                    crossterm::terminal::EndSynchronizedUpdate
                )?;
                dirty = false;
            }
            if !event::poll(POLL)? {
                continue;
            }
            // Anything the reader did can change what belongs on screen.
            dirty = true;
            let Some(key) = self.next_key(&mut terminal)? else {
                continue;
            };
            match self.handle_key(key) {
                Outcome::Continue => {}
                Outcome::Cancel => return Ok(None),
                Outcome::Accept => {
                    if let Some(entry) = self.accepted() {
                        return Ok(Some(entry));
                    }
                }
                Outcome::Execute(request) => {
                    let (action, target) = *request;
                    if self.execute(&mut terminal, action, target)? {
                        return Ok(None);
                    }
                }
            }
        }
    }

    /// Moves every list on screen on by one frame: the search, a list of
    /// places over it, the tree's search and the preview. Says whether anything shown
    /// may have changed.
    pub(super) fn tick(&mut self) -> bool {
        let mut changed = false;
        if self.mode != Mode::Browse {
            changed |= self.source().tick().redraw;
        }
        if let Some(mode) = self.places {
            changed |= self.source_for(mode).tick().redraw;
        }
        if self.in_tree() {
            changed |= self.tick_tree_search();
        }
        // A listing the preview's thread has finished since the last pass.
        changed |= self.preview.poll();
        changed | self.notice.expire()
    }

    /// The next key to act on. Clicks are handled here, except on the
    /// floating panels, whose clicks are turned into the key they stand for.
    fn next_key(&mut self, terminal: &mut TerminalGuard) -> Result<Option<KeyEvent>, Error> {
        let key = match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => key,
            Event::Mouse(mouse) => {
                // The panels read their own clicks, so the guard against
                // presses left over from the previous screen has to be
                // applied before handing the event to them as well.
                if mouse::is_press(&mouse) && self.clicks.blocked() {
                    return Ok(None);
                }
                let code = match (&mut self.menu, &mut self.keys) {
                    (Some(menu), _) if self.config.mouse => {
                        menu.handle_mouse(mouse).then_some(KeyCode::Enter)
                    }
                    (None, Some(keys)) if self.config.mouse => keys.handle_mouse(mouse),
                    _ => {
                        self.handle_mouse(mouse);
                        return Ok(None);
                    }
                };
                let Some(code) = code else {
                    return Ok(None);
                };
                // The panel is about to close under the pointer, so the rest
                // of a quick double tap must not reach whatever takes its place.
                self.clicks.block();
                KeyEvent::new(code, KeyModifiers::NONE)
            }
            Event::Resize(..) => {
                terminal.reopen()?;
                return Ok(None);
            }
            _ => return Ok(None),
        };
        Ok(Some(key))
    }

    /// What Enter hands to the shell, if there is anything to hand over.
    /// With nothing to hand over that is said, since otherwise Enter looks
    /// like a key the picker never saw.
    pub(super) fn accepted(&mut self) -> Option<Entry> {
        let entry = self.entry_to_accept();
        if entry.is_none() {
            self.notice.nudge("No match to cd to");
        }
        entry
    }

    fn entry_to_accept(&mut self) -> Option<Entry> {
        if let Some(mode) = self.places {
            return self.source_for(mode).selected_entry();
        }
        if self.mode != Mode::Browse {
            return self.source().selected_entry();
        }
        let target = if self.tree_view.shown {
            self.shown_tree().target()
        } else {
            self.browser().target()
        };
        // In the list of drives, with nothing matching the filter, there is
        // nowhere to go.
        (!target.as_os_str().is_empty()).then(|| Entry::absolute(target))
    }

    /// Runs an action from the menu, and says whether the run ends after it.
    fn execute(
        &mut self,
        terminal: &mut TerminalGuard,
        action: crate::actions::Action,
        target: PathBuf,
    ) -> Result<bool, Error> {
        let name = action.name().to_string();
        if action.run_mode() == crate::actions::RunMode::Terminal {
            let ran = terminal.suspended(|| -> Result<_, Error> {
                let _screen = ActionScreen::enter()?;
                eprintln!("\n{name}\nTarget: {}", target.display());
                let result = action.execute_terminal(&target);
                let message = match &result {
                    Ok(status) => format!("{name}: {status}"),
                    Err(error) => format!("{name}: {error}"),
                };
                eprintln!("\n{message}\nPress Enter or Esc to return to tadoru.");
                let ok = result.is_ok_and(|status| status.success());
                Ok((message, ok, wait_for_return()))
            })??;
            let (message, ok, pause) = ran;
            if ok {
                self.notice.info(message);
            } else {
                self.notice.problem(message);
            }
            pause?;
            // The action may have changed what is on disk.
            self.preview.clear();
            if let Some(browser) = &mut self.browser {
                browser.refresh();
            }
        } else {
            match action.execute_detached(&target) {
                Ok(Some(path)) => self
                    .notice
                    .info(format!("Temporary copy: {}", path.display())),
                Ok(None) => {
                    let done = if matches!(action, crate::actions::Action::Copy) {
                        "Copied"
                    } else {
                        "Started"
                    };
                    self.notice.info(format!("{done}: {name}"));
                }
                Err(error) => self.notice.problem(format!("{name}: {error}")),
            }
        }
        // What follows: the action's own say, else the run's.
        Ok(match action.then().unwrap_or(self.after_action) {
            crate::actions::Then::Stay => false,
            crate::actions::Then::Quit => true,
            crate::actions::Then::Cd => {
                // A file's folder, since the shell cds there.
                self.after_cd = Some(match target.parent() {
                    Some(dir) if !target.is_dir() => dir.to_path_buf(),
                    _ => target,
                });
                true
            }
        })
    }
}

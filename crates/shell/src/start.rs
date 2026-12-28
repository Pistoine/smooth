//! The Start menu of Windows, when it opens although the key is ours. The keyboard hook hears nothing while a program that
//! runs as administrator is in front, and some games see to it that nobody else hears their keys. But Windows tells
//! everybody which window comes to the front, its own Start too. So ours takes its place then.
use crate::app::{App, Tick};
use crate::state::What;
use crate::win;
use smooth_platform::{keys, taskbar, wins};
use std::time::{Duration, Instant};

/// Ours and theirs opened so close to each other that it was one press of the key.
const TOGETHER: Duration = Duration::from_millis(800);
/// Ours closed because theirs came, not for another reason some time ago.
const JUST_NOW: Duration = Duration::from_millis(500);
/// Theirs comes to the front before it can be seen.
const TRIES: u32 = 10;
/// It is gone after some 25 ms. If it stays much longer, let the user have it.
const LEAVES: Duration = Duration::from_millis(600);
/// Time for our shortcut to arrive before theirs closes.
const HEARD: Duration = Duration::from_millis(12);

/// A panel that has lost the keyboard to somebody else.
#[derive(Clone, Copy)]
struct Lost {
    at: Instant,
    /// How long it had been open.
    after: Duration,
    before: isize,
}
#[derive(Default)]
pub struct Theirs {
    /// The last window in front that was neither ours nor a part of Windows.
    front: isize,
    opened: Option<Instant>,
    lost: Option<Lost>,
    /// When the key closed ours.
    shut: Option<Instant>,
    tries: u32,
    /// Since when it is being closed, what to do after, and the window from before.
    leaving: Option<(Instant, Turn, Option<isize>)>,
    /// Explorer was told to close it.
    told: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Turn {
    /// Show ours instead.
    Open,
    /// Ours was open already, so the key was meant to close it.
    Close,
}
/// `open`: how long a panel of ours had been open when theirs came. `shut`: how long ago the key closed ours.
fn turn(open: Option<Duration>, shut: Option<Duration>) -> Turn {
    if shut.is_some_and(|t| t < JUST_NOW) || open.is_some_and(|t| t >= TOGETHER) {
        Turn::Close
    } else {
        Turn::Open
    }
}

impl Theirs {
    /// The same press may still open theirs, when the program that comes to the front keeps the rest of it from us.
    pub fn key_closed_ours(&mut self) {
        self.shut = Some(Instant::now());
    }
}

impl App {
    /// A panel has opened.
    pub fn panel_opened(&mut self) {
        self.theirs.opened = Some(Instant::now());
    }
    /// A panel is about to close because another window came to the front.
    pub fn panel_lost(&mut self) {
        let now = Instant::now();
        self.theirs.lost = Some(Lost { at: now, after: self.theirs.opened.map_or(Duration::ZERO, |t| now - t), before: self.before });
    }
    /// Another window came to the front.
    pub fn front_changed(&mut self) {
        self.theirs.tries = 0;
        self.replace_start();
    }
    /// If it is the Start menu of Windows, put ours in its place.
    pub fn replace_start(&mut self) {
        if let Some((since, turn, back)) = self.theirs.leaving {
            if wins::start_open() {
                // Only once: it would open again.
                if since.elapsed() >= HEARD && !std::mem::replace(&mut self.theirs.told, true) {
                    wins::close_start();
                }
                if since.elapsed() < LEAVES {
                    return self.later(Tick::Start, 15);
                }
                self.theirs.leaving = None;
                return keys::knocked();
            }
            self.theirs.leaving = None;
            self.take_turn(turn, back);
            return keys::knocked();
        }
        let h = wins::foreground();
        if h == 0 || self.screens.iter().any(|s| s.input == h) {
            return;
        }
        if !wins::start_host(h) {
            if !wins::shell_overlay(h) && !wins::is_taskbar(h) {
                self.theirs.front = h;
            }
            return;
        }
        if self.run.trial || self.run.hands_off || !self.st.cfg.general.win_key || self.theirs.tries >= TRIES {
            return;
        }
        self.theirs.tries += 1;
        if !wins::start_open() {
            // Either it is on its way, or it is the search, or it only holds the keyboard because nobody else wants it.
            return self.later(Tick::Start, 30);
        }
        // Explorer brings its taskbar along, even over a game.
        taskbar::cover();
        self.after(Tick::Cover, 300);

        let now = Instant::now();
        let lost = self.theirs.lost.take().filter(|l| now - l.at < JUST_NOW);
        let still = (self.panel().is_some() && !self.soft).then(|| (self.theirs.opened.map_or(Duration::ZERO, |t| now - t), self.before));
        let ours = still.or(lost.map(|l| (l.after, l.before)));
        // Theirs must not be what the keyboard goes back to, or it would open again.
        let back = [ours.map_or(0, |o| o.1), self.theirs.front].into_iter().find(|w| *w != 0 && wins::exists(*w) && !wins::start_host(*w));
        self.theirs.leaving = Some((now, turn(ours.map(|o| o.0), self.theirs.shut.take().map(|t| now - t)), back));
        self.theirs.told = false;
        // Theirs lets the key through, the program behind it may not. So this comes before it closes.
        keys::knock();
        self.later(Tick::Start, 15);
    }
    /// Without the keyboard ours must not stay in the place of theirs.
    pub fn check_start(&mut self) {
        let front = wins::foreground();
        if self.panel() == Some(&What::Start) && !self.soft && !self.screens.iter().any(|s| s.input == front) {
            self.close(false);
        }
    }
    /// Theirs is gone, and the keyboard can be had again.
    fn take_turn(&mut self, turn: Turn, back: Option<isize>) {
        match turn {
            Turn::Close => {
                self.close(false);
                // Should theirs come once more, that is still the same press.
                self.theirs.key_closed_ours();
                if let Some(w) = back.filter(|w| *w != wins::foreground()) {
                    wins::activate(w);
                }
            }
            Turn::Open => {
                if self.panel() != Some(&What::Start) {
                    self.open(What::Start, Some(self.here()), None);
                } else if let Some(w) = self.shown.panel.as_ref().and_then(|p| self.screen(p.monitor)).map(|s| s.input) {
                    win::focus(w);
                }
                self.before = back.unwrap_or(0);
                self.later(Tick::StartKeys, 500);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_opens_ours_and_closes_it_again() {
        assert_eq!(turn(None, None), Turn::Open);
        // Both came from one press: ours stays.
        assert_eq!(turn(Some(Duration::from_millis(60)), None), Turn::Open);
        assert_eq!(turn(Some(Duration::from_secs(3)), None), Turn::Close);
        // The key has just closed ours, and theirs came all the same.
        assert_eq!(turn(None, Some(Duration::from_millis(90))), Turn::Close);
        assert_eq!(turn(None, Some(Duration::from_secs(3))), Turn::Open);
    }
}

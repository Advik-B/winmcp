//! When an Esc press is the person taking back control, and when it belongs
//! to the app. Pure, so the timing rules have tests.

use std::time::{Duration, Instant};

/// A second press within this aborts.
pub const DOUBLE_TAP: Duration = Duration::from_millis(500);
/// Holding Esc this long aborts.
pub const HOLD: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Not ours: the app gets the key.
    Pass,
    /// Eat the key and pause.
    Pause,
    /// Eat the key and abort.
    Abort,
    /// Eat the key, nothing else.
    Swallow,
}

#[derive(Debug, Default)]
pub struct EscTracker {
    /// When the press that paused went down. Cleared by an abort.
    paused_at: Option<Instant>,
    /// Esc is down from a press we ate, so its repeats and key-up are ours.
    held: bool,
}

impl EscTracker {
    /// `controlled`: a window Claude works on is in front. `modifiers`:
    /// Ctrl, Alt or Win is down, which makes it someone else's shortcut.
    pub fn key_down(&mut self, now: Instant, controlled: bool, modifiers: bool) -> Verdict {
        if self.held {
            // a repeat: Windows sends key-downs while the key is held
            return match self.paused_at {
                Some(t) if now - t >= HOLD => self.abort(),
                _ => Verdict::Swallow,
            };
        }
        if modifiers {
            return Verdict::Pass;
        }
        if let Some(t) = self.paused_at
            && now - t <= DOUBLE_TAP
        {
            self.held = true;
            return self.abort();
        }
        if controlled {
            self.paused_at = Some(now);
            self.held = true;
            return Verdict::Pause;
        }
        Verdict::Pass
    }

    pub fn key_up(&mut self) -> Verdict {
        if std::mem::take(&mut self.held) {
            Verdict::Swallow
        } else {
            Verdict::Pass
        }
    }

    fn abort(&mut self) -> Verdict {
        self.paused_at = None;
        Verdict::Abort
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(base: Instant, n: u64) -> Instant {
        base + Duration::from_millis(n)
    }

    #[test]
    fn uncontrolled_passes() {
        let mut t = EscTracker::default();
        let now = Instant::now();
        assert_eq!(t.key_down(now, false, false), Verdict::Pass);
        assert_eq!(t.key_up(), Verdict::Pass);
    }

    #[test]
    fn modifiers_pass() {
        let mut t = EscTracker::default();
        assert_eq!(t.key_down(Instant::now(), true, true), Verdict::Pass);
        assert_eq!(t.key_up(), Verdict::Pass);
    }

    #[test]
    fn one_press_pauses_and_eats_its_key_up() {
        let mut t = EscTracker::default();
        let now = Instant::now();
        assert_eq!(t.key_down(now, true, false), Verdict::Pause);
        assert_eq!(t.key_up(), Verdict::Swallow);
        // much later the app is back in charge of Esc
        assert_eq!(t.key_down(ms(now, 2000), false, false), Verdict::Pass);
    }

    #[test]
    fn double_tap_aborts() {
        let mut t = EscTracker::default();
        let now = Instant::now();
        assert_eq!(t.key_down(now, true, false), Verdict::Pause);
        assert_eq!(t.key_up(), Verdict::Swallow);
        // paused now, so not controlled, but still within the double tap
        assert_eq!(t.key_down(ms(now, 300), false, false), Verdict::Abort);
        assert_eq!(t.key_up(), Verdict::Swallow);
        assert_eq!(t.key_down(ms(now, 400), false, false), Verdict::Pass);
    }

    #[test]
    fn slow_second_press_passes() {
        let mut t = EscTracker::default();
        let now = Instant::now();
        t.key_down(now, true, false);
        t.key_up();
        assert_eq!(t.key_down(ms(now, 800), false, false), Verdict::Pass);
    }

    #[test]
    fn hold_aborts_once() {
        let mut t = EscTracker::default();
        let now = Instant::now();
        assert_eq!(t.key_down(now, true, false), Verdict::Pause);
        assert_eq!(t.key_down(ms(now, 500), false, false), Verdict::Swallow);
        assert_eq!(t.key_down(ms(now, 1000), false, false), Verdict::Abort);
        assert_eq!(t.key_down(ms(now, 1100), false, false), Verdict::Swallow);
        assert_eq!(t.key_up(), Verdict::Swallow);
    }
}

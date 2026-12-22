//! Optional coordination with a real, user-held game PTT key. No synthesized
//! input, global hook, app injection or game-specific process access.
use std::time::{Duration, Instant};

const LEAD: Duration = Duration::from_millis(120);
const MAX_WAIT: Duration = Duration::from_secs(8);
#[derive(PartialEq, Eq, Debug)]
pub(crate) enum Decision {
    Wait,
    Deliver,
    Cancel(&'static str),
}
pub(crate) struct Gate {
    origin: isize,
    deadline: Instant,
    pressed: Option<Instant>,
    sending: bool,
}
impl Gate {
    pub(crate) fn new(origin: isize, now: Instant) -> Self {
        Self {
            origin,
            deadline: now + MAX_WAIT,
            pressed: None,
            sending: false,
        }
    }
    pub(crate) fn step(&mut self, now: Instant, window: isize, down: bool) -> Decision {
        if self.origin == 0 || self.origin != window {
            return Decision::Cancel("前台窗口已切换，已取消这句译音");
        }
        if self.sending {
            return if down {
                Decision::Wait
            } else {
                Decision::Cancel("游戏发言键已松开，已停止发送")
            };
        }
        if now >= self.deadline {
            return Decision::Cancel("没有等到游戏发言键，本句已取消");
        }
        if !down {
            self.pressed = None;
            return Decision::Wait;
        }
        if now.saturating_duration_since(*self.pressed.get_or_insert(now)) < LEAD {
            return Decision::Wait;
        }
        self.sending = true;
        Decision::Deliver
    }
}
pub(crate) fn key(value: &str) -> Option<i32> {
    match value {
        "off" => Some(0),
        "V" => Some(0x56),
        "C" => Some(0x43),
        "T" => Some(0x54),
        "K" => Some(0x4b),
        "CapsLock" => Some(0x14),
        "X" => Some(0x58),
        "B" => Some(0x42),
        _ => None,
    }
}
pub(crate) fn label(value: i32) -> &'static str {
    match value {
        0x56 => "V",
        0x43 => "C",
        0x54 => "T",
        0x4b => "K",
        0x14 => "CapsLock",
        0x58 => "X",
        0x42 => "B",
        _ => "off",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gate_rejects_short_taps_and_never_repeats() {
        let at = Instant::now();
        let mut g = Gate::new(4, at);
        assert_eq!(g.step(at, 4, true), Decision::Wait);
        assert_eq!(
            g.step(at + Duration::from_millis(85), 4, false),
            Decision::Wait
        );
        let t = at + Duration::from_secs(1);
        assert_eq!(g.step(t, 4, true), Decision::Wait);
        assert_eq!(g.step(t + LEAD, 4, true), Decision::Deliver);
        assert_eq!(g.step(t + LEAD + MAX_WAIT, 4, true), Decision::Wait);
        assert!(matches!(
            g.step(t + LEAD + MAX_WAIT, 4, false),
            Decision::Cancel(_)
        ));
    }
    #[test]
    fn other_window_and_late_key_cannot_receive_old_sentence() {
        let start = Instant::now();
        for (origin, current, age) in [
            (0, 0, Duration::ZERO),
            (2, 3, Duration::ZERO),
            (2, 2, MAX_WAIT),
        ] {
            assert!(matches!(
                Gate::new(origin, start).step(start + age, current, true),
                Decision::Cancel(_)
            ));
        }
        for k in ["V", "C", "T", "K", "CapsLock", "X", "B", "off"] {
            assert_eq!(label(key(k).unwrap()), k);
        }
        assert!(key("M4").is_none() && key("0x12").is_none());
    }
}

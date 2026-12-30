//! Idle shutdown after losing external power. Times are monotonic milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Timeout {
    Off = 0,
    Seconds10 = 10,
    #[default]
    Seconds30 = 30,
    Minute = 60,
    Minutes3 = 180,
}

impl Timeout {
    pub fn from_seconds(seconds: u8) -> Option<Self> {
        use Timeout::*;
        [Off, Seconds10, Seconds30, Minute, Minutes3]
            .into_iter()
            .find(|t| *t as u8 == seconds)
    }

    pub fn next(self) -> Self {
        use Timeout::*;
        match self {
            Off => Seconds10,
            Seconds10 => Seconds30,
            Seconds30 => Minute,
            Minute => Minutes3,
            Minutes3 => Off,
        }
    }

    pub fn label(self) -> &'static str {
        use Timeout::*;
        match self {
            Off => "Off",
            Seconds10 => "10s",
            Seconds30 => "30s",
            Minute => "1m",
            Minutes3 => "3m",
        }
    }
}

#[derive(Default)]
pub struct IdleTimer {
    seen_power: bool,
    idle_since: Option<u64>,
}

impl IdleTimer {
    pub fn reset(&mut self) {
        self.idle_since = None;
    }

    pub fn poll(&mut self, now: u64, power: Option<bool>, timeout: Timeout) -> bool {
        self.seen_power |= power == Some(true);
        if !self.seen_power || power != Some(false) || timeout == Timeout::Off {
            self.reset();
            return false;
        }
        now - *self.idle_since.get_or_insert(now) >= timeout as u64 * 1000
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_cycle() {
        let mut t = Timeout::Off;
        for seconds in [10, 30, 60, 180, 0] {
            t = t.next();
            assert_eq!(Timeout::from_seconds(seconds), Some(t));
        }
        assert_eq!(Timeout::from_seconds(1), None);
        assert_eq!(Timeout::default() as u8, 30);
    }

    #[test]
    fn requires_disconnect_then_continuous_idle() {
        let mut timer = IdleTimer::default();
        let off = Some(false);
        let on = Some(true);
        let t = Timeout::default();
        assert!(!timer.poll(0, off, t));
        assert!(!timer.poll(40000, off, t));
        assert!(!timer.poll(41000, on, t));
        assert!(!timer.poll(42000, off, t));
        timer.reset(); // touch or storage activity
        assert!(!timer.poll(72000, off, t));
        assert!(!timer.poll(102000, on, t));
        assert!(!timer.poll(103000, off, t));
        assert!(!timer.poll(133000, None, t));
        assert!(!timer.poll(134000, off, t));
        assert!(!timer.poll(164000, off, Timeout::Off));
        assert!(!timer.poll(165000, off, t));
        assert!(!timer.poll(194999, off, t));
        assert!(timer.poll(195000, off, t));
    }
}

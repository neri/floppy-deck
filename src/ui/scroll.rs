use super::{Action, Targets};

pub const VISIBLE_ROWS: usize = 4;
pub const ROW_HEIGHT: i32 = 48;
pub const VIEW_HEIGHT: i32 = ROW_HEIGHT * VISIBLE_ROWS as i32;

#[derive(Default)]
pub struct FileScroll {
    pub pixels: i32,
    glide: Option<Glide>,
}

struct Glide {
    start: i32,
    end: i32,
    since: u64,
}

impl FileScroll {
    pub(super) fn limit(len: usize) -> i32 {
        len.saturating_sub(VISIBLE_ROWS) as i32 * ROW_HEIGHT
    }

    pub fn reveal(index: usize, len: usize) -> Self {
        Self {
            pixels: (index as i32 * ROW_HEIGHT).min(Self::limit(len)),
            glide: None,
        }
    }

    pub fn moving(&self) -> bool {
        self.glide.is_some()
    }

    pub fn apply(&mut self, action: Action, len: usize, now: u64) {
        let limit = Self::limit(len);
        let delta = match action {
            Action::Drag(dy) => {
                self.glide = None;
                self.pixels = (self.pixels + dy).clamp(0, limit);
                return;
            }
            Action::Settle(extra) => extra,
            _ => return,
        };
        let end =
            ((self.pixels + delta).clamp(0, limit) + ROW_HEIGHT / 2) / ROW_HEIGHT * ROW_HEIGHT;
        self.glide = (end != self.pixels).then_some(Glide {
            start: self.pixels,
            end,
            since: now,
        });
    }

    // Quadratic ease-out based on elapsed time, independent of USB load.
    pub fn advance(&mut self, now: u64) {
        let Some(g) = &self.glide else { return };
        let duration = (100 + (g.end - g.start).abs()).min(300);
        let left = duration - (now - g.since).min(duration as u64) as i32;
        self.pixels = g.end + (g.start - g.end) * left * left / (duration * duration);
        if self.pixels == g.end {
            self.glide = None;
        }
    }
}

pub struct FileTouch {
    x: u16,
    y: u16,
    last_y: u16,
    last_ms: u64,
    velocity: i32,
    dragging: bool,
    tap: Option<Action>,
}

impl FileTouch {
    pub(super) fn new(x: u16, y: u16, tap: Option<Action>, now: u64) -> Self {
        Self {
            x,
            y,
            last_y: y,
            last_ms: now,
            velocity: 0,
            dragging: false,
            tap,
        }
    }

    pub fn update(&mut self, targets: &Targets, x: u16, y: u16, now: u64) -> Option<Action> {
        let dx = self.x.abs_diff(x);
        let dy = self.y.abs_diff(y);
        if dx.max(dy) > 7 || targets.hit(x, y) != self.tap {
            self.tap = None;
        }
        if !self.dragging && (dy <= 7 || dy <= dx) {
            return None;
        }
        let delta = i32::from(self.last_y) - i32::from(y);
        if delta == 0 {
            return None;
        }
        let elapsed = (now - self.last_ms).clamp(10, 500) as i32;
        let speed = delta * 1000 / elapsed;
        self.velocity = if self.dragging && elapsed < 90 {
            (self.velocity + speed) / 2
        } else {
            speed
        };
        self.dragging = true;
        self.last_y = y;
        self.last_ms = now;
        Some(Action::Drag(delta))
    }

    pub fn release(self, targets: &Targets, now: u64) -> Option<Action> {
        if let Some(tap) = self.tap {
            return (targets.hit(self.x, self.y) == Some(tap)).then_some(tap);
        }
        // Project a short flick, but stop on the nearest row after a pause.
        let extra = if now - self.last_ms < 110 && self.velocity.abs() > 160 {
            (self.velocity / 9).clamp(-2 * VIEW_HEIGHT, 2 * VIEW_HEIGHT)
        } else {
            0
        };
        Some(Action::Settle(extra))
    }
}

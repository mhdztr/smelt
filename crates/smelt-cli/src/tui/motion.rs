//! Reduced-motion gate, blink/glance timers, and animated molten flow frames.

use std::time::{Duration, Instant};

use crate::tui::art::CrucibleMood;

/// Respect `SMELT_REDUCE_MOTION=1` for instant, calm rendering.
pub fn reduce_motion_enabled() -> bool {
    std::env::var("SMELT_REDUCE_MOTION")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Pure tick state driving steam drift, occasional blink, and glance revert.
#[derive(Debug, Clone)]
pub struct CrucibleMotion {
    pub reduce_motion: bool,
    pub tick: usize,
    glance_until: Option<Instant>,
}

impl Default for CrucibleMotion {
    fn default() -> Self {
        Self::new(reduce_motion_enabled())
    }
}

impl CrucibleMotion {
    pub fn new(reduce_motion: bool) -> Self {
        Self {
            reduce_motion,
            tick: 0,
            glance_until: None,
        }
    }

    pub fn advance(&mut self) {
        if !self.reduce_motion {
            self.tick = self.tick.wrapping_add(1);
        }
    }

    /// Briefly glance right toward the newly picked target format.
    pub fn trigger_glance(&mut self) {
        if !self.reduce_motion {
            self.glance_until = Some(Instant::now() + Duration::from_millis(650));
        }
    }

    pub fn is_glancing(&self) -> bool {
        self.glance_until
            .is_some_and(|until| Instant::now() < until)
    }

    pub fn idle_mood(&self, has_batch: bool) -> CrucibleMood {
        if self.is_glancing() {
            return CrucibleMood::GlanceRight;
        }
        if has_batch {
            return CrucibleMood::BatchReady;
        }
        // Subtle blink once every ~32 frames (~4 seconds at 8 fps).
        if !self.reduce_motion && (self.tick % 32 == 30 || self.tick % 32 == 31) {
            CrucibleMood::Blink
        } else {
            CrucibleMood::Idle
        }
    }

    pub fn flow_arrow(&self, unicode: bool) -> &'static str {
        if unicode {
            const FRAMES: [&str; 4] = ["▓▓▓▶", "▒▓▓▶", "░▒▓▶", "▓░▒▶"];
            FRAMES[self.tick % FRAMES.len()]
        } else {
            const FRAMES: [&str; 4] = ["===>>", ">==>", "=>=>", "==>="];
            FRAMES[self.tick % FRAMES.len()]
        }
    }
}

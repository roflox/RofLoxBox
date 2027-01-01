//! How evenly the window is drawn, for the diagnostics line (F12).

use std::collections::VecDeque;
use std::time::Instant;

/// Frames looked back on.
const FRAMES: usize = 240;

#[derive(Default)]
pub struct FrameTimes {
    last: Option<Instant>,
    /// Milliseconds from the frame before, and spent on making it.
    frames: VecDeque<(f32, f32)>,
}

impl FrameTimes {
    /// A frame starts; making the last one took `spent` seconds.
    pub fn frame(&mut self, spent: Option<f32>) {
        let now = Instant::now();
        if let Some(last) = self.last.replace(now) {
            let gap = (now - last).as_secs_f32() * 1000.0;
            self.frames.push_back((gap, spent.unwrap_or(0.0) * 1000.0));
            if self.frames.len() > FRAMES {
                self.frames.pop_front();
            }
        }
    }

    pub fn summary(&self) -> String {
        let count = self.frames.len().max(1) as f32;
        let sum = |of: fn(&(f32, f32)) -> f32| self.frames.iter().map(of).sum::<f32>();
        let worst = |of: fn(&(f32, f32)) -> f32| self.frames.iter().map(of).fold(0.0, f32::max);
        let gap = (sum(|f| f.0) / count).max(0.001);
        format!(
            "{:.0} fps, longest wait {:.1} ms | drawing takes {:.1} ms, at worst {:.1} ms",
            1000.0 / gap,
            worst(|f| f.0),
            sum(|f| f.1) / count,
            worst(|f| f.1)
        )
    }
}

//! Where the screen shows a playing record. The audio thread tells where it
//! is once a buffer, and the buffers come unevenly (on Windows often in
//! bunches): drawn straight from that, a waveform stops and leaps. So the
//! shown position runs on by itself from frame to frame, at the record's
//! speed, and is only led gently towards what the audio thread says.

/// Further off than this (seconds), it is a jump: shown at once.
const JUMP: f64 = 0.04;
/// How long it takes to follow (seconds) while the speed is steady, and
/// while it changes (scratched, bent): then what the hand does comes first.
const STEADY: f64 = 0.25;
const CHANGING: f64 = 0.02;
/// Speeds this close are the same.
const SAME_SPEED: f64 = 0.02;
/// After a frame this long (seconds) it starts anew.
const LONG_FRAME: f64 = 0.25;

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ShownPosition {
    /// Seconds into the track.
    pub at: f64,
    speed: f64,
}

impl ShownPosition {
    /// The next frame, `elapsed` seconds after the last: the record is
    /// thought to be at `estimate`, moving at `speed`.
    pub fn step(&mut self, estimate: f64, speed: f64, elapsed: f64) {
        let on = self.at + speed * elapsed;
        let off = estimate - on;
        if speed == 0.0 || elapsed > LONG_FRAME || off.abs() > JUMP * speed.abs().max(1.0) {
            self.at = estimate;
        } else {
            let steady = (speed - self.speed).abs() < SAME_SPEED;
            let time = if steady { STEADY } else { CHANGING };
            self.at = on + off * (1.0 - (-elapsed / time).exp());
        }
        self.speed = speed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Buffers of 10 ms arriving up to 15 ms late, in bunches: from frame to
    /// frame the record moves evenly, and stays where it really is.
    #[test]
    fn moves_evenly_with_uneven_buffers() {
        let (buffer, frame) = (0.010, 1.0 / 60.0);
        let late = |n: usize| [0.0, 0.015, 0.005, 0.012, 0.002, 0.009][n % 6];
        // The estimate at `now`, from the last buffer to have arrived.
        let estimate = |now: f64| {
            let last = (0..=(now / buffer) as usize).rev().find(|&n| n as f64 * buffer + late(n) <= now);
            last.map_or(0.0, |n| n as f64 * buffer + (now - (n as f64 * buffer + late(n))))
        };
        let mut shown = ShownPosition::default();
        let (mut raw_worst, mut worst) = (0.0f64, 0.0f64);
        for f in 1..600 {
            let (before, now) = (shown.at, f64::from(f) * frame);
            shown.step(estimate(now), 1.0, frame);
            if f > 120 {
                raw_worst = raw_worst.max((estimate(now) - estimate(now - frame) - frame).abs());
                worst = worst.max((shown.at - before - frame).abs());
                assert!((shown.at - now).abs() < 0.015, "{} at {now}", shown.at);
            }
        }
        assert!(raw_worst > 0.008, "the buffers are uneven: {raw_worst}");
        assert!(worst < 0.001, "{worst}");
    }

    #[test]
    fn jumps_and_stops_show_at_once() {
        let mut shown = ShownPosition::default();
        shown.step(60.0, 1.0, 0.016);
        assert_eq!(shown.at, 60.0);
        // Stopped, or held.
        shown.step(60.01, 0.0, 0.016);
        assert_eq!(shown.at, 60.01);
        // Scratched back: there within a few frames.
        for f in 1..=6 {
            shown.step(60.01 - 2.0 * 0.016 * f64::from(f), -2.0, 0.016);
        }
        assert!((shown.at - (60.01 - 0.192)).abs() < 0.002, "{}", shown.at);
    }
}

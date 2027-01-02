//! The opening of a HyperGlass icon under the pointer (`glass_icon::Opening`): when it moves, and how far it is.
//!
//! One picture costs 10 to 100 ms to draw, far more than a frame of the screen has. So the opening is drawn once as [`STEPS`] pictures
//! on workers, for the icon under the pointer only, and a spring runs through them. It starts with the first picture that is ready and
//! never runs ahead of the drawing; on the way back the same pictures are used again. At rest nothing is drawn.

use std::time::Instant;

/// How many pictures an opening has, without the one at rest.
pub const STEPS: usize = 12;
/// The spring's angular frequency (rad/s): nine tenths of the way in about a quarter of a second. It has no overshoot.
const OMEGA: f32 = 16.0;
/// A step longer than this is cut, so that an icon that was out of sight goes on from where it was.
const MAX_STEP: f32 = 0.05;
/// This close to its end (in parts of the way) and this slow it stands still.
const REST: f32 = 0.01;

/// Where one icon is between shut (0) and open (1).
#[derive(Default)]
pub struct Motion {
    at: f32,
    speed: f32,
    pub open: bool,
    last: Option<Instant>,
}

impl Motion {
    pub fn new(open: bool) -> Motion {
        Motion { open, ..Motion::default() }
    }

    /// Moves on to `now` with the first `ready` pictures drawn, and says which picture to show (0: the one at rest) and whether it
    /// goes on moving.
    pub fn step(&mut self, ready: usize, now: Instant) -> (usize, bool) {
        let end = if self.open { ready.min(STEPS) as f32 / STEPS as f32 } else { 0.0 };
        // (the first frame after a rest has no time behind it)
        let dt = self.last.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32().min(MAX_STEP));
        // the exact solution of a critically damped spring: right for any step, and the speed carries over when it turns round
        let (off, decay) = (self.at - end, (-OMEGA * dt).exp());
        let pull = self.speed + OMEGA * off;
        self.at = end + (off + pull * dt) * decay;
        self.speed = (self.speed - OMEGA * pull * dt) * decay;
        let moving = (self.at - end).abs() > REST || self.speed.abs() > REST * OMEGA;
        if !moving {
            (self.at, self.speed) = (end, 0.0);
        }
        self.last = moving.then_some(now);
        (((self.at * STEPS as f32).round().max(0.0) as usize).min(ready), moving)
    }

    #[cfg(test)]
    fn shut(&self) -> bool {
        !self.open && self.at == 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::{Motion, STEPS};
    use std::time::{Duration, Instant};

    /// Runs at 60 Hz until it stands still: the pictures shown.
    fn run(m: &mut Motion, ready: usize, now: &mut Instant) -> Vec<usize> {
        let mut shown = Vec::new();
        for _ in 0..200 {
            let (picture, moving) = m.step(ready, *now);
            shown.push(picture);
            if !moving {
                return shown;
            }
            *now += Duration::from_micros(16_667);
        }
        panic!("it never came to rest: {shown:?}");
    }

    #[test]
    fn it_opens_and_shuts_within_half_a_second_and_rests() {
        let (mut m, mut now) = (Motion { open: true, ..Default::default() }, Instant::now());
        let opening = run(&mut m, STEPS, &mut now);
        assert_eq!((opening[0], *opening.last().unwrap()), (0, STEPS));
        assert!(opening.is_sorted() && opening.len() <= 32, "{opening:?}");
        m.open = false;
        let shutting = run(&mut m, STEPS, &mut now);
        assert!(shutting.iter().rev().is_sorted() && m.shut(), "{shutting:?}");
    }

    #[test]
    fn it_waits_for_the_pictures_and_turns_round_on_the_way() {
        let (mut m, mut now) = (Motion { open: true, ..Default::default() }, Instant::now());
        assert_eq!(run(&mut m, 0, &mut now), [0]);
        assert_eq!(*run(&mut m, 3, &mut now).last().unwrap(), 3);
        for _ in 0..4 {
            now += Duration::from_micros(16_667);
            m.step(STEPS, now);
        }
        m.open = false;
        // (it was on its way up: it slows down, turns and never jumps)
        let back = run(&mut m, STEPS, &mut now);
        assert!(back.windows(2).all(|w| w[0].abs_diff(w[1]) <= 3) && m.shut(), "{back:?}");
        // a long time out of sight is no jump either
        m.open = true;
        m.step(STEPS, now);
        now += Duration::from_secs(9);
        assert!(m.step(STEPS, now).0 < STEPS);
    }
}

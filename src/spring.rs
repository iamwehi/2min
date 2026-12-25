//! A critically damped spring: quick, never overshoots, and keeps its speed when the target moves.
use std::time::Instant;

use iced::Color;

/// Higher is faster. At 26 most of the way takes about 150 ms.
const STIFFNESS: f32 = 26.0;

#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    velocity: f32,
    last: Option<Instant>,
}

impl Spring {
    pub fn new(value: f32) -> Self {
        Self { value, target: value, velocity: 0.0, last: None }
    }

    pub fn moving(&self) -> bool {
        self.value != self.target
    }

    pub fn snap(&mut self) {
        *self = Self::new(self.target);
    }

    pub fn tick(&mut self, now: Instant) {
        // The first frame after a rest, or after a stall, counts as one ordinary frame.
        let elapsed = self.last.map_or(1.0 / 60.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.step(elapsed.min(1.0 / 30.0));
        self.last = self.moving().then_some(now);
    }

    fn step(&mut self, dt: f32) {
        let offset = self.value - self.target;
        let push = (self.velocity + STIFFNESS * offset) * dt;
        let decay = (-STIFFNESS * dt).exp();
        self.value = self.target + (offset + push) * decay;
        self.velocity = (self.velocity - STIFFNESS * push) * decay;
        if (self.value - self.target).abs() < 0.3 && self.velocity.abs() < 20.0 {
            self.snap();
        }
    }
}

/// A color that fades to a new one. None is no color at all.
#[derive(Debug, Clone, Copy)]
pub struct Fade {
    from: Color,
    to: Color,
    /// From 0 to 100, a range that suits the resting threshold of the spring.
    progress: Spring,
}

impl Fade {
    pub fn new() -> Self {
        Self { from: Color::TRANSPARENT, to: Color::TRANSPARENT, progress: Spring::new(100.0) }
    }

    pub fn target(&mut self, color: Option<Color>) {
        let to = color.unwrap_or(Color { a: 0.0, ..self.to });
        if to == self.to {
            return;
        }
        // Coming from nothing, only the opacity changes, not the hue.
        self.from = self.value().unwrap_or(Color { a: 0.0, ..to });
        self.to = to;
        self.progress = Spring::new(0.0);
        self.progress.target = 100.0;
    }

    pub fn value(&self) -> Option<Color> {
        let t = self.progress.value / 100.0;
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let (a, b) = (self.from, self.to);
        let color = Color { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: mix(a.a, b.a) };
        (color.a > 0.0).then_some(color)
    }

    pub fn moving(&self) -> bool {
        self.progress.moving()
    }

    pub fn snap(&mut self) {
        self.progress.snap();
    }

    pub fn tick(&mut self, now: Instant) {
        self.progress.tick(now);
    }
}

#[cfg(test)]
mod tests {
    use iced::Color;

    use super::{Fade, Spring};

    #[test]
    fn fades_in_from_nothing_and_back() {
        let violet = Color::from_rgba8(90, 43, 214, 0.4);
        let mut fade = Fade::new();
        assert_eq!(fade.value(), None);
        fade.target(Some(violet));
        fade.progress.step(1.0 / 60.0);
        let early = fade.value().unwrap();
        assert!(early.a > 0.0 && early.a < violet.a && (early.b - violet.b).abs() < 1e-5);
        fade.target(None);
        assert_eq!(fade.value().unwrap().a, early.a, "turning back does not jump");
        fade.snap();
        assert_eq!(fade.value(), None);
    }

    fn run(spring: &mut Spring, dt: f32, seconds: f32) -> Vec<f32> {
        let mut values = Vec::new();
        for _ in 0..(seconds / dt).round() as usize {
            spring.step(dt);
            values.push(spring.value);
        }
        values
    }

    #[test]
    fn settles_without_overshoot() {
        let mut spring = Spring::new(95.0);
        spring.target = 430.0;
        let values = run(&mut spring, 1.0 / 120.0, 0.5);
        assert!(values.is_sorted() && values.iter().all(|v| *v <= 430.0), "{values:?}");
        assert!(!spring.moving());
    }

    #[test]
    fn looks_the_same_at_any_refresh_rate() {
        let at = |dt| {
            let mut spring = Spring::new(0.0);
            spring.target = 300.0;
            *run(&mut spring, dt, 0.1).last().unwrap()
        };
        assert!((at(1.0 / 60.0) - at(1.0 / 120.0)).abs() < 1.0);
    }

    #[test]
    fn a_new_target_does_not_jolt() {
        let mut spring = Spring::new(95.0);
        spring.target = 430.0;
        let first = run(&mut spring, 1.0 / 120.0, 0.05);
        let speed = first[5] - first[4];
        spring.target = 500.0;
        let next = run(&mut spring, 1.0 / 120.0, 1.0 / 120.0)[0] - first[5];
        assert!(next > 0.0 && (next - speed).abs() < 4.0, "{speed} then {next}");
    }
}

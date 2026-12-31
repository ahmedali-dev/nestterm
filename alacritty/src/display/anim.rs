//! Short eased transitions. Nothing here runs on its own: the window asks for
//! another frame only while [`Animator::running`] says so, so an idle terminal
//! draws nothing.

use std::time::{Duration, Instant};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Speed {
    Off,
    Fast,
    #[default]
    Normal,
    Slow,
}

impl Speed {
    pub const NAMES: [&'static str; 4] = ["off", "fast", "normal", "slow"];

    pub fn parse(name: &str) -> Option<Self> {
        let at = Self::NAMES.iter().position(|&n| n == name)?;
        Some([Self::Off, Self::Fast, Self::Normal, Self::Slow][at])
    }

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    fn scale(self) -> f32 {
        match self {
            Self::Off => 0.,
            Self::Fast => 0.6,
            Self::Normal => 1.,
            Self::Slow => 1.5,
        }
    }
}

/// What can be in motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// The tab bar coming or going.
    Bar,
    /// The highlight moving between tabs.
    Tab,
    /// A list opening.
    Menu,
    /// A settings page coming in.
    Page,
    /// The caret on its way; it follows its target rather than a set course.
    Caret,
    /// A command's output settling when it finishes.
    Block,
    /// The greeting of an empty tab being written.
    Welcome,
    /// The highlight moving between the entries of a menu.
    Pick,
    /// A menu fading away.
    MenuOut,
    /// The input growing or shrinking by a line.
    Grow,
    /// Output rising into place.
    Rise,
    /// One theme becoming another.
    Theme,
    /// The input lighting up as the window is focused.
    Focus,
    /// Letters appearing as they are typed.
    Type,
    /// The grey suggestion appearing.
    Ghost,
    /// The menu growing or shrinking with its list.
    Fit,
}

impl Motion {
    const COUNT: usize = 16;

    /// Length at normal speed.
    fn millis(self) -> f32 {
        match self {
            Self::Bar => 200.,
            Self::Tab => 160.,
            Self::Menu => 110.,
            Self::Page => 150.,
            // Long enough for the caret to settle, see `chase`.
            Self::Caret => 130.,
            Self::Block => 200.,
            Self::Welcome => 200.,
            Self::Pick => 90.,
            Self::MenuOut => 80.,
            Self::Grow => 110.,
            Self::Rise => 140.,
            Self::Theme => 180.,
            Self::Focus => 120.,
            Self::Type => 100.,
            Self::Ghost => 120.,
            Self::Fit => 90.,
        }
    }
}

#[derive(Debug)]
pub struct Animator {
    pub speed: Speed,
    /// The time of the frame being drawn, so one frame is consistent.
    now: Instant,
    started: [Option<(Instant, Duration)>; Motion::COUNT],
}

impl Animator {
    pub fn new(speed: Speed) -> Self {
        Self { speed, now: Instant::now(), started: [None; Motion::COUNT] }
    }

    /// Call once before drawing a frame.
    pub fn tick(&mut self, now: Instant) {
        self.now = now;
        for slot in &mut self.started {
            if slot.is_some_and(|(start, length)| now >= start + length) {
                *slot = None;
            }
        }
    }

    pub fn start(&mut self, motion: Motion) {
        let millis = motion.millis() * self.speed.scale();
        self.started[motion as usize] = (millis > 0.)
            .then(|| (Instant::now(), Duration::from_secs_f32(millis / 1000.)));
    }

    /// How far along `motion` is, from 0 to 1. A finished or idle one is 1.
    fn linear(&self, motion: Motion) -> f32 {
        let Some((start, length)) = self.started[motion as usize] else { return 1. };
        (self.now.saturating_duration_since(start).as_secs_f32() / length.as_secs_f32()).min(1.)
    }

    /// The time of the frame being drawn.
    pub fn now(&self) -> Instant {
        self.now
    }

    /// Progress of one of several things which move alike but began apart.
    pub fn since(&self, start: Instant, motion: Motion) -> f32 {
        let length = motion.millis() * self.speed.scale() / 1000.;
        if length <= 0. {
            return 1.;
        }
        let t = self.now.saturating_duration_since(start).as_secs_f32() / length;
        1. - (1. - t.min(1.)).powi(3)
    }

    /// Where something is after `passed`, following a target which may move
    /// again at any time. It never starts over, so quick steps join into one
    /// smooth movement.
    pub fn chase(&self, at: f32, target: f32, passed: Duration) -> f32 {
        // It covers most of the way in this time.
        let lag = 0.018 * self.speed.scale();
        if lag <= 0. || (target - at).abs() < 0.4 {
            return target;
        }
        // The first frame after a rest counts as one frame, not as the rest.
        let passed = passed.as_secs_f32().clamp(0.004, 0.02);
        target + (at - target) * (-passed / lag).exp()
    }

    /// The same, easing out: quick to start and gentle to arrive.
    pub fn progress(&self, motion: Motion) -> f32 {
        1. - (1. - self.linear(motion)).powi(3)
    }

    /// Whether another frame is needed.
    pub fn running(&self) -> bool {
        self.started.iter().flatten().any(|&(start, length)| self.now < start + length)
    }
}

pub fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_runs_then_rests() {
        let mut anim = Animator::new(Speed::Normal);
        assert!(!anim.running());
        assert_eq!(anim.progress(Motion::Bar), 1.);
        anim.start(Motion::Bar);
        anim.tick(Instant::now());
        assert!(anim.running());
        assert!(anim.progress(Motion::Bar) < 1.);
        anim.tick(Instant::now() + Duration::from_secs(1));
        assert!(!anim.running());
        assert_eq!(anim.progress(Motion::Bar), 1.);
    }

    #[test]
    fn nothing_takes_longer_than_it_should() {
        use Motion::*;
        let all = [
            Bar, Tab, Menu, Page, Caret, Block, Welcome, Pick, MenuOut, Grow, Rise, Theme, Focus,
            Type, Ghost, Fit,
        ];
        assert_eq!(all.len(), Motion::COUNT);
        assert!(all.iter().all(|motion| motion.millis() <= 200.));
    }

    #[test]
    fn the_caret_keeps_up_with_fast_typing() {
        let anim = Animator::new(Speed::Normal);
        let frame = Duration::from_millis(16);
        let (mut at, mut target) = (0., 0.);
        // A letter 10 px wide every 64 ms, which is very quick typing.
        for i in 0..40 {
            if i % 4 == 0 {
                target += 10.;
            }
            let next = anim.chase(at, target, frame);
            assert!(next >= at && next <= target, "never back or past");
            at = next;
            assert!(target - at < 10., "never a whole letter behind");
        }
        for _ in 0..8 {
            at = anim.chase(at, target, frame);
        }
        assert_eq!(at, target);
        // A long pause before a key does not make it jump.
        assert!(anim.chase(0., 10., Duration::from_secs(9)) < 9.);
        assert_eq!(Animator::new(Speed::Off).chase(0., 10., frame), 10.);
    }

    #[test]
    fn off_never_moves() {
        let mut anim = Animator::new(Speed::Off);
        anim.start(Motion::Menu);
        assert!(!anim.running());
        assert_eq!(anim.progress(Motion::Menu), 1.);
    }

    #[test]
    fn speed_names_round_trip() {
        for name in Speed::NAMES {
            assert_eq!(Speed::parse(name).map(Speed::name), Some(name));
        }
    }
}

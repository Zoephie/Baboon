//! The clock of a preview tab: egui's time in, the world's steps out.
//!
//! Picture, clip, functions and sound of a tab all advance by the same
//! [`WorldMoments`]. The time is `f64` and never wraps, because Sapien's does
//! not (Halo CE's material time runs on for as long as the level is open).
//!
//! How much of a long frame reaches the world is the game's own rule
//! (`WorldClock::accept_frame`: two ticks, Halo 2 three); what is past that
//! is dropped, and the world goes on where it stood. Only where the app
//! itself draws slower, in a window without the focus, does the world get the
//! whole time between two pictures, cut into pieces the game would accept:
//! Sapien does not slow down its world there (Halo CE, Halo 2, Reach, Halo 4).

use std::time::Duration;

use blam_render::render::render_world::WorldMoment;
use blam_sim::game::world_clock::{Discontinuity, WorldClock};
use blam_tags::game::GameId;

/// The most seconds given for one picture in a window drawn slower on
/// purpose.
pub(in crate::app) const SLOW_CAP: f64 = 0.25;

/// The most pieces of one app frame: [`SLOW_CAP`] over the smallest cap of a
/// game (two ticks of 1/60 s), rounded up.
const MOST_PIECES: usize = 8;

/// App frames without a call after which the page was away, not late.
const MISSED_FRAMES: u64 = 2;

/// Seconds a timer may be short of what it was set to.
const TIMER_SLACK: f64 = 0.001;

/// The tab's clock. Picture, clip, functions and sound use the same step.
pub(in crate::app) struct PreviewClock {
    game: Option<GameId>,
    clock: WorldClock,
    /// The most seconds the game takes in one frame.
    cap: f64,
    /// egui's time when the clock last advanced; `None`: the next tick starts
    /// counting there.
    last: Option<f64>,
    /// The app frame of the last call.
    app_frame: u64,
    /// The last call of that frame advanced the clock (or it stands paused):
    /// it was not held back until a slowly drawn picture is due.
    advanced: bool,
    /// A step that does not continue the last one is waiting to be given.
    noted: bool,
    moments: WorldMoments,
}

impl Default for PreviewClock {
    /// 60 ticks a second, for a tab whose game is not known yet.
    fn default() -> Self {
        Self::for_game(None)
    }
}

impl PreviewClock {
    pub(in crate::app) fn for_game(game: Option<GameId>) -> Self {
        let clock = game.map_or_else(WorldClock::default, WorldClock::for_game);
        // The moment before the first tick, taken from a copy: the clock
        // itself still has its start to tell.
        let step = { clock }.accept_frame(0.0);
        Self {
            game,
            clock,
            cap: frame_cap(clock),
            last: None,
            app_frame: 0,
            advanced: false,
            noted: true,
            moments: WorldMoments::one(WorldMoment { time: 0.0, dt: 0.0, step }),
        }
    }

    /// `now`: `input.time`. The first call in an app frame advances; every
    /// later one gives the same moments, so that all panes of a tab show one
    /// world. `drawn_every`: the interval this page is drawn at on purpose
    /// (`pace::interval`), `None` at full rate.
    ///
    /// At full rate: one piece, at most the game's cap. Else nothing until
    /// the interval has passed (one piece with `dt` 0: the pane is not due),
    /// then all of it, up to [`SLOW_CAP`], in pieces of at most the cap. A
    /// pane at full rate is not held back by one that is drawn slowly and was
    /// asked first. After more than two app frames without a call the time
    /// between is dropped ([`Discontinuity::Resume`]).
    pub(in crate::app) fn tick(&mut self, now: f64, app_frame: u64, drawn_every: Option<Duration>) -> WorldMoments {
        if self.last.is_some() {
            if app_frame == self.app_frame {
                if self.advanced || drawn_every.is_some() {
                    return self.moments;
                }
            } else if app_frame.saturating_sub(self.app_frame) > MISSED_FRAMES + 1 {
                if !self.noted {
                    self.clock.discontinuity(Discontinuity::Resume);
                    self.noted = true;
                }
                self.last = None;
            }
        }
        self.app_frame = app_frame;
        let elapsed = self.last.map_or(0.0, |last| (now - last).max(0.0));
        let early = drawn_every.is_some_and(|every| elapsed + TIMER_SLACK < every.as_secs_f64());
        self.advanced = self.is_paused() || self.noted || !early;
        if self.advanced {
            self.last = Some(now);
            self.noted = false;
        }
        self.moments = if self.is_paused() || !self.advanced {
            WorldMoments { still: self.is_paused(), early: !self.advanced, ..WorldMoments::one(self.advance(0.0, None)) }
        } else if drawn_every.is_none() {
            WorldMoments::one(self.advance(elapsed, None))
        } else {
            self.advance_in_pieces(elapsed)
        };
        self.moments
    }

    /// Up to [`SLOW_CAP`] of `elapsed`, in pieces the game takes in a frame.
    fn advance_in_pieces(&mut self, elapsed: f64) -> WorldMoments {
        let mut left = elapsed.min(SLOW_CAP);
        // Report a stall on the first piece, cutting it off in seconds so
        // none of the discarded time can change the carried tick fraction.
        let stalled = elapsed - left;
        let piece = left.min(self.cap);
        left -= piece;
        let mut moments = WorldMoments::one(self.advance(piece + stalled, Some(self.cap)));
        while left > f64::EPSILON && moments.len < MOST_PIECES {
            let piece = left.min(self.cap);
            left -= piece;
            let moment = self.advance(piece, None);
            moments.push(moment);
        }
        moments
    }

    fn advance(&mut self, elapsed: f64, cap: Option<f64>) -> WorldMoment {
        let before = self.clock.seconds();
        let step = match cap {
            Some(cap) => self.clock.accept(elapsed, cap),
            None => self.clock.accept_frame(elapsed),
        };
        let time = self.clock.seconds();
        WorldMoment { time, dt: (time - before) as f32, step }
    }

    pub(in crate::app) fn moments(&self) -> WorldMoments {
        self.moments
    }

    pub(in crate::app) fn time(&self) -> f64 {
        self.clock.seconds()
    }

    /// Animate off: one piece with `dt` 0, time stands. Clips can still be
    /// scrubbed. Back on, it goes on from there.
    pub(in crate::app) fn set_paused(&mut self, paused: bool) {
        if paused == self.is_paused() {
            return;
        }
        self.clock.set_paused(paused);
        self.last = None;
        self.noted = true;
    }

    pub(in crate::app) fn is_paused(&self) -> bool {
        self.clock.is_paused()
    }

    /// A reload keeps the time ([`Discontinuity::Reload`]), another tag starts
    /// at 0 ([`Discontinuity::Start`]).
    pub(in crate::app) fn note(&mut self, reason: Discontinuity) {
        match reason {
            Discontinuity::Start => {
                let paused = self.is_paused();
                *self = Self::for_game(self.game);
                self.clock.set_paused(paused);
            }
            Discontinuity::Seek | Discontinuity::Teleport | Discontinuity::Hitch | Discontinuity::Reload | Discontinuity::Resume => {
                self.clock.discontinuity(reason);
                self.noted = true;
            }
        }
    }
}

/// How many seconds `clock`'s game takes in one frame, asked from the clock:
/// a copy is offered more than any game accepts.
fn frame_cap(mut clock: WorldClock) -> f64 {
    let _ = clock.accept_frame(1.0);
    clock.time().as_ticks().round().max(1.0) / f64::from(clock.tick_rate())
}

/// One to eight [`WorldMoment`]s, oldest first; the last one is the frame's.
/// Never empty.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct WorldMoments {
    list: [WorldMoment; MOST_PIECES],
    len: usize,
    /// Animate is off: nothing moves by itself, so nobody waits for the next
    /// moment.
    pub(super) still: bool,
    /// This pane is ahead of its interval. Another pane may still take the
    /// tab's step in this app frame.
    pub(in crate::app::model_preview) early: bool,
}

impl WorldMoments {
    fn one(moment: WorldMoment) -> Self {
        Self { list: [moment; MOST_PIECES], len: 1, still: false, early: false }
    }

    fn push(&mut self, moment: WorldMoment) {
        if let Some(place) = self.list.get_mut(self.len) {
            *place = moment;
            self.len += 1;
        }
    }
}

impl std::ops::Deref for WorldMoments {
    type Target = [WorldMoment];

    fn deref(&self) -> &[WorldMoment] {
        &self.list[..self.len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOWLY: Option<Duration> = Some(Duration::from_millis(100));

    fn seconds(moments: &WorldMoments) -> f64 {
        moments.iter().map(|moment| f64::from(moment.dt)).sum()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-4
    }

    /// A clock that ticked once, at 10 s of egui's time in app frame 1.
    fn started(game: GameId) -> PreviewClock {
        let mut clock = PreviewClock::for_game(Some(game));
        let first = clock.tick(10.0, 1, None);
        assert_eq!((first.len(), first[0].dt, first[0].time), (1, 0.0, 0.0));
        assert_eq!(first[0].step.discontinuity, Some(Discontinuity::Start));
        clock
    }

    /// Halo CE takes two ticks of 1/30 s (0x4D7D90), Halo 2 three of 1/60 s
    /// (0x5D6F60), the others two of 1/60 s, drawn slowly on purpose or not.
    #[test]
    fn no_piece_is_longer_than_the_game_takes_in_a_frame() {
        for (game, cap) in [
            (GameId::HaloCe, 2.0 / 30.0),
            (GameId::Halo2, 3.0 / 60.0),
            (GameId::Halo3, 2.0 / 60.0),
            (GameId::Halo3Odst, 2.0 / 60.0),
            (GameId::HaloReach, 2.0 / 60.0),
            (GameId::Halo4, 2.0 / 60.0),
            (GameId::Halo2Amp, 2.0 / 60.0),
        ] {
            let stalled = started(game).tick(15.0, 2, None);
            assert_eq!(stalled.len(), 1, "{game:?}");
            assert!(near(seconds(&stalled), cap), "{game:?}: {} s of a stall", seconds(&stalled));
            assert_eq!(stalled[0].step.discontinuity, Some(Discontinuity::Hitch), "{game:?}");
            let slow = started(game).tick(10.2, 2, SLOWLY);
            assert!(slow.len() > 1 && slow.iter().all(|moment| f64::from(moment.dt) < cap + 1e-4), "{game:?}: {slow:?}");
            assert!(near(seconds(&slow), 0.2), "{game:?}: {} s", seconds(&slow));
        }
    }

    #[test]
    fn a_window_drawn_slowly_gives_the_world_all_its_time_but_no_stall() {
        let mut clock = started(GameId::Halo3);
        assert_eq!(seconds(&clock.tick(10.05, 2, SLOWLY)), 0.0, "not due yet");
        let due = clock.tick(10.1, 3, SLOWLY);
        assert!(near(seconds(&due), 0.1), "{} s", seconds(&due));
        assert!(near(clock.time(), 0.1) && near(due[due.len() - 1].time, 0.1));
        let stalled = clock.tick(15.1, 4, SLOWLY);
        assert_eq!(stalled.len(), MOST_PIECES);
        assert!(near(seconds(&stalled), SLOW_CAP), "{} s", seconds(&stalled));
        assert_eq!(stalled[0].step.discontinuity, Some(Discontinuity::Hitch));
    }

    #[test]
    fn a_second_call_in_an_app_frame_gives_the_same_moments() {
        let mut clock = started(GameId::Halo3);
        let first = clock.tick(10.02, 2, None);
        let again = clock.tick(10.03, 2, None);
        assert_eq!((again.len(), again[0].step, again[0].dt), (1, first[0].step, first[0].dt));
        // A slowly drawn pane that asks first does not hold back the other.
        let early = clock.tick(10.04, 3, SLOWLY);
        assert!(early.early);
        assert_eq!(seconds(&early), 0.0);
        let due = clock.tick(10.04, 3, None);
        assert!(!due.early);
        assert!(near(seconds(&due), 0.02));
        assert!(near(seconds(&clock.tick(10.04, 3, SLOWLY)), 0.02));
    }

    #[test]
    fn time_stands_while_paused_or_not_drawn() {
        let mut clock = started(GameId::Halo3);
        clock.tick(10.02, 2, None);
        let before = clock.time();
        clock.set_paused(true);
        let paused = clock.tick(10.04, 3, None);
        assert!(paused.still && paused.len() == 1 && paused[0].dt == 0.0);
        clock.set_paused(false);
        let resumed = clock.tick(70.0, 4, None);
        assert_eq!((resumed[0].dt, resumed[0].step.discontinuity), (0.0, Some(Discontinuity::Resume)));
        assert!(!resumed.still && clock.time() == before);
        let hidden = clock.tick(90.0, 40, None);
        assert_eq!((hidden[0].dt, hidden[0].step.discontinuity), (0.0, Some(Discontinuity::Resume)));
        assert!(near(seconds(&clock.tick(90.02, 41, None)), 0.02));
    }

    #[test]
    fn a_reload_keeps_the_time_and_another_tag_starts_at_nothing() {
        let mut clock = started(GameId::Halo3);
        clock.tick(10.03, 2, None);
        clock.note(Discontinuity::Reload);
        let reloaded = clock.tick(10.05, 3, SLOWLY);
        assert_eq!(reloaded[0].step.discontinuity, Some(Discontinuity::Reload), "told at once");
        assert!(near(clock.time(), 0.05));
        clock.note(Discontinuity::Start);
        assert_eq!(clock.time(), 0.0);
        assert_eq!(clock.tick(10.07, 4, None)[0].step.discontinuity, Some(Discontinuity::Start));
    }
}

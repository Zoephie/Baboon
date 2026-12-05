//! The game table: what each game's renderer is handed per frame, the trait it implements, and the route from a preview to its game.

use crate::app::GameId;
use super::super::dx9::render::Dx9Pipeline;
use super::super::gen3::render::Gen3Pipeline;
use super::super::{
    ModelGpuFrame, ModelPreviewData, ModelPreviewState, RenderCore, RenderModelPreview, ce, common,
    h2, h3, h4, reach,
};
use eframe::glow;

/// What a game's drawing is handed each frame.
pub(in crate::app::model_preview) struct FrameCx<'a> {
    pub(in crate::app::model_preview) gl: &'a glow::Context,
    pub(in crate::app::model_preview) frame: &'a ModelGpuFrame,
    pub(in crate::app::model_preview) core: &'a mut RenderCore,
    /// The frame's slot in `core`.
    pub(in crate::app::model_preview) slot: usize,
}

/// A game's drawing: the renderer runs the frame and hands these steps to
/// the game it is from.
///
/// # Safety
///
/// The `unsafe fn` steps issue GL calls. A caller must have the GL context
/// `cx.gl` (or `gl`) names current on this thread, and, for `prepare`,
/// `shade` and `finish`, the frame's slot `cx.slot` already uploaded in
/// `cx.core`. An implementer may rely on both and must leave the context's
/// state as the renderer's next step expects it.
pub(in crate::app::model_preview) trait GameRender {
    /// First, before the frame finds its slot: what the last frame left
    /// for this model and must not outlive a frame that draws nothing.
    fn begin(&mut self, _frame: &ModelGpuFrame) {}
    /// Before the scene target: what moves the geometry or makes lights.
    unsafe fn prepare(&mut self, cx: &mut FrameCx<'_>);
    /// The shading, when the mode draws any.
    unsafe fn shade(&mut self, cx: &mut FrameCx<'_>);
    /// `slot` took a new model, of this game or another: let go of the GL
    /// state kept for its last one. A game's slot state otherwise lives
    /// until that game's next frame in the slot, which may never come.
    unsafe fn slot_released(&mut self, _gl: &glow::Context, _slot: usize) {}
    /// After the wireframe: what draws over it.
    unsafe fn finish(&mut self, cx: &mut FrameCx<'_>);

    /// Each simulation the game keeps for `slot` while it holds its `uploads`th
    /// model, by name: what the G-sim gate reads.
    #[cfg(test)]
    fn each_simulation(
        &self,
        _slot: usize,
        _uploads: u64,
        _visit: &mut dyn FnMut(&str, &dyn std::fmt::Debug),
    ) {
    }
}

/// Each game's drawing, by the game a preview is from.
#[derive(Default)]
pub(super) struct GameRenders {
    pub(super) plain: common::plain::PlainRender,
    pub(super) ce: Dx9Pipeline<ce::render::CeGame>,
    pub(super) h2: Dx9Pipeline<h2::render::H2Game>,
    pub(super) h3: Gen3Pipeline<h3::render::H3Game>,
    pub(super) reach: Gen3Pipeline<reach::render::ReachGame>,
    pub(super) h4: Gen3Pipeline<h4::render::H4Game>,
}

impl GameRenders {
    /// Each game's own simulations for `slot`.
    #[cfg(test)]
    pub(super) fn each_simulation(
        &self,
        slot: usize,
        uploads: u64,
        visit: &mut dyn FnMut(&str, &dyn std::fmt::Debug),
    ) {
        let Self {
            plain,
            ce,
            h2,
            h3,
            reach,
            h4,
        } = self;
        for game in [plain as &dyn GameRender, ce, h2, h3, reach, h4] {
            game.each_simulation(slot, uploads, visit);
        }
    }

    /// Every game lets go of what it kept for `slot`, which just took a new
    /// model (see [`GameRender::slot_released`]).
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn slot_released(&mut self, gl: &glow::Context, slot: usize) {
        let Self {
            plain,
            ce,
            h2,
            h3,
            reach,
            h4,
        } = self;
        for game in [plain as &mut dyn GameRender, ce, h2, h3, reach, h4] {
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe { game.slot_released(gl, slot) };
        }
    }

    /// The drawing for `frame`, by [`Route::of`] its preview.
    pub(super) fn of(&mut self, frame: &ModelGpuFrame) -> &mut dyn GameRender {
        match Route::of(&frame.preview) {
            Route::Halo3 => &mut self.h3,
            Route::Reach => &mut self.reach,
            Route::Halo4 => &mut self.h4,
            Route::HaloCe => &mut self.ce,
            Route::Halo2 => &mut self.h2,
            Route::Plain => &mut self.plain,
        }
    }
}

/// The flare images a game uploads after Halo 3's and Reach's in the slot's,
/// by the drawing its preview goes to.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(super) unsafe fn game_flare_images(
    gl: &glow::Context,
    frame: &ModelGpuFrame,
) -> Vec<Vec<Option<glow::NativeTexture>>> {
    match Route::of(&frame.preview) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        Route::Halo4 => unsafe { h4::flares::pass::h4_flare_images(gl, frame) },
        _ => Vec::new(),
    }
}

/// Each game's own part of a frame of `data`, as `state` shows it at
/// `time`, once the rest of the frame is set: Halo CE's object states and
/// event plays, Halo 2's PRT constants, then Halo CE's point lights.
pub(in crate::app::model_preview) fn prepare_game_frames(
    frame: &mut ModelGpuFrame,
    data: &ModelPreviewData,
    state: &ModelPreviewState,
    time: f32,
) {
    frame.ce = ce::frame::CeFrame::of(data, &state.ce, time);
    h2::frame::prepare(frame);
    ce::frame::prepare(frame);
}

/// Which drawing a preview goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Route {
    /// Halo 3's and ODST's, and a gen3 tag's of no game.
    Halo3,
    Reach,
    Halo4,
    HaloCe,
    Halo2,
    Plain,
}

impl Route {
    /// By the game the preview is from. One of no game this draws draws as
    /// Halo 3's when its tag is gen3 (from a source that names no game), and
    /// plainly when no tag gave it (Chimp's meshes).
    pub(super) fn of(preview: &RenderModelPreview) -> Self {
        match preview.game {
            Some(GameId::Halo3 | GameId::Halo3Odst) => Self::Halo3,
            Some(GameId::HaloReach) => Self::Reach,
            Some(GameId::Halo4) => Self::Halo4,
            Some(GameId::HaloCe) => Self::HaloCe,
            Some(GameId::Halo2) => Self::Halo2,
            _ if preview.generation == Some(blam_tags::game::Game::Halo3) => Self::Halo3,
            _ => Self::Plain,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::super::GameId;
    use super::super::super::{
        ModelPreviewState, RenderModelPreview, build_frame, model_preview_data,
    };
    use super::*;
    use eframe::egui;

    /// Each game's preview goes to its own drawing; one of no game goes
    /// to gen3 if its tag is gen3, and is drawn plainly if no tag gave it.
    #[test]
    fn a_preview_routes_by_its_game_then_its_generation() {
        use blam_tags::game::Game;
        let route = |game: Option<GameId>, generation: Option<Game>| {
            Route::of(&RenderModelPreview {
                game,
                generation,
                ..Default::default()
            })
        };
        assert_eq!(route(Some(GameId::Halo3), Some(Game::Halo3)), Route::Halo3);
        assert_eq!(
            route(Some(GameId::Halo3Odst), Some(Game::Halo3)),
            Route::Halo3
        );
        assert_eq!(
            route(Some(GameId::HaloReach), Some(Game::Halo3)),
            Route::Reach
        );
        assert_eq!(route(Some(GameId::Halo4), Some(Game::Halo3)), Route::Halo4);
        assert_eq!(
            route(Some(GameId::HaloCe), Some(Game::Halo1)),
            Route::HaloCe
        );
        assert_eq!(route(Some(GameId::Halo2), Some(Game::Halo2)), Route::Halo2);
        assert_eq!(
            route(None, Some(Game::Halo3)),
            Route::Halo3,
            "a gen3 tag of no game, as Halo 3's"
        );
        assert_eq!(route(None, None), Route::Plain, "geometry no tag gave");
    }

    /// A frame begins by forgetting that the model's Halo CE event effects
    /// were running, before it looks for a slot: a frame that finds none
    /// draws nothing, so it must not leave the viewport asking for frames.
    #[test]
    fn a_halo_ce_frame_forgets_its_running_events_before_it_finds_a_slot() {
        use super::super::super::ce::draw::{CE_EVENTS_RUNNING, ce_events_running};
        let preview = RenderModelPreview {
            game: Some(GameId::HaloCe),
            ..Default::default()
        };
        let data = model_preview_data(String::new(), String::new(), preview, Vec::new());
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64.0, 64.0));
        let frame = build_frame(
            &data,
            &ModelPreviewState::default(),
            rect,
            0.0,
            [0.0; 3],
            &[],
        );
        CE_EVENTS_RUNNING.with(|running| running.borrow_mut().insert(frame.geometry_id));
        assert!(ce_events_running(frame.geometry_id));
        GameRenders::default().of(&frame).begin(&frame);
        assert!(!ce_events_running(frame.geometry_id));
    }
}

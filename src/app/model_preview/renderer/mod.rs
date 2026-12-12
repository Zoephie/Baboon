//! Depth-tested Glow rendering of loaded preview data: the GL slots, the
//! shared program, snapshots and the hand-off to each game's drawing.

use crate::app::model_preview::frame::ModelGpuFrame;
use super::gl::scope::PostScope;
use eframe::egui;
use eframe::glow::{self, HasContext as _};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

mod game;
pub(in crate::app::model_preview) use game::*;
mod core;
pub(in crate::app::model_preview) use core::*;
mod slot;
pub(in crate::app::model_preview) use slot::*;
mod program;
pub(in crate::app::model_preview) use program::*;
mod grid;
pub(in crate::app::model_preview) use grid::*;
mod snapshot;
pub(in crate::app::model_preview) use snapshot::{paint_snapshot, snapshot_size_limit};
// The GL snapshot tests used these; they run on wgpu now (P1), and P5
// deletes the GL renderer with them.
#[cfg(all(test, target_os = "macos"))]
#[allow(unused_imports)]
pub(in crate::app::model_preview) use snapshot::{draw_floats, draw_snapshot, draw_snapshot_in_tiles, snapshot_tiles};

thread_local! {
    static MODEL_GL_RENDERER: RefCell<Option<CachedModelGlRenderer>> = const { RefCell::new(None) };
}

struct CachedModelGlRenderer {
    context_id: usize,
    renderer: Result<ModelGlRenderer, String>,
    /// Geometry whose drawing panicked, with what the panic said: it is not
    /// drawn again, and the panel says why.
    failed: HashMap<u64, String>,
    /// What each geometry's last frame left out, and why: [`RenderCore::note`].
    notes: HashMap<u64, Vec<String>>,
}

/// Whether a played Halo CE event effect still ran in the slot drawing
/// `geometry_id` when that slot's last frame stepped its effects. False with
/// no renderer or no slot holding it: a frame that found none draws nothing.
pub(super) fn model_gl_ce_events_running(geometry_id: u64) -> bool {
    MODEL_GL_RENDERER.with(|cell| {
        let cell = cell.borrow();
        let Some(Ok(renderer)) = cell.as_ref().map(|cached| &cached.renderer) else {
            return false;
        };
        renderer.core.slot_of(geometry_id).is_some_and(|slot| {
            renderer
                .games
                .ce
                .game()
                .events_running(slot, renderer.core.slot_uploads(slot))
        })
    })
}

/// Why drawing `geometry_id` stopped, if it panicked.
pub(super) fn model_gl_failure(geometry_id: u64) -> Option<String> {
    MODEL_GL_RENDERER.with(|cell| cell.borrow().as_ref()?.failed.get(&geometry_id).cloned())
}

/// What `geometry_id`'s last frame left out and why, with the context it
/// drew in; or why there is no renderer at all. Empty when nothing was.
pub(super) fn model_gl_notes(geometry_id: u64) -> Option<(Vec<String>, String)> {
    MODEL_GL_RENDERER.with(|cell| {
        let cell = cell.borrow();
        let cached = cell.as_ref()?;
        match &cached.renderer {
            Err(error) => Some((vec![error.clone()], String::new())),
            Ok(renderer) => {
                let notes = cached
                    .notes
                    .get(&geometry_id)
                    .filter(|notes| !notes.is_empty())?;
                Some((notes.clone(), renderer.core.context.clone()))
            }
        }
    })
}

/// The errors GL has raised since it was last asked, as hex codes.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
unsafe fn drain_gl_errors(gl: &glow::Context) -> Vec<String> {
    let mut errors = Vec::new();
    // A lost context can return an error forever.
    for _ in 0..8 {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let error = unsafe { gl.get_error() };
        if error == glow::NO_ERROR {
            break;
        }
        errors.push(format!("{error:#x}"));
    }
    errors
}

pub(in crate::app::model_preview) fn paint_model_gl(
    info: &egui::PaintCallbackInfo,
    painter: &eframe::egui_glow::Painter,
    frame: &ModelGpuFrame,
) {
    let gl = painter.gl();
    // SAFETY: egui runs paint callbacks with its context current on this
    // thread for the whole callback: the `gl` module's `# Safety` contract.
    let current = unsafe { crate::app::model_preview::gl::current::CurrentGl::assume_current(gl) };
    let viewport = info.viewport_in_pixels();
    let clip = info.clip_rect_in_pixels();
    let left = viewport.left_px.max(clip.left_px);
    let bottom = viewport.from_bottom_px.max(clip.from_bottom_px);
    let right = (viewport.left_px + viewport.width_px).min(clip.left_px + clip.width_px);
    let top =
        (viewport.from_bottom_px + viewport.height_px).min(clip.from_bottom_px + clip.height_px);
    if right <= left || top <= bottom {
        return;
    }

    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        gl.enable(glow::SCISSOR_TEST);
        gl.scissor(left, bottom, right - left, top - bottom);
        gl.color_mask(true, true, true, true);
        gl.depth_mask(true);
        let [r, g, b] = frame.background;
        gl.clear_color(r, g, b, 1.0);
        gl.clear_depth_f32(1.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
    }

    MODEL_GL_RENDERER.with(|cell| {
        let mut cached = cell.borrow_mut();
        cached_renderer(&mut cached, gl);
        let Some(CachedModelGlRenderer {
            renderer: Ok(renderer),
            failed,
            notes,
            ..
        }) = cached.as_mut()
        else {
            return;
        };
        if failed.contains_key(&frame.geometry_id) {
            return;
        }
        // What was raised before the preview drew is not the preview's.
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe { drain_gl_errors(gl) };
        renderer.core.notes.clear();
        // A panic part way through leaves the scene target bound; what the
        // frame drew into goes back, so the rest of the window still draws.
        let state = PostScope::capture(current);
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let painted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            renderer.paint(gl, frame)
        }));
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let errors = unsafe { drain_gl_errors(gl) };
        if !errors.is_empty() {
            renderer
                .core
                .note(format!("OpenGL raised {} while drawing", errors.join(", ")));
        }
        let frame_notes = std::mem::take(&mut renderer.core.notes);
        if notes.get(&frame.geometry_id) != Some(&frame_notes) {
            for note in &frame_notes {
                eprintln!("model preview: {note}");
            }
        }
        if frame_notes.is_empty() {
            notes.remove(&frame.geometry_id);
        } else {
            notes.insert(frame.geometry_id, frame_notes);
        }
        // Every load takes a new geometry id: keep notes only for geometry
        // still resident, and this frame's, so reloads do not pile them up.
        let resident = &renderer.core.slot_table;
        notes.retain(|&id, _| id == frame.geometry_id || resident.holds(id));
        if let Err(panic) = painted {
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            state.restore(current);
            unsafe {
                gl.use_program(None);
                gl.bind_vertex_array(None);
            }
            let message = crate::app::shell::worker::panic_detail(panic.as_ref()).to_owned();
            eprintln!("model preview: drawing crashed: {message}");
            failed.insert(frame.geometry_id, message);
        }
    });
}

/// The renderer cached for `gl`'s context, made the first time it is drawn
/// in (and again if the context is another): the viewport and the snapshot
/// draw with the same one, its uploads and simulations.
fn cached_renderer(cached: &mut Option<CachedModelGlRenderer>, gl: &Arc<glow::Context>) {
    let context_id = Arc::as_ptr(gl) as usize;
    if cached.as_ref().is_none_or(|cached| cached.context_id != context_id) {
        let created = ModelGlRenderer::new(gl);
        if let Err(error) = &created {
            eprintln!("{error}");
        }
        snapshot::note_size_limit(gl);
        *cached = Some(CachedModelGlRenderer {
            context_id,
            renderer: created,
            failed: HashMap::new(),
            notes: HashMap::new(),
        });
    }
}

/// The preview's renderer: what every game draws with ([`RenderCore`]),
/// and each game's own drawing ([`GameRender`]), which it hands the frame to.
pub(super) struct ModelGlRenderer {
    core: RenderCore,
    games: GameRenders,
}

impl ModelGlRenderer {
    /// The core, for a test that sets what the context can do and reads
    /// what a frame noted.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(super) fn core_mut(&mut self) -> &mut RenderCore {
        &mut self.core
    }

    pub(super) fn new(gl: &glow::Context) -> Result<Self, String> {
        Ok(Self {
            core: RenderCore::new(gl)?,
            games: GameRenders::default(),
        })
    }

    /// The shared gen3 targets' normal texture, between frames.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(in crate::app::model_preview) fn gen3_targets_normal(&self) -> Option<glow::NativeTexture> {
        self.core
            .gen3_targets
            .last()
            .map(|targets| targets.normal)
    }

    /// Draw `frame`: its slot, the game's preparation, the scene target, the
    /// shared program and grid, the game's shading, the wireframe, what the
    /// game draws over it, and the scene put back.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn paint(&mut self, gl: &glow::Context, frame: &ModelGpuFrame) {
        self.games.of(frame).begin(frame);
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            // A closed preview's slot lets go of its model, the core's part
            // and every game's.
            for slot in self.core.release_closed_slots(gl, frame.ui_frame) {
                self.games.slot_released(gl, slot);
            }
            let Some((slot, uploaded)) = self.core.acquire_frame_slot(gl, frame) else {
                return;
            };
            // A new model in the slot: what any game kept for the last one
            // (Halo CE's sprite sheets) goes now, not at that game's next
            // frame in this slot.
            if uploaded {
                self.games.slot_released(gl, slot);
            }
            let game = self.games.of(frame);
            game.prepare(&mut FrameCx {
                gl,
                frame,
                core: &mut self.core,
                slot,
            });
            let scene = self.core.begin_scene(gl, frame);
            // The game's passes need the scene target's stencil and copies;
            // without one, the frame draws as with them off.
            if scene.is_none() && frame.game_shaders && self.core.shaders_supported {
                let plain = ModelGpuFrame {
                    game_shaders: false,
                    ..frame.clone()
                };
                self.paint(gl, &plain);
                return;
            }
            self.core.begin_drawing(gl, frame, slot);
            let game = self.games.of(frame);
            if frame.render_mode.draws_shading() {
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
                gl.uniform_1_f32(Some(&self.core.unlit), 0.0);
                game.shade(&mut FrameCx {
                    gl,
                    frame,
                    core: &mut self.core,
                    slot,
                });
            }
            if frame.render_mode.draws_wireframe() {
                self.core.draw_wireframe(gl, frame, slot);
            }
            self.core.draw_overlays(gl, frame, slot);
            game.finish(&mut FrameCx {
                gl,
                frame,
                core: &mut self.core,
                slot,
            });
            self.core.draw_material_highlight(gl, frame, slot);
            self.core.end_frame(gl, scene);
        }
    }

    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(super) fn for_each_simulation(
        &self,
        geometry_id: u64,
        mut visit: impl FnMut(&str, &dyn std::fmt::Debug),
    ) {
        self.core.for_each_simulation(geometry_id, &mut visit);
        if let Some(slot) = self.core.slot_of(geometry_id) {
            self.games
                .each_simulation(slot, self.core.slot_uploads(slot), &mut visit);
        }
    }
}

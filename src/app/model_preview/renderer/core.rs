//! The GPU core every game draws through: the slots, the main program and the shared frame steps.

use crate::app::model_preview::common::lazy::Tried;
use crate::app::model_preview::common::sprite_gl::SpriteGl;
use crate::app::model_preview::dx9::draw::Dx9Gl;
use crate::app::model_preview::gl::buffer::model_draw_range;
use crate::app::model_preview::gl::link::link;
use crate::app::model_preview::gl::scope::PostScope;
use crate::app::model_preview::gl::target::ColorTarget;
use crate::app::model_preview::gl::target::SceneTarget;
use crate::app::model_preview::gl::texture::{
    upload_black_cube, upload_black_flat, upload_placeholder_texture, upload_solid,
};
use crate::app::model_preview::particles::{CheapGl, ParticleGl};
use crate::app::model_preview::{
    materials::{ALL_SLOTS, DetailFunction, SLOT_COUNT}, data::{BatchOutline, ModelPreviewLayer},
    frame::ModelGpuFrame, renderer::ModelGpuSlot, effects, common::palette::material_color,
};
use super::grid::{background_is_dark, grid_line_color};
use super::program::{
    MAIN_ATTRIBUTES, SAMPLER_UNIFORMS, model_shader_sources, pass_context_supported,
};
use super::slot::{MaterialGlTextures, ModelSlotTable};
use eframe::egui::Color32;
use eframe::glow;
use eframe::glow::HasContext as _;

/// A draw's whole picture, as [`RenderCore::bloom_window`] has it.
pub(in crate::app::model_preview) const WHOLE_WINDOW: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// The GL state the preview draws with: the shared program, slots and
/// targets, and, until each game's drawing moves to its own folder, every
/// game's own state too.
pub(in crate::app::model_preview) struct RenderCore {
    /// The gen3 targets between frames, one set per scene size lately drawn
    /// and newest last. Every gen3 pipeline draws through these, taking the
    /// set that fits its frame and handing it back, so a session that
    /// previews several gen3 games keeps one set per size, not one each, and
    /// split tiles of different sizes do not rebuild them every frame.
    pub(in crate::app::model_preview) gen3_targets: Vec<crate::app::model_preview::gen3::pipeline::Gen3Targets>,
    /// What a gen3 array sampler reads with nothing of its own.
    pub(in crate::app::model_preview) black_array: Option<glow::NativeTexture>,
    /// As `Dx9Gl::shadow_map`.
    pub(in crate::app::model_preview) sprite_gl: Tried<SpriteGl>,
    /// As `Dx9Gl::shadow_map`.
    pub(in crate::app::model_preview) particle_gl: Tried<ParticleGl>,
    /// As `Dx9Gl::shadow_map`.
    pub(in crate::app::model_preview) cheap_gl: Tried<CheapGl>,
    /// Particles step once a frame, however many calls draw them.
    pub(in crate::app::model_preview) sprites_advanced: bool,
    /// Halo 2's `target_particle_distortion`, copied from the frame.
    pub(in crate::app::model_preview) distortion_copy: Option<ColorTarget>,
    /// Whether this context's GLSL can draw the games' shaders, which every
    /// pipeline's scene needs; see `PASS_GLSL_VERSION`.
    pub(in crate::app::model_preview) shaders_supported: bool,
    /// The DX9 pipeline's programs, targets and maps, which Halo 2 and
    /// Halo CE draw with and Halo 3's shadow draws through.
    pub(in crate::app::model_preview) dx9: Dx9Gl,
    /// Whether this context can draw the gen3 games' shaders: the translated
    /// shaders want GLSL 4.10.
    pub(in crate::app::model_preview) gen3_supported: bool,
    /// What a map nothing fills reads: an unmapped particle stage, a
    /// composite with no bloom built.
    pub(in crate::app::model_preview) black_flat: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) black_cube: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) black_volume: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) white_volume: Option<glow::NativeTexture>,
    pub(in crate::app::model_preview) scene: Option<SceneTarget>,
    /// Scene targets of other sizes lately drawn, newest last: split tiles of
    /// different sizes draw through this one context, and each would
    /// otherwise rebuild the scene target every time the other drew.
    spare_scenes: Vec<SceneTarget>,
    /// How the frame-sized targets that hold the background store colour:
    /// bytes for the viewport, half floats for a snapshot, whose render on a
    /// white background must not clamp where light is added to it.
    pub(in crate::app::model_preview) frame_texels: crate::app::model_preview::gl::target::Texels,
    /// Add the bloom the last draw built rather than building this one's: a
    /// snapshot builds its bloom once, from the whole picture at the
    /// viewport's size on black (the model's alone, as the viewport's), and
    /// every render after adds it (its tiles, on black and on white). Halo 2's
    /// bright pass reads the whole scene, so on white the background itself
    /// would bloom; and a tile's own bloom would stop at its edges.
    pub(in crate::app::model_preview) held_bloom: bool,
    /// The bloom the last gen3 draw built, which a held draw adds.
    pub(in crate::app::model_preview) held_bloom_texture: Option<glow::NativeTexture>,
    /// Where this draw sits in the held bloom's picture: its texture
    /// coordinates times `[2..4]` plus `[0..2]`. The whole of it, but in a
    /// snapshot's tile.
    pub(in crate::app::model_preview) bloom_window: [f32; 4],
    /// The field-of-view zoom a tile's composite left out (`view_scale`),
    /// which the snapshot applies to the whole image once its tiles are put
    /// together: a tile can't sample its neighbours.
    pub(in crate::app::model_preview) tile_view_scale: f32,

    pub(in crate::app::model_preview) program: glow::NativeProgram,
    pub(in crate::app::model_preview) slots: Vec<ModelGpuSlot>,
    /// Which slot each model draws from: one per preview on screen.
    pub(super) slot_table: ModelSlotTable,
    pub(in crate::app::model_preview) center: glow::NativeUniformLocation,
    pub(in crate::app::model_preview) scale: glow::NativeUniformLocation,
    pub(super) angles: glow::NativeUniformLocation,
    pub(in crate::app::model_preview) clip_scale: glow::NativeUniformLocation,
    pub(in crate::app::model_preview) clip_offset: Option<glow::NativeUniformLocation>,
    pub(in crate::app::model_preview) depth_scale: glow::NativeUniformLocation,
    pub(in crate::app::model_preview) depth_map: glow::NativeUniformLocation,
    pub(in crate::app::model_preview) perspective: glow::NativeUniformLocation,
    /// Optional like the texture uniforms: a driver may strip the skinning
    /// path from a program whose draws never enable it.
    pub(in crate::app::model_preview) animated: Option<glow::NativeUniformLocation>,
    pub(in crate::app::model_preview) bones: Option<glow::NativeUniformLocation>,
    pub(super) base_color: glow::NativeUniformLocation,
    pub(super) unlit: glow::NativeUniformLocation,
    pub(super) shaded: Option<glow::NativeUniformLocation>,
    pub(super) have_a: Option<glow::NativeUniformLocation>,
    pub(super) have_b: Option<glow::NativeUniformLocation>,
    pub(super) uv_scale_a: Option<glow::NativeUniformLocation>,
    pub(super) uv_scale_b: Option<glow::NativeUniformLocation>,
    pub(super) uv_scale_c: Option<glow::NativeUniformLocation>,
    pub(in crate::app::model_preview) detail: Option<glow::NativeUniformLocation>,
    /// One sampler location per slot, in `TextureSlot` order.
    pub(in crate::app::model_preview) samplers: [Option<glow::NativeUniformLocation>; SLOT_COUNT],
    /// Bound to every slot a material lacks; see [`Self::bind_material`].
    pub(in crate::app::model_preview) placeholder: Option<glow::NativeTexture>,
    /// The driver's own words for this context, which the footer shows
    /// beside the notes below.
    pub(in crate::app::model_preview) context: String,
    /// Why the frame being drawn left out something Game Shaders would draw,
    /// for the panel to say: a fallback that is only logged is invisible in
    /// a Windows release build, which has no console.
    pub(in crate::app::model_preview) notes: Vec<String>,
}

/// Add `note` to a frame's `notes` ([`RenderCore::notes`]) unless it is
/// there already: for code that holds the notes apart from the core.
pub(in crate::app::model_preview) fn note_once(notes: &mut Vec<String>, note: impl Into<String>) {
    let note = note.into();
    if !notes.contains(&note) {
        notes.push(note);
    }
}

impl RenderCore {
    /// Each simulation `geometry_id`'s slot keeps between frames, by name,
    /// for the refactor's G-sim gate.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(in crate::app::model_preview) fn for_each_simulation(
        &self,
        geometry_id: u64,
        visit: impl FnMut(&str, &dyn std::fmt::Debug),
    ) {
        if let Some(slot) = self.slot_of(geometry_id) {
            self.slots[slot].simulations.each(visit);
        }
    }

    /// How many models `slot` has taken: a game's own state for the slot
    /// starts afresh when this moves on.
    pub(in crate::app::model_preview) fn slot_uploads(&self, slot: usize) -> u64 {
        self.slots[slot].uploads
    }

    /// The slot holding `geometry_id`, if one does.
    pub(super) fn slot_of(&self, geometry_id: u64) -> Option<usize> {
        let index = self.slot_table.slot_of(geometry_id)?;
        (index < self.slots.len()).then_some(index)
    }

    /// Record why this frame left something out, once per frame.
    pub(in crate::app::model_preview) fn note(&mut self, note: impl Into<String>) {
        note_once(&mut self.notes, note);
    }

    pub(super) fn new(gl: &glow::Context) -> Result<Self, String> {
        let shader_version = eframe::egui_glow::ShaderVersion::get(gl);
        let modern = shader_version.is_new_shader_interface();
        let precision = if shader_version.is_embedded() {
            "precision mediump float;\n"
        } else {
            ""
        };
        let (vertex_source, fragment_source) =
            model_shader_sources(shader_version.version_declaration(), modern, precision);

        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let stages = [
                (glow::VERTEX_SHADER, vertex_source.as_str()),
                (glow::FRAGMENT_SHADER, fragment_source.as_str()),
            ];
            let program = link(gl, &stages, &MAIN_ATTRIBUTES)
                .map_err(|error| format!("model preview shader: {error}"))?;

            let uniform = |name| {
                gl.get_uniform_location(program, name)
                    .ok_or_else(|| format!("model preview shader has no {name} uniform"))
            };
            let version = gl.version();
            let context = gl_context_description(gl, version);
            eprintln!("model preview: {context}");
            // Made in this order so every texture keeps the name it had.
            let black_array = upload_solid(gl, glow::TEXTURE_2D_ARRAY, [0, 0, 0, 255]);
            let black_flat = upload_black_flat(gl);
            Ok(Self {
                gen3_targets: Vec::new(),
                gen3_supported: !version.is_embedded && (version.major, version.minor) >= (4, 1),
                black_flat,
                black_array,
                sprite_gl: Tried::Untried,
                shaders_supported: pass_context_supported(
                    version.major,
                    version.minor,
                    version.is_embedded,
                ),
                black_cube: upload_black_cube(gl),
                particle_gl: Tried::Untried,
                cheap_gl: Tried::Untried,
                sprites_advanced: false,
                distortion_copy: None,
                black_volume: upload_solid(gl, glow::TEXTURE_3D, [0, 0, 0, 255]),
                white_volume: upload_solid(gl, glow::TEXTURE_3D, [255; 4]),
                dx9: Dx9Gl::new(gl),
                scene: None,
                spare_scenes: Vec::new(),
                frame_texels: crate::app::model_preview::gl::target::Texels::RGBA8,
                held_bloom: false,
                held_bloom_texture: None,
                bloom_window: WHOLE_WINDOW,
                tile_view_scale: 1.0,
                program,
                slots: Vec::new(),
                slot_table: ModelSlotTable::default(),
                center: uniform("u_center")?,
                scale: uniform("u_scale")?,
                angles: uniform("u_angles")?,
                clip_scale: uniform("u_clip_scale")?,
                clip_offset: gl.get_uniform_location(program, "u_clip_offset"),
                depth_scale: uniform("u_depth_scale")?,
                depth_map: uniform("u_depth_map")?,
                perspective: uniform("u_perspective")?,
                animated: gl.get_uniform_location(program, "u_animated"),
                bones: gl.get_uniform_location(program, "u_bones"),
                base_color: uniform("u_base_color")?,
                unlit: uniform("u_unlit")?,
                // Optional: a driver is free to drop a uniform the program does
                // not end up reading, and the untextured path reads none of
                // these. Missing is not an error.
                shaded: gl.get_uniform_location(program, "u_shaded"),
                have_a: gl.get_uniform_location(program, "u_have_a"),
                have_b: gl.get_uniform_location(program, "u_have_b"),
                uv_scale_a: gl.get_uniform_location(program, "u_uv_scale_a"),
                uv_scale_b: gl.get_uniform_location(program, "u_uv_scale_b"),
                uv_scale_c: gl.get_uniform_location(program, "u_uv_scale_c"),
                detail: gl.get_uniform_location(program, "u_detail"),
                samplers: SAMPLER_UNIFORMS.map(|name| gl.get_uniform_location(program, name)),
                placeholder: upload_placeholder_texture(gl),
                context,
                notes: Vec::new(),
            })
        }
    }

    /// Empty each slot whose preview closed while off screen at UI frame
    /// `frame` ([`ModelSlotTable::closed`]), letting go of its GPU memory.
    /// The slots emptied, whose games' state goes too.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn release_closed_slots(&mut self, gl: &glow::Context, frame: u64) -> Vec<usize> {
        let closed = self.slot_table.closed(frame);
        for &slot in &closed {
            if let Some(held) = self.slots.get_mut(slot) {
                // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
                unsafe { held.release_model(gl) };
            }
        }
        closed
    }

    /// The frame's slot, its geometry and textures uploaded and its
    /// simulations restarted for a new model; none if no slot can be made.
    /// The slot `frame` draws in, and whether it just took the frame's model
    /// in place of another.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn acquire_frame_slot(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
    ) -> Option<(usize, bool)> {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let (slot, upload) = self.slot_table.acquire(frame.geometry_id, frame.ui_frame, &frame.preview);
            if slot == self.slots.len() {
                match ModelGpuSlot::new(gl, self.program) {
                    Ok(created) => self.slots.push(created),
                    Err(error) => {
                        eprintln!("model preview: {error}");
                        self.slot_table.abandon(slot);
                        return None;
                    }
                }
            }
            if upload {
                self.slots[slot].restart_simulations();
                self.slots[slot].uploads += 1;
            }
            // Overlays merging in keep the slot, and its running effects,
            // and change only the buffers.
            if upload || self.slots[slot].mesh_id != Some(frame.mesh_id) {
                self.slots[slot].upload_geometry(gl, frame);
            }
            self.slots[slot].sync_textures(gl, frame);
            Some((slot, upload))
        }
    }

    /// The shared program's state, camera and pose, then the ground grid.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn begin_drawing(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
    ) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.slots[slot].vertex_array));
            // Sampler i reads texture unit i, fixed for the life of the program.
            for (unit, location) in self.samplers.iter().enumerate() {
                if let Some(location) = location {
                    gl.uniform_1_i32(Some(location), unit as i32);
                }
            }
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.depth_mask(true);
            gl.disable(glow::BLEND);
            gl.front_face(glow::CCW);
            if frame.show_backfaces {
                gl.disable(glow::CULL_FACE);
            } else {
                gl.enable(glow::CULL_FACE);
                gl.cull_face(glow::BACK);
            }
            gl.uniform_3_f32(
                Some(&self.center),
                frame.camera.center[0],
                frame.camera.center[1],
                frame.camera.center[2],
            );
            gl.uniform_1_f32(Some(&self.scale), frame.camera.scale);
            gl.uniform_2_f32(Some(&self.angles), frame.camera.yaw, frame.camera.pitch);
            gl.uniform_2_f32(
                Some(&self.clip_scale),
                frame.camera.clip_scale[0],
                frame.camera.clip_scale[1],
            );
            gl.uniform_2_f32_slice(self.clip_offset.as_ref(), &frame.camera.clip_offset);
            gl.uniform_1_f32(Some(&self.depth_scale), frame.camera.depth_scale);
            gl.uniform_2_f32(
                Some(&self.depth_map),
                frame.camera.depth_map[0],
                frame.camera.depth_map[1],
            );
            gl.uniform_1_f32(Some(&self.perspective), frame.camera.perspective);
            match (frame.bones.as_ref(), &self.animated) {
                (Some(rows), Some(animated)) => {
                    gl.uniform_1_f32(Some(animated), 1.0);
                    if let Some(bones) = &self.bones {
                        gl.uniform_4_f32_slice(Some(bones), rows.as_flattened());
                    }
                }
                (None, Some(animated)) => gl.uniform_1_f32(Some(animated), 0.0),
                _ => {}
            }

            // The ground grid draws first, depth-tested and depth-written, so
            // the model correctly occludes the lines behind it and stands on
            // the ones in front.
            if frame.show_grid {
                self.slots[slot].sync_grid(gl, frame);
                let ModelGpuSlot {
                    grid_vertex_array,
                    grid_vertex_count,
                    grid_axis_start,
                    vertex_array,
                    ..
                } = self.slots[slot];
                if grid_vertex_count > 0 {
                    gl.bind_vertex_array(Some(grid_vertex_array));
                    if let Some(animated) = &self.animated {
                        gl.uniform_1_f32(Some(animated), 0.0);
                    }
                    gl.uniform_1_f32(Some(&self.unlit), 1.0);
                    self.bind_material(gl, None);
                    gl.line_width(1.0);
                    let flat = |gl: &glow::Context, location, [r, g, b]: [f32; 3]| {
                        gl.uniform_3_f32(Some(location), r, g, b);
                    };
                    // Minor lines a step off the clear color; the world X
                    // and Y axes in Blender's muted red and green.
                    flat(gl, &self.base_color, grid_line_color(frame.background));
                    gl.draw_arrays(glow::LINES, 0, grid_axis_start);
                    let axis_verts = grid_vertex_count - grid_axis_start;
                    if axis_verts >= 2 {
                        flat(gl, &self.base_color, [0.72, 0.42, 0.42]);
                        gl.draw_arrays(glow::LINES, grid_axis_start, 2);
                    }
                    if axis_verts >= 4 {
                        flat(gl, &self.base_color, [0.42, 0.62, 0.42]);
                        gl.draw_arrays(glow::LINES, grid_axis_start + 2, 2);
                    }
                    gl.bind_vertex_array(Some(vertex_array));
                    if frame.bones.is_some()
                        && let Some(animated) = &self.animated
                    {
                        gl.uniform_1_f32(Some(animated), 1.0);
                    }
                }
            }
        }
    }

    /// The slot's effect onsets: when each effect's scale came on.
    pub(in crate::app::model_preview) fn effect_onsets(
        &mut self,
        slot: usize,
    ) -> &mut effects::EffectOnsets {
        &mut self.slots[slot].simulations.effect_onsets
    }

    /// Bind the slot's model vertex array again.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn bind_slot_vertices(
        &self,
        gl: &glow::Context,
        slot: usize,
    ) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe { gl.bind_vertex_array(Some(self.slots[slot].vertex_array)) }
    }


    /// Whether this material's passes replace the preview's slots, with whether the model is camouflaged
    /// (`dx9_camo_on`, a walk of every material) worked out once by the
    /// caller.
    pub(in crate::app::model_preview) fn passes_replace_slots_when(
        &self,
        frame: &ModelGpuFrame,
        material: usize,
        camouflaged: bool,
    ) -> bool {
        (frame.game_shaders && self.gen3_material(frame, material).is_some())
            || self.dx9_replaces_slots_when(frame, material, camouflaged)
    }

    /// The slot's own draw of the visible batches, in the shared program:
    /// what a game's passes do not replace. `replaced` says, by material,
    /// which the calling game's own passes draw instead.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn draw_slot_batches(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
        replaced: &dyn Fn(&Self, usize) -> bool,
    ) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            self.draw_batches(
                gl,
                frame,
                BatchDraw {
                    replaced,
                    materials: Self::bound_materials(frame, &self.slots[slot].materials),
                    ..BatchDraw::flat(&frame.visible_batches, false)
                },
            )
        }
    }

    /// The wireframe over what shaded, in the shared program.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn draw_wireframe(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
    ) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            if frame.render_mode.draws_wireframe() {
                // The gen3 passes end on their own programs; the camera and
                // material uniforms below are the preview's.
                gl.use_program(Some(self.program));
                gl.bind_vertex_array(Some(self.slots[slot].vertex_array));
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                gl.line_width(1.0);
                gl.depth_func(glow::LEQUAL);
                gl.uniform_1_f32(Some(&self.unlit), 1.0);
                self.draw_batches(
                    gl,
                    frame,
                    BatchDraw {
                        materials: Self::bound_materials(frame, &self.slots[slot].materials),
                        ..BatchDraw::flat(&frame.visible_batches, true)
                    },
                );
                // The game's finish (sprites, bloom) runs next and does not
                // set the polygon mode itself; left at LINE it would draw
                // its quads as outlines.
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            }
        }
    }

    /// Collision and physics over the model, in their own colours: faces
    /// at half strength, so the model shows through, and solid 1px edges.
    /// Only the nearest surface draws, so a hull's far side does not double
    /// up, and the render mode's wireframe leaves them alone.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn draw_overlays(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
    ) {
        if frame.overlay_batches.is_empty() {
            return;
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.slots[slot].vertex_array));
            gl.enable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            // Faces sit a little behind their edges, so every edge wins
            // the depth test against its own face.
            gl.enable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_offset(1.0, 1.0);
            let draw = |core: &Self, wire: bool| {
                core.draw_batches(gl, frame, BatchDraw::flat(&frame.overlay_batches, wire));
            };
            // Depth first, so the faces below blend only where they are
            // nearest.
            gl.color_mask(false, false, false, false);
            gl.depth_func(glow::LESS);
            gl.depth_mask(true);
            draw(self, false);
            gl.color_mask(true, true, true, true);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(false);
            gl.enable(glow::BLEND);
            gl.blend_color(0.0, 0.0, 0.0, OVERLAY_FACE_OPACITY);
            gl.blend_func(glow::CONSTANT_ALPHA, glow::ONE_MINUS_CONSTANT_ALPHA);
            gl.uniform_1_f32(Some(&self.unlit), 0.0);
            draw(self, false);
            gl.disable(glow::BLEND);
            gl.disable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
            gl.line_width(1.0);
            gl.uniform_1_f32(Some(&self.unlit), 1.0);
            draw(self, true);
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            gl.depth_mask(true);
        }
    }

    /// The Material Editor's hovered material over the finished picture:
    /// its parts filled in see-through amber, with white edges. Drawn last,
    /// with the shared program, so it lies over every game's passes, its
    /// bloom and its sprites alike, and follows the skinning they do.
    ///
    /// It shows the material whole, wherever its parts are, as the rest of
    /// the model doesn't hide them: the depth it tests against is its own
    /// alone, laid afresh. Against the picture's, what showed would hang on
    /// the shading: the game's passes lay depth for some materials and not
    /// others (a gen3 frame keeps none for one its passes don't draw), so a
    /// Warthog's tyre core lit whole under Game Shaders and only at its
    /// treads, through its motion-blur shell, under Textured. Only its own
    /// nearest surface facing the camera fills, so its far side doesn't
    /// double up.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn draw_material_highlight(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
    ) {
        if frame.highlight.is_empty() {
            return;
        }
        // fixed: the editor's highlight reads the same over every background.
        let fill = Color32::from_rgb(255, 176, 32);
        let edge = Color32::from_rgb(255, 255, 255);
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.slots[slot].vertex_array));
            gl.enable(glow::DEPTH_TEST);
            // Faces turned away stay dark, as the model draws them: lit,
            // a part on the far side of the body would show through it.
            if frame.show_backfaces {
                gl.disable(glow::CULL_FACE);
            } else {
                gl.enable(glow::CULL_FACE);
                gl.cull_face(glow::BACK);
            }
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            // Its own depth alone: the frame's is finished with, and the
            // paint's scissor keeps the clear to the viewport.
            gl.depth_mask(true);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_offset(-1.0, -1.0);
            let draw = |core: &Self, wire: bool, color: Color32| {
                let batches = BatchDraw { fixed: Some(color), ..BatchDraw::flat(&frame.highlight, wire) };
                core.draw_batches(gl, frame, batches);
            };
            gl.color_mask(false, false, false, false);
            gl.depth_func(glow::LESS);
            gl.depth_mask(true);
            draw(self, false, fill);
            gl.color_mask(true, true, true, true);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(false);
            gl.enable(glow::BLEND);
            gl.blend_color(0.0, 0.0, 0.0, HIGHLIGHT_FILL_OPACITY);
            gl.blend_func(glow::CONSTANT_ALPHA, glow::ONE_MINUS_CONSTANT_ALPHA);
            gl.uniform_1_f32(Some(&self.unlit), 1.0);
            draw(self, false, fill);
            gl.disable(glow::BLEND);
            // Edges are lines, which the fill offset leaves where they are:
            // behind the depth laid above. Pulled further forward, they win.
            gl.enable(glow::POLYGON_OFFSET_LINE);
            gl.polygon_offset(-2.0, -2.0);
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
            gl.line_width(1.0);
            draw(self, true, edge);
            gl.disable(glow::POLYGON_OFFSET_LINE);
            gl.disable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            gl.depth_mask(true);
            gl.depth_func(glow::LESS);
        }
    }

    /// The frame's end: fill polygons again, `scene` copied to where the
    /// frame belonged, and nothing left bound.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn end_frame(&mut self, gl: &glow::Context, scene: Option<PostScope>) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            // Polygon mode is not reset by egui_glow's generic callback-state
            // restoration and would otherwise turn subsequent UI meshes into wireframes.
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            if let Some(scene) = scene {
                self.finish_scene(gl, &scene);
            }
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.use_program(None);
        }
    }

    /// A final composite's `view_scale` and `bloom_window`, for `program`.
    /// In a tile the zoom is left out and kept for the whole image.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn set_composite_window(
        &mut self,
        gl: &glow::Context,
        program: &crate::app::model_preview::gl::program::Linked,
        view_scale: f32,
    ) {
        let tiled = self.bloom_window != WHOLE_WINDOW;
        if tiled {
            self.tile_view_scale = view_scale;
        }
        // Looked up once for the program's life (`Linked`), not every composite.
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.uniform_1_f32(
                program.location(gl, "view_scale").as_ref(),
                if tiled { 1.0 } else { view_scale },
            );
            gl.uniform_4_f32_slice(program.location(gl, "bloom_window").as_ref(), &self.bloom_window);
        }
    }

    /// Whether a frame has flares, antennas, effects or particles to draw:
    /// any of its features that draw in the sprite pass.
    pub(in crate::app::model_preview) fn draws_object_sprites(
        &self,
        frame: &ModelGpuFrame,
    ) -> bool {
        frame.game_shaders
            && self.shaders_supported
            && frame.preview.any_feature(|list| list.draws_sprites())
    }

    /// The slot's uploaded maps, or none in a mode that draws without them.
    pub(super) fn bound_materials<'a>(
        frame: &ModelGpuFrame,
        uploaded: &'a [MaterialGlTextures],
    ) -> &'a [MaterialGlTextures] {
        if frame.textures.is_some() {
            uploaded
        } else {
            &[]
        }
    }

    /// With game shaders on, send the whole frame to the scene target. What it
    /// replaces is handed back for `finish_scene`.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn begin_scene(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
    ) -> Option<PostScope> {
        if !frame.game_shaders {
            return None;
        }
        if !self.shaders_supported {
            // The footer and the console already give the context.
            self.note("Game Shaders need desktop OpenGL 3.3 or later");
            return None;
        }
        if !self.gen3_supported
            && frame
                .textures
                .iter()
                .any(|textures| textures.iter().any(|texture| texture.gen3.is_some()))
        {
            self.note("Halo 3, ODST and Reach shaders need desktop OpenGL 4.1 or later");
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let state = PostScope::capture(crate::app::model_preview::gl::current::CurrentGl::assume_current(gl));
            let size = state.size();
            let texels = self.frame_texels;
            let fits = |scene: &SceneTarget| scene.size == size && scene.texels == texels;
            if self.scene.as_ref().is_none_or(|scene| !fits(scene)) {
                if let Some(old) = self.scene.take()
                    && let Some(evicted) = keep_sized(&mut self.spare_scenes, old)
                {
                    self.delete_scene(gl, evicted);
                }
                match take_sized(&mut self.spare_scenes, fits) {
                    Some(scene) => self.scene = Some(scene),
                    None => match SceneTarget::new(crate::app::model_preview::gl::current::CurrentGl::assume_current(gl), size[0], size[1], texels) {
                        Ok(scene) => self.scene = Some(scene),
                        Err(error) => self.note(format!("the scene target was not made: {error}")),
                    },
                }
            }
            let Some(scene) = &self.scene else {
                state.restore(crate::app::model_preview::gl::current::CurrentGl::assume_current(gl));
                return None;
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scene.framebuffer));
            gl.viewport(0, 0, size[0], size[1]);
            gl.disable(glow::SCISSOR_TEST);
            let [r, g, b] = frame.background;
            gl.clear_color(r, g, b, 1.0);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            Some(state)
        }
    }

    /// Delete a scene target no longer kept, with the gen3 targets made on
    /// its depth: GL may hand that renderbuffer's name to a new scene, and
    /// targets still holding it would then match a scene they are not
    /// attached to.
    unsafe fn delete_scene(&mut self, gl: &glow::Context, scene: SceneTarget) {
        let (stale, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.gen3_targets)
            .into_iter()
            .partition(|targets| targets.depth == scene.depth);
        self.gen3_targets = kept;
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            for targets in stale {
                targets.delete(gl);
            }
            scene.delete(gl);
        }
    }

    /// Copy the scene target to where the frame belonged, and put everything
    /// back.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn finish_scene(&self, gl: &glow::Context, state: &PostScope) {
        let Some(scene) = &self.scene else {
            return;
        };
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let [x, y, width, height] = state.viewport;
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(scene.framebuffer));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, state.framebuffer);
            if state.scissored {
                gl.enable(glow::SCISSOR_TEST);
            }
            gl.scissor(
                state.scissor[0],
                state.scissor[1],
                state.scissor[2],
                state.scissor[3],
            );
            gl.blit_framebuffer(
                0,
                0,
                scene.size[0],
                scene.size[1],
                x,
                y,
                x + width,
                y + height,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            state.restore(crate::app::model_preview::gl::current::CurrentGl::assume_current(gl));
        }
    }

    /// Bind one material's textures, and tell the shader which slots are live.
    ///
    /// A slot with no texture is flagged absent, which makes the shader skip
    /// it, and gets the 1x1 placeholder bound rather than nothing. Leaving
    /// the slot on texture 0 is legal GL, but macOS's driver checks every
    /// active sampler at each draw, whether or not the shader branch reads it,
    /// and logs "unit 0 GLD_TEXTURE_INDEX_2D is unloadable" for any batch
    /// without a base map. That includes every batch while the textures are
    /// still loading.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(super) unsafe fn bind_material(
        &self,
        gl: &glow::Context,
        material: Option<&MaterialGlTextures>,
    ) {
        let mut have = [0.0f32; SLOT_COUNT];
        let mut scales = [[1.0f32; 2]; SLOT_COUNT];
        for slot in ALL_SLOTS {
            let index = slot as usize;
            let texture = material.and_then(|material| material.textures[index]);
            have[index] = if texture.is_some() { 1.0 } else { 0.0 };
            if let Some(material) = material {
                scales[index] = material.uv_scales[index];
            }
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe {
                gl.active_texture(glow::TEXTURE0 + index as u32);
                gl.bind_texture(glow::TEXTURE_2D, texture.or(self.placeholder));
            }
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            if let Some(location) = &self.shaded {
                gl.uniform_1_f32(Some(location), if material.is_some() { 1.0 } else { 0.0 });
            }
            if let Some(location) = &self.have_a {
                gl.uniform_4_f32(Some(location), have[0], have[1], have[2], have[3]);
            }
            if let Some(location) = &self.have_b {
                gl.uniform_4_f32(Some(location), have[4], have[5], 0.0, 0.0);
            }
            for (location, [first, second]) in [
                (&self.uv_scale_a, [0, 1]),
                (&self.uv_scale_b, [2, 3]),
                (&self.uv_scale_c, [4, 5]),
            ] {
                if let Some(location) = location {
                    let ([a, b], [c, d]) = (scales[first], scales[second]);
                    gl.uniform_4_f32(Some(location), a, b, c, d);
                }
            }
            if let Some(location) = &self.detail {
                let detail = material.map(|material| material.detail).unwrap_or_default();
                let function = match detail.function {
                    DetailFunction::LinearBiasedMultiply => 0.0,
                    DetailFunction::BiasedMultiply => 1.0,
                    DetailFunction::Multiply => 2.0,
                    DetailFunction::BiasedAdd => 3.0,
                };
                let xbox = if detail.xbox_channel_order { 1.0 } else { 0.0 };
                gl.uniform_4_f32(Some(location), function, detail.mask as f32, xbox, 0.0);
            }
        }
    }

    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    unsafe fn draw_batches(&self, gl: &glow::Context, frame: &ModelGpuFrame, draw: BatchDraw<'_>) {
        let BatchDraw { batches, wire, fixed, replaced, materials } = draw;
        for &batch_index in batches {
            let Some(batch) = frame.preview.batches.get(batch_index) else {
                continue;
            };
            let Some((byte_offset, index_count)) = model_draw_range(
                batch.index_start,
                batch.index_count,
                frame.preview.indices.len(),
            ) else {
                continue;
            };
            let overlay = batch.flat_color.filter(|_| {
                matches!(batch.layer, ModelPreviewLayer::Collision | ModelPreviewLayer::Physics)
            });
            let color = if let Some(fixed) = fixed {
                fixed
            } else if let Some([r, g, b]) = overlay {
                Color32::from_rgb(r, g, b)
            } else if wire && background_is_dark(frame.background) {
                Color32::from_rgb(190, 205, 215)
            } else if wire {
                Color32::from_rgb(38, 55, 65)
            } else {
                batch
                    .flat_color
                    .map(|[r, g, b]| Color32::from_rgb(r, g, b))
                    .unwrap_or_else(|| material_color(batch.material_index))
            };
            // Passes draw after every opaque batch; see `draw_dx9_layer`.
            let index = batch.material_index as usize;
            if !wire && replaced(self, index) {
                continue;
            }
            // Lines are an outline alone, and hidden faces have one.
            let skip = match batch.outline {
                BatchOutline::Triangles => false,
                BatchOutline::Hidden => wire,
                BatchOutline::Lines => !wire,
            };
            if skip {
                continue;
            }
            let mode = if batch.outline == BatchOutline::Lines {
                glow::LINES
            } else {
                glow::TRIANGLES
            };
            // The wireframe pass draws flat on purpose, so it never binds a
            // texture — and neither does a batch whose material did not resolve.
            let material = (!wire)
                .then(|| materials.get(batch.material_index as usize))
                .flatten();
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe {
                self.bind_material(gl, material);
                gl.uniform_3_f32(
                    Some(&self.base_color),
                    color.r() as f32 / 255.0,
                    color.g() as f32 / 255.0,
                    color.b() as f32 / 255.0,
                );
                gl.draw_elements(mode, index_count, glow::UNSIGNED_INT, byte_offset);
            }
        }
    }
}

/// What one [`RenderCore::draw_batches`] call draws and how: the batches
/// (indices into the frame's preview batches), as the wireframe pass (flat,
/// untextured) or not, all in one `fixed` colour when given one, skipping
/// the materials `replaced` says a game pass draws instead, and binding
/// `materials`' textures.
#[derive(Clone, Copy)]
struct BatchDraw<'a> {
    batches: &'a [usize],
    wire: bool,
    fixed: Option<Color32>,
    replaced: &'a dyn Fn(&RenderCore, usize) -> bool,
    materials: &'a [MaterialGlTextures],
}

impl<'a> BatchDraw<'a> {
    /// `batches` in their own colours, none replaced and no textures bound.
    fn flat(batches: &'a [usize], wire: bool) -> Self {
        Self { batches, wire, fixed: None, replaced: &never_replaced, materials: &[] }
    }
}

/// [`BatchDraw::replaced`] for a draw no game pass takes over.
fn never_replaced(_: &RenderCore, _: usize) -> bool {
    false
}

/// How strongly collision and physics faces cover what is behind them.
pub(in crate::app::model_preview) const OVERLAY_FACE_OPACITY: f32 = 0.5;

/// How strongly the Material Editor's highlight covers the parts it lights.
pub(in crate::app::model_preview) const HIGHLIGHT_FILL_OPACITY: f32 = 0.45;

/// The context's version, renderer and vendor as the driver names them, and
/// its profile: what decides which of the games' shaders it can run.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
unsafe fn gl_context_description(gl: &glow::Context, version: &glow::Version) -> String {
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    let (renderer, vendor, glsl) = unsafe {
        (
            gl.get_parameter_string(glow::RENDERER),
            gl.get_parameter_string(glow::VENDOR),
            gl.get_parameter_string(glow::SHADING_LANGUAGE_VERSION),
        )
    };
    let profile = if version.is_embedded {
        "OpenGL ES"
    } else {
        "OpenGL"
    };
    format!(
        "{profile} {}.{} ({}), GLSL {glsl}, {renderer} by {vendor}",
        version.major, version.minor, version.vendor_info
    )
}

/// How many sizes of the frame-sized targets a context keeps: enough for a
/// few split tiles of different sizes, each drawn every frame.
pub(in crate::app::model_preview) const SIZED_TARGETS_KEPT: usize = 3;

/// Take the newest of `pool` that `fits`, if any does.
pub(in crate::app::model_preview) fn take_sized<T>(pool: &mut Vec<T>, fits: impl Fn(&T) -> bool) -> Option<T> {
    let index = pool.iter().rposition(fits)?;
    Some(pool.remove(index))
}

/// Keep `kept` as the newest of `pool`, and hand back the oldest when that
/// leaves more than [`SIZED_TARGETS_KEPT`], for the caller to delete.
pub(in crate::app::model_preview) fn keep_sized<T>(pool: &mut Vec<T>, kept: T) -> Option<T> {
    pool.push(kept);
    (pool.len() > SIZED_TARGETS_KEPT).then(|| pool.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_tile_sizes_drawn_in_turn_each_find_their_own_targets_kept() {
        // Tiles of 100 and 200 drawing in turn, as split views do: after the
        // first frame of each, neither has to make its targets again.
        let mut pool: Vec<[i32; 2]> = Vec::new();
        let mut made = 0;
        let mut current: Option<[i32; 2]> = None;
        for size in [[100, 100], [200, 200]].iter().cycle().take(10) {
            if current != Some(*size) {
                if let Some(old) = current.take() {
                    assert_eq!(keep_sized(&mut pool, old), None, "nothing evicted");
                }
                current = take_sized(&mut pool, |kept| kept == size).or_else(|| {
                    made += 1;
                    Some(*size)
                });
            }
        }
        assert_eq!(made, 2, "one set per size, not one per frame");
    }

    #[test]
    fn the_oldest_size_is_handed_back_once_more_are_kept_than_allowed() {
        let mut pool = Vec::new();
        for size in 0..SIZED_TARGETS_KEPT {
            assert_eq!(keep_sized(&mut pool, size), None);
        }
        assert_eq!(keep_sized(&mut pool, 99), Some(0), "the oldest goes");
        assert_eq!(take_sized(&mut pool, |size| *size == 0), None);
        assert_eq!(take_sized(&mut pool, |size| *size == 99), Some(99));
    }
}

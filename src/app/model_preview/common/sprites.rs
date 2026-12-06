//! What the dx9 and gen3 sprite passes share: the sprite program set up, one
//! quad drawn through it, the effect simulations advanced once a frame,
//! antennas, a particle system through the particle program, and the state
//! put back after.

pub(in crate::app::model_preview) use blam_tags::render_method::GlobalSortLayer;
use eframe::glow::{self, HasContext as _};

use super::super::particles::{
    ParticleDraw, ParticleGl, ParticleLight, ParticleMaps, SimFrame, gen3_particle_gl, particle_floats,
};

use super::super::gl::buffer::slice_bytes;

use super::super::gl::target::copy_frame;

use super::super::common::lazy::Tried;
use super::super::common::sprite_gl::{SpriteGl, link_sprite_gl};

use super::super::gl::pass_state::{PassState, TextureUnit};
use super::super::{
    ModelGpuCamera, ModelGpuFrame, ModelGpuSlot, RenderCore, antennas, clip_position, gen3, gl,
    particles,
};
use super::view::ViewFrame;
use super::super::renderer::SlotSimulations;
use crate::app::model_preview::common;

impl RenderCore {
    /// Link the sprite and particle programs on first use, bring the slot's
    /// sprite maps up to date, and set the sprite program's state for a
    /// frame that does or doesn't draw to the gen3 target (`gen3`,
    /// [`RenderCore::gen3_draws`]). The sprite program, or `None` with none.
    ///
    /// Borrows only the fields it sets up, so the caller keeps the program
    /// while it draws through the slot and the rest of the core. `particles`
    /// is the particle programs and the notes ([`RenderCore::notes`]) that
    /// say why they could not be set up, each frame they are missing.
    pub(in crate::app::model_preview) unsafe fn begin_sprites<'core>(
        sprite_gl: &'core mut Tried<SpriteGl>,
        particles: (&mut Tried<ParticleGl>, &mut Vec<String>),
        uploaded: &mut ModelGpuSlot,
        program: glow::NativeProgram,
        gen3: bool,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
    ) -> Option<&'core SpriteGl> {
        let (particle_gl, notes) = particles;
        unsafe {
            sprite_gl.get_or_try(|| link_sprite_gl(gl, program))?;
            if frame.preview.any_feature(|list| list.draws_particles())
                && let Err(why) = particle_gl.get_or_explain(|| gen3_particle_gl(gl, program))
            {
                super::super::renderer::note_once(notes, why);
            }
            uploaded.sync_sprite_textures(gl, frame);
            Self::sprite_state(sprite_gl, gen3, gl)
        }
    }

    /// The sprite program's state alone, for a pass that put other state in
    /// between (the particles) after `begin_sprites` already linked the
    /// programs and synced the maps this frame. `gen3` is whether the gen3
    /// target is drawn to ([`RenderCore::gen3_draws`]). The sprite program,
    /// or `None` with none linked.
    pub(in crate::app::model_preview) unsafe fn sprite_state<'core>(
        sprite_gl: &'core Tried<SpriteGl>,
        gen3: bool,
        gl: &glow::Context,
    ) -> Option<&'core SpriteGl> {
        unsafe {
            let flares = sprite_gl.made()?;
            sprite_program_state(flares).apply(gl);
            gl.uniform_1_i32(flares.map.as_ref(), 0);
            sprite_blending_state(gen3).apply(gl);
            // Plain color times map, not what the last flare left set.
            gl.uniform_1_f32(flares.highlight.as_ref(), -1.0);
            gl.uniform_2_f32(flares.tint.as_ref(), 0.0, 0.0);
            Some(flares)
        }
    }

    /// The state the model's own drawing expects back after a frame's last
    /// sprites, and the next frame's simulations let step again.
    pub(in crate::app::model_preview) unsafe fn end_sprites(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
    ) {
        unsafe {
            self.sprites_advanced = false;
            after_sprites_state(
                frame.show_backfaces,
                self.program,
                self.slots[slot].vertex_array,
            )
            .apply(gl);
        }
    }
}

/// The sprite program bound, its quad's buffer and the first map unit with it.
fn sprite_program_state(flares: &SpriteGl) -> PassState {
    PassState::new()
        .use_program(flares.program)
        .bind_vertex_array(flares.vertex_array)
        .bind_buffer(glow::ARRAY_BUFFER, flares.buffer)
        .active_texture(TextureUnit(0))
}

/// How sprites blend over the model: tested against its depth, not
/// writing it, both sides drawn.
fn sprite_blending_state(gen3: bool) -> PassState {
    let state = PassState::new()
        .enable(glow::BLEND)
        .blend_equation(glow::FUNC_ADD)
        .color_mask([true, true, true, false])
        // Effects test against the model's depth, as the transparent passes
        // do. Bloom leaves the test off, so it's switched on here.
        .enable(glow::DEPTH_TEST)
        .depth_mask(false)
        .depth_func(glow::LEQUAL)
        .disable(glow::CULL_FACE)
        // `global_shader_effect_alpha_blended`, among the model's depth.
        .blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
    if !gen3 {
        return state;
    }
    // Halo 3's target is composited over the background by its alpha, so
    // what covers it has to say so.
    state
        .color_mask([true, true, true, true])
        .blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        )
}

/// What the model's own drawing expects back after the sprites: depth
/// written and tested, blending off, its program and vertices bound.
fn after_sprites_state(
    show_backfaces: bool,
    program: glow::NativeProgram,
    vertex_array: glow::NativeVertexArray,
) -> PassState {
    PassState::new()
        .color_mask([true, true, true, true])
        .depth_mask(true)
        .depth_func(glow::LEQUAL)
        .enable(glow::DEPTH_TEST)
        // Sprites draw both sides; what comes after (bloom's masks) culls as
        // the model does.
        .culling_unless(show_backfaces)
        .disable(glow::BLEND)
        .bind_texture(glow::TEXTURE_2D, None)
        .use_program(program)
        .bind_vertex_array(vertex_array)
}

/// The lens flares' additive blend, through the sprite program, with a map
/// bound before any flare binds its own.
fn flares_state(flares: &SpriteGl, placeholder: Option<glow::NativeTexture>) -> PassState {
    PassState::new()
        .use_program(flares.program)
        .bind_vertex_array(flares.vertex_array)
        .bind_buffer(glow::ARRAY_BUFFER, flares.buffer)
        .active_texture(TextureUnit(0))
        // The occlusion tests draw with this program too, before any sprite
        // binds a map; an unbound sampler makes drivers complain.
        .bind_texture(glow::TEXTURE_2D, placeholder)
        .color_mask([true, true, true, false])
        .blend_equation(glow::FUNC_ADD)
        .blend_func(glow::SRC_ALPHA, glow::ONE)
}

/// One quad through the sprite program: its corners, each a place and a map
/// coordinate, taken to clip space and drawn in `color`.
pub(in crate::app::model_preview) unsafe fn draw_sprite_quad(
    gl: &glow::Context,
    flares: &SpriteGl,
    camera: &ModelGpuCamera,
    corners: [[f32; 5]; 4],
    [red, green, blue, alpha]: [f32; 4],
) {
    unsafe {
        let vertices = corners.map(|[x, y, z, u, v]| {
            let [a, b, c, d] = clip_position(camera, [x, y, z]);
            [a, b, c, d, u, v]
        });
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            slice_bytes(&vertices),
            glow::STREAM_DRAW,
        );
        gl.uniform_4_f32(flares.color.as_ref(), red, green, blue, alpha);
        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
    }
}

/// The mean of a quad's four corner colours: what it draws in where the
/// driver gave no per-corner vertex array.
pub(in crate::app::model_preview) fn mean_color(colors: &[[f32; 4]; 4]) -> [f32; 4] {
    std::array::from_fn(|channel| colors.iter().map(|color| color[channel]).sum::<f32>() * 0.25)
}

/// A quad's corners, each a place and a map coordinate, taken to clip space
/// by `clip`, each with its own colour: the per-corner sprite stream.
fn colored_vertices(
    corners: [[f32; 5]; 4],
    colors: [[f32; 4]; 4],
    clip: impl Fn([f32; 3]) -> [f32; 4],
) -> [[f32; 10]; 4] {
    std::array::from_fn(|at| {
        let [x, y, z, u, v] = corners[at];
        let [a, b, c, d] = clip([x, y, z]);
        let [red, green, blue, alpha] = colors[at];
        [a, b, c, d, u, v, red, green, blue, alpha]
    })
}

/// [`draw_sprite_quad`] with a colour at each corner, which the quad blends
/// between: Halo 2's contrails, whose vertex builder writes one per vertex.
/// The sprite program's other draws keep their one colour; it is put back
/// to them after.
///
/// # Safety
///
/// The context must be current on this thread, the sprite program in use
/// with its buffer bound, as for [`draw_sprite_quad`].
pub(in crate::app::model_preview) unsafe fn draw_sprite_quad_colored(
    gl: &glow::Context,
    flares: &SpriteGl,
    camera: &ModelGpuCamera,
    corners: [[f32; 5]; 4],
    colors: [[f32; 4]; 4],
) {
    let Some(colored) = flares.colored_vertex_array else {
        // SAFETY: as this fn's contract.
        unsafe { draw_sprite_quad(gl, flares, camera, corners, mean_color(&colors)) };
        return;
    };
    let vertices = colored_vertices(corners, colors, |place| clip_position(camera, place));
    // SAFETY: as this fn's contract.
    unsafe {
        gl.bind_vertex_array(Some(colored));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, slice_bytes(&vertices), glow::STREAM_DRAW);
        gl.uniform_4_f32(flares.color.as_ref(), 1.0, 1.0, 1.0, 1.0);
        gl.uniform_1_i32(flares.vertex_color.as_ref(), 1);
        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        gl.uniform_1_i32(flares.vertex_color.as_ref(), 0);
        gl.bind_vertex_array(Some(flares.vertex_array));
    }
}

/// The sprites' simulations, stepped once a frame by whichever pass draws
/// first; `advanced` says whether one has.
pub(in crate::app::model_preview) fn advance_sprite_simulations(
    uploaded: &mut ModelGpuSlot,
    frame: &ModelGpuFrame,
    bones: Option<&[[f32; 4]]>,
    view: &ViewFrame,
    advanced: &mut bool,
) {
    if std::mem::replace(advanced, true) {
        return;
    }
    let ground = uploaded.particle_ground;
    let simulations = &mut uploaded.simulations;
    advance_particles(simulations, ground, frame, bones, view);
    advance_cheap_particles(simulations, frame, bones, view);
    advance_strips(simulations, frame, bones, view);
}

/// The frame's clock for a simulation stepped to `frame`, seen from `view`.
fn sim_frame<'a>(frame: &ModelGpuFrame, bones: Option<&'a [[f32; 4]]>, view: &ViewFrame) -> SimFrame<'a> {
    SimFrame {
        bones,
        eye: view.eye,
        time: frame.time,
        load: frame.geometry_id,
    }
}

/// Halo 2's and the gen3 games' particle systems stepped to `frame`, landing
/// on `ground`: [`advance_sprite_simulations`]'s first part, which the
/// frame-cost harness times on its own.
pub(in crate::app::model_preview) fn advance_particles(
    simulations: &mut SlotSimulations,
    ground: f32,
    frame: &ModelGpuFrame,
    bones: Option<&[[f32; 4]]>,
    view: &ViewFrame,
) {
    if frame.preview.particles.is_empty() {
        return;
    }
    let values = |object: u8| frame.function_values_of_object(object);
    simulations.particles.advance(
        &frame.preview.particles,
        values,
        &mut simulations.effect_onsets,
        sim_frame(frame, bones, view),
        ground,
    );
}

/// Reach's and Halo 4's cheap particles stepped to `frame`, those under
/// hidden regions left out: [`advance_sprite_simulations`]' second part.
pub(in crate::app::model_preview) fn advance_cheap_particles(
    simulations: &mut SlotSimulations,
    frame: &ModelGpuFrame,
    bones: Option<&[[f32; 4]]>,
    view: &ViewFrame,
) {
    if frame.preview.gen3.cheap_emitters.is_empty() {
        return;
    }
    let values = |object: u8| frame.function_values_of_object(object);
    simulations.cheap.advance(
        &frame.preview.gen3.cheap_emitters,
        frame.shown.list(super::features::paths::GEN3_CHEAP_EMITTERS),
        values,
        &mut simulations.effect_onsets,
        sim_frame(frame, bones, view),
    );
}

/// The gen3 strips stepped to `frame`, along the particles' tracks:
/// [`advance_sprite_simulations`]' last part, after the particles.
pub(in crate::app::model_preview) fn advance_strips(
    simulations: &mut SlotSimulations,
    frame: &ModelGpuFrame,
    bones: Option<&[[f32; 4]]>,
    view: &ViewFrame,
) {
    if frame.preview.gen3.strips.is_empty() {
        return;
    }
    let values = |object: u8| frame.function_values_of_object(object);
    let (systems, particles) = (&frame.preview.particles, &simulations.particles);
    let tracks = |strip: &std::sync::Arc<gen3::effects::strips::Gen3StripAt>| -> Vec<(u64, [f32; 3])> {
        particles
            .tracks_of(systems, strip)
            .into_iter()
            .map(|track| (track.id, track.place))
            .collect()
    };
    simulations.strips.advance(
        &frame.preview.gen3.strips,
        values,
        &mut simulations.effect_onsets,
        tracks,
        sim_frame(frame, bones, view),
    );
}

/// The frame's antennas: Halo 2's and Halo 3's, and Reach's and Halo 4's,
/// each a strip of quads.
pub(in crate::app::model_preview) unsafe fn draw_antennas(
    gl: &glow::Context,
    flares: &SpriteGl,
    springs: &mut antennas::spring::AntennaSprings,
    textures: &[Option<glow::NativeTexture>],
    frame: &ModelGpuFrame,
    view: &ViewFrame,
    gen3: bool,
) {
    // Posed by the frame's skinning rows.
    let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
    unsafe {
        // Antennas are depth tested as well: `antenna_render_proper`
        // draws as a transparent group, tested and not written.
        if gen3 {
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
        } else {
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        }
        gl.color_mask(true, true, true, gen3);
        let tips = springs.advance(&frame.preview.antennas, bones, frame.time, frame.geometry_id);
        for (quads, texture, spring) in antenna_quads(frame, textures, bones, view, &tips) {
            if spring {
                // `draw_textured_transparent_quad`'s blend mode 3: source
                // alpha over its inverse, which Xenon sets for color alone;
                // alpha is taken to blend the same. [inferred] Its
                // `transparent` shader writes color times map with no
                // exposure on it, into the lit target the composite
                // brings up by `REACH_DARK_MULTIPLIER`; that it shows at
                // eight times the tag's color follows the code, and is
                // not checked against a capture. [inferred]
                gen3::pipeline::gen3_set_blend(gl, gen3::shaders::Gen3Blend::AlphaBlend);
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for quad in quads {
                draw_sprite_quad(gl, flares, &frame.camera, quad.corners, quad.color);
            }
        }
    }
}

/// What a particle system draws with through the particle program.
pub(in crate::app::model_preview) struct ParticleTargets<'a> {
    /// The map an unmapped stage samples.
    pub(in crate::app::model_preview) no_map: Option<glow::NativeTexture>,
    /// The scene's depth, for the soft fade.
    pub(in crate::app::model_preview) depth_copy: Option<glow::NativeTexture>,
    /// Where Halo 2's distortion copies the frame.
    pub(in crate::app::model_preview) distortion_copy: &'a mut Option<gl::target::ColorTarget>,
    /// What Reach's area screen effects do to the exposure.
    pub(in crate::app::model_preview) stops: f32,
}

/// System `index` through the particle program, from its simulation: Halo
/// 2's, Halo 3's and Reach's.
// `ParticleTargets` is a bundle of `&mut` borrows, moved in for the call.
#[allow(clippy::needless_pass_by_value)]
pub(in crate::app::model_preview) unsafe fn draw_particle_system(
    gl: &glow::Context,
    particles: &ParticleGl,
    uploaded: &mut ModelGpuSlot,
    frame: &ModelGpuFrame,
    index: usize,
    view: &ViewFrame,
    targets: ParticleTargets<'_>,
) {
    unsafe {
        let system = &frame.preview.particles[index];
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let camera = &frame.camera;
        let values = frame.function_values_of_object(system.object);
        let lighting = gen3::pipeline::gen3_lighting_constants(frame);
        let onset = uploaded.simulations.effect_onsets.of(
            system.object,
            system.scale_name(),
            values,
            frame.time,
        );
        let drawn = uploaded.simulations.particles.vertices(
            index,
            system,
            ParticleDraw {
                values,
                bones,
                view,
                lighting: &lighting,
                time: frame.time,
                onset,
                stops: targets.stops,
            },
        );
        if drawn.is_empty() {
            return;
        }
        let vertices = particle_floats(camera, &drawn);
        let mut textures = uploaded
            .particle_textures
            .get(index)
            .copied()
            .unwrap_or_default();
        if system.look.shader.albedo == particles::ParticleAlbedo::FrameDistortion {
            // `sub_915630`: before a pass that reads `GLOBAL particle
            // distortion`, the frame as it stands is copied there.
            textures[2] = copy_frame(gl, targets.distortion_copy);
        }
        particles.draw(
            gl,
            &system.look.shader,
            &vertices,
            ParticleMaps {
                stages: textures,
                no_map: targets.no_map,
                depth: targets.depth_copy,
            },
            camera,
            ParticleLight {
                lighting: &lighting,
                stops: targets.stops,
            },
        );
    }
}

/// The sprite program again, for lens flares, which add.
pub(in crate::app::model_preview) unsafe fn begin_flares(
    gl: &glow::Context,
    flares: &SpriteGl,
    placeholder: Option<glow::NativeTexture>,
) {
    unsafe { flares_state(flares, placeholder).apply(gl) }
}

/// One antenna sprite's corners, in strip order, with texture coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AntennaQuad {
    pub(crate) corners: [[f32; 5]; 4],
    pub(crate) color: [f32; 4],
}

/// A screen-facing quad's two axes, turned by `cos` and `sin` in the view's
/// plane: its side (the view's right at no turn) and its lift (the view's up).
pub(in crate::app::model_preview) fn screen_axes(
    cos: f32,
    sin: f32,
    view: &super::view::ViewFrame,
) -> ([f32; 3], [f32; 3]) {
    let side = std::array::from_fn(|axis| view.right[axis] * cos + view.up[axis] * sin);
    let lift = std::array::from_fn(|axis| view.up[axis] * cos - view.right[axis] * sin);
    (side, lift)
}

/// A quad about `center`, `half[0]` along `side` and `half[1]` along `lift`
/// each way, its map across it from the top left, in `color`.
pub(in crate::app::model_preview) fn facing_quad(
    center: [f32; 3],
    side: [f32; 3],
    lift: [f32; 3],
    half: [f32; 2],
    color: [f32; 4],
) -> AntennaQuad {
    let corner = |x: f32, y: f32, u: f32, v: f32| -> [f32; 5] {
        let [a, b, c] = std::array::from_fn(|axis| {
            center[axis] + side[axis] * x * half[0] + lift[axis] * y * half[1]
        });
        [a, b, c, u, v]
    };
    AntennaQuad {
        corners: [
            corner(-1.0, 1.0, 0.0, 0.0),
            corner(1.0, 1.0, 1.0, 0.0),
            corner(-1.0, -1.0, 0.0, 1.0),
            corner(1.0, -1.0, 1.0, 1.0),
        ],
        color,
    }
}

/// A distance to sort by, far first, that puts `sort layer` before it:
/// each layer past `invalid` (what an opaque material carries) a span
/// nearer, so a later layer draws after however far it lies.
pub(in crate::app::model_preview) fn layered_distance(layer: GlobalSortLayer, distance: f32) -> f32 {
    distance - f32::from(layer as i8) * SORT_LAYER_SPAN
}

/// The sort layer a baked material's number names
/// (`global_sort_layer_enum_defintion`, by the engine's typed enum); a
/// number past the enum is `normal`, as an unset layer is.
pub(in crate::app::model_preview) fn numbered_sort_layer(number: u8) -> GlobalSortLayer {
    [
        GlobalSortLayer::Invalid,
        GlobalSortLayer::PrePass,
        GlobalSortLayer::Normal,
        GlobalSortLayer::PostPass,
    ]
    .into_iter()
    .find(|layer| *layer as i8 as u8 == number)
        .unwrap_or(GlobalSortLayer::Normal)
}

/// A baked material's sort layer as Halo 4's tracers and light volumes
/// take it: held within pre-pass to post-pass.
pub(in crate::app::model_preview) fn numbered_sort_layer_clamped(number: u8) -> GlobalSortLayer {
    numbered_sort_layer(number).clamp(GlobalSortLayer::PrePass, GlobalSortLayer::PostPass)
}

/// More than any preview is deep.
const SORT_LAYER_SPAN: f32 = 1e6;

/// Halo 2's, 3's and Reach's antennas, whose maps follow Halo CE's in the
/// slot's, each with whether it is Reach's; Reach's far ends are at `tips`.
/// Those on a permutation not shown are left out.
pub(in crate::app::model_preview) fn antenna_quads(
    frame: &ModelGpuFrame,
    textures: &[Option<glow::NativeTexture>],
    bones: Option<&[[f32; 4]]>,
    view: &common::view::ViewFrame,
    tips: &[Option<[f32; 3]>],
) -> Vec<(
    Vec<crate::app::model_preview::common::sprites::AntennaQuad>,
    glow::NativeTexture,
    bool,
)> {
    let preview = &frame.preview;
    preview
        .antennas
        .iter()
        .zip(textures)
        .enumerate()
        .filter(|(index, _)| frame.shown.is(common::features::paths::ANTENNAS, *index))
        .filter_map(|(index, (antenna, texture))| {
            let tip = tips.get(index).copied().flatten();
            Some((
                antenna.quads(bones, view, tip),
                (*texture)?,
                antenna.has_spring(),
            ))
        })
        .collect()
}

#[cfg(test)]
mod layer_tests {
    use super::{GlobalSortLayer, layered_distance, numbered_sort_layer, numbered_sort_layer_clamped};

    #[test]
    fn a_later_layer_draws_after_however_far_it_lies() {
        let far_post = layered_distance(GlobalSortLayer::PostPass, 500.0);
        let near_normal = layered_distance(GlobalSortLayer::Normal, 1.0);
        assert!(far_post < near_normal);
        assert!(
            layered_distance(GlobalSortLayer::Normal, 5.0) > layered_distance(GlobalSortLayer::Normal, 1.0)
        );
        assert_eq!(layered_distance(GlobalSortLayer::Invalid, 5.0), 5.0, "an opaque material sits at its distance");
    }

    /// A baked layer's number names the engine's option of that number;
    /// Halo 4's tracers and volumes hold it within pre-pass to post-pass
    /// (WP19b-18: the layer typed, not carried as 1, 2, 3).
    /// Each corner of a per-corner quad carries its own colour after its
    /// clip place and map coordinate, in the corners' order (WP15-a-S5-01).
    #[test]
    fn each_corner_carries_its_own_colour() {
        use super::colored_vertices;
        let corners = [[0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 1.0, 0.0], [0.0, 1.0, 0.0, 0.0, 1.0], [1.0, 1.0, 0.0, 1.0, 1.0]];
        let colors = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 1.0], [1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 1.0]];
        let vertices = colored_vertices(corners, colors, |[x, y, z]| [x, y, z, 1.0]);
        for at in 0..4 {
            assert_eq!(vertices[at][..4], [corners[at][0], corners[at][1], 0.0, 1.0]);
            assert_eq!(vertices[at][4..6], corners[at][3..]);
            assert_eq!(vertices[at][6..], colors[at]);
        }
        assert_eq!(super::mean_color(&colors), [0.5, 0.5, 0.0, 0.5]);
    }

    #[test]
    fn a_baked_layer_number_names_its_option() {
        assert_eq!(numbered_sort_layer(0), GlobalSortLayer::Invalid);
        assert_eq!(numbered_sort_layer(1), GlobalSortLayer::PrePass);
        assert_eq!(numbered_sort_layer(2), GlobalSortLayer::Normal);
        assert_eq!(numbered_sort_layer(3), GlobalSortLayer::PostPass);
        assert_eq!(numbered_sort_layer(9), GlobalSortLayer::Normal);
        assert_eq!(numbered_sort_layer_clamped(0), GlobalSortLayer::PrePass);
        assert_eq!(numbered_sort_layer_clamped(3), GlobalSortLayer::PostPass);
    }
}

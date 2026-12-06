//! Halo CE's sorted transparents: the model's transparent parts and its
//! effects' sprite groups, far to near, as `render_transparent_geometry` has them.

use crate::app::model_preview::dx9::draw::Dx9Batches;
use crate::app::model_preview::common::sprite_gl::link_sprite_gl;
use crate::app::model_preview::common::view::camera_view_frame;
use crate::app::model_preview::dx9::binds::Dx9Binds;
use crate::app::model_preview::dx9::passes::Dx9Layer;
use crate::app::model_preview::gl::pass_state::{PassState, TextureUnit};
use crate::app::model_preview::{frame::ModelGpuFrame, renderer::RenderCore, common};
use super::effect_gl::CeEffectGl;
use super::sprites::{CeGroup, ce_groups, ce_has_groups, ce_z_sort, draw_ce_group};
use crate::app::model_preview::ce;
use crate::app::model_preview::common::lazy::Tried;
use eframe::glow;

/// Halo CE's transparents as `rasterizer_transparent_geometry_draw` draws
/// them: the model's transparent parts and the effects' groups in one sort
/// by `z_sort`, far to near, each part from its centroid on its node.
pub(in crate::app::model_preview) unsafe fn draw_ce_transparents(
    core: &mut RenderCore,
    gl: &glow::Context,
    frame: &ModelGpuFrame,
    slot: usize,
    ce: &mut ce::slot::CeSlot,
    effect_gl: &mut Tried<CeEffectGl>,
    own: &dyn Dx9Binds,
) {
    enum Transparent {
        Part(usize),
        Group(CeGroup),
    }
    unsafe {
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let mut groups = Vec::new();
        if core.draws_object_sprites(frame) && ce_has_groups(&frame.preview) {
            let program = core.program;
            core.sprite_gl.get_or_try(|| link_sprite_gl(gl, program));
            core.slots[slot].sync_sprite_textures(gl, frame);
            groups = ce_groups(gl, ce, frame, bones, &view);
        }
        let points = &core.slots[slot].sort_points;
        let parts = frame.visible_batches.iter().map(|&index| {
            let place = frame
                .preview
                .batches
                .get(index)
                .and_then(|batch| batch.sort_position);
            let point = match place {
                Some(sort) => common::view::posed_on(sort.node, sort.point, [0.0; 3], bones).0,
                None => points.get(index).map_or(frame.camera.center, |(point, _)| *point),
            };
            (ce_z_sort(&view, point, false), Transparent::Part(index))
        });
        let groups = groups
            .into_iter()
            .map(|group| (group.z_sort, Transparent::Group(group)));
        let mut sorted: Vec<_> = parts.chain(groups).collect();
        sorted.sort_by(|(a, _), (b, _)| a.total_cmp(b));
        let vertex_array = core.slots[slot].vertex_array;
        for (_, transparent) in sorted {
            match transparent {
                Transparent::Part(index) => {
                    // What the passes take as theirs: the model's vertices
                    // and the frame's culling.
                    PassState::new()
                        .bind_vertex_array(vertex_array)
                        .culling_unless(frame.show_backfaces)
                        .apply(gl);
                    core.draw_dx9_layer(
                        gl,
                        Dx9Batches { frame, slot, order: &[index] },
                        Dx9Layer::Transparent,
                        None,
                        own,
                    );
                }
                Transparent::Group(group) => {
                    let Some(flares) = core.sprite_gl.made() else {
                        continue;
                    };
                    draw_ce_group(
                        gl,
                        effect_gl,
                        core.program,
                        flares,
                        ce,
                        &frame.camera,
                        group,
                    );
                }
            }
        }
        after_transparents(core.program, vertex_array, frame.show_backfaces).apply(gl);
    }
}

/// The state the transparents hand back, as the passes leave it: the main
/// program and the model's vertices, no blending, the depth tested nearer
/// and written, every channel written, unit 0 active, and culling as the
/// model shows its back faces.
fn after_transparents(
    program: glow::NativeProgram,
    vertex_array: glow::NativeVertexArray,
    show_backfaces: bool,
) -> PassState {
    PassState::new()
        .use_program(program)
        .bind_vertex_array(vertex_array)
        .disable(glow::BLEND)
        .blend_equation(glow::FUNC_ADD)
        .enable(glow::DEPTH_TEST)
        .depth_func(glow::LESS)
        .depth_mask(true)
        .color_mask([true; 4])
        .active_texture(TextureUnit(0))
        .culling_unless(show_backfaces)
}

//! The pipeline's stages: the frame begun, the albedo and transparent passes, camo and the shield.
use super::FrameSlot;

use crate::app::model_preview::{
    common::camera::DEPTH_UNITS, frame::ModelGpuFrame, renderer::RenderCore,
    data::RenderModelPreviewBatch, functions,
};
use super::blend::{
    DECAL_DEPTH_BIAS, DECAL_SLOPE_BIAS, after_camo_state, after_transparents_state,
    blended_material_state, camo_state, gen3_set_blend, gen3_set_cull,
};
use super::sort::batch_distance;
use super::targets::Gen3Targets;
use super::uniforms::{camera_to_world, set_value, view_matrix, view_projection};
use super::{
    Gen3Animation, Gen3Batch, Gen3BatchRef, Gen3Blend, Gen3Cx, Gen3Dialect, Gen3Game, Gen3Material, Gen3Pass,
    Gen3ObjectShield, Gen3ShieldSettings, Gen3State, Gen3Value, SpriteStage, TextureKind,
    camera_view_frame, layered_distance, model_draw_range,
};
use crate::app::model_preview::decorators::{DecoratorBuffers, decorator_value};
use crate::app::model_preview::gen3;
use crate::app::model_preview::common::view::ViewFrame;
use crate::app::model_preview::gen3::state::PassValues;
use crate::app::model_preview::gl::blit::blit_depth;
use crate::app::model_preview::gl::pass_state::{PassState, TextureUnit};
use crate::app::model_preview::gl::program::Linked;
use crate::app::model_preview::gl::screen::screen_program;
use crate::app::model_preview::renderer::{keep_sized, take_sized};
use eframe::glow;
use eframe::glow::HasContext as _;
use std::sync::Arc;

const CAMO_BLOOM_FRAGMENT: &str = include_str!("shaders/camo_bloom.frag");

/// `_transparent_sort_layer_normal`, as `gen3_sort_layer` reads it: the
/// layer `submit_object_hierarchy_for_special_traits_recursive` (halo3.dll
/// 0x1806E2DA0; Ares `render/render_objects.cpp` 842) adds camo at.
const CAMO_SORT_LAYER: crate::app::model_preview::common::sprites::GlobalSortLayer = crate::app::model_preview::common::sprites::GlobalSortLayer::Normal;

/// Where the camo element sorts along the view: at the object's origin,
/// the `parent_origin` it hands `c_transparency_renderer::add_element`. The
/// preview's object stands at the model's origin.
pub(super) fn camo_sort_distance(view: &ViewFrame) -> f64 {
    let distance = (0..3).map(|axis| -view.eye[axis] * view.forward[axis]).sum();
    layered_distance(CAMO_SORT_LAYER, distance)
}

/// One element of the blended sort: a part, with what it draws, or the camo.
pub(super) enum Transparent<P> {
    Part(P),
    Camo,
}

/// `items` far to near, as `c_transparency_renderer` draws them; ties keep
/// the order given.
pub(super) fn far_to_near<T>(items: &mut [(f64, T)]) {
    items.sort_by(|(a, _), (b, _)| b.total_cmp(a));
}

/// The frame's camo, asked of the game ahead of the sort it joins: whether
/// it draws opaque, and the pass values the game set for it.
pub(super) struct Gen3Camo {
    opaque: bool,
    values: PassValues,
}

/// The object function values behind the shield's two quantities.
pub(in crate::app::model_preview) const SHIELD_DAMAGE: &str = "current_shield_damage";

pub(in crate::app::model_preview) const OVERSHIELD: &str = "object_overshield_amount";

/// The shield damage and overshield bytes `render_object_get_object_values`
/// (halo3.dll 0x1805757F0; Ares `visibility/visibility_render_objects.cpp`
/// 485-509) keeps for a render: the damage clamped to a fraction, and
/// `compress_overshield_amount`'s fifth of the overshield (`render_interface.inl`
/// 22-29), each times 255 and truncated. Only a unit (`_object_mask_unit`:
/// biped, vehicle, giant) keeps them; any other object's are 0.
fn shield_bytes(
    values: Option<&functions::FunctionValues>,
    object: Option<&Gen3ObjectShield>,
) -> [u8; 2] {
    if object.is_some_and(|object| !object.unit) {
        return [0, 0];
    }
    let reading = |name| {
        values
            .and_then(|values| values.get(name))
            .copied()
            .unwrap_or(0.0)
    };
    let byte = |fraction: f32| (fraction.clamp(0.0, 1.0) * 255.0) as u8;
    [byte(reading(SHIELD_DAMAGE)), byte(reading(OVERSHIELD) / 5.0)]
}

/// Whether the shield is showing, whose plasma scrolls with game time, as
/// `submit_object_hierarchy_for_special_traits_recursive` (Ares
/// `render_objects.cpp` 790-793, 919-922) submits it: damage on an object
/// whose own model has `has shield impact effect`, or any overshield. With no
/// `object` rule (a game that does not gate per object), either byte.
pub(in crate::app::model_preview) fn gen3_shield_showing(
    values: Option<&functions::FunctionValues>,
    object: Option<&Gen3ObjectShield>,
) -> bool {
    let [damage, overshield] = shield_bytes(values, object);
    match object {
        Some(object) => (object.impact_effect && damage > 0) || overshield > 0,
        None => damage > 0 || overshield > 0,
    }
}

/// Object `object`'s entry of `shields`; one the load kept none of is no
/// unit, and shows no shield.
pub(in crate::app::model_preview) fn object_shield_of(
    shields: &[Gen3ObjectShield],
    object: u8,
) -> &Gen3ObjectShield {
    static NO_SHIELD: Gen3ObjectShield = Gen3ObjectShield {
        object: 0,
        unit: false,
        impact_effect: false,
        settings: None,
        bound: None,
    };
    shields
        .iter()
        .find(|shield| shield.object == object)
        .unwrap_or(&NO_SHIELD)
}

/// A shield impact pass's draw: the settings that win, and the object's own
/// shield rule where the game gates per object.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct ShieldImpactDraw<'a> {
    pub(in crate::app::model_preview) settings: &'a Gen3ShieldSettings,
    pub(in crate::app::model_preview) object: Option<&'a Gen3ObjectShield>,
    /// The object's `bound_sphere`, posed ([`gen3_bound_sphere`]).
    pub(in crate::app::model_preview) bound: Option<[f32; 4]>,
}

/// Object `object`'s `bound_sphere` (center and radius) where `bones` pose
/// it, as `render_shield_impact_mesh_part` hands the shield impact its own
/// object's sphere (Ares `render/render_objects.cpp` 1320,
/// `visibility_render_objects.cpp` 513-516). An object's sphere grows to hold
/// every object attached under it (`object_compute_bounding_sphere_recursive`,
/// Ares `objects/objects.cpp` 9696-9712); the preview's attached objects all
/// hang under the opened one, object 0. None when the object has no sphere.
pub(in crate::app::model_preview) fn gen3_bound_sphere(
    shields: &[Gen3ObjectShield],
    object: u8,
    bones: Option<&[[f32; 4]]>,
) -> Option<[f32; 4]> {
    let posed = |shield: &Gen3ObjectShield| {
        let bound = shield.bound?;
        let center = crate::app::model_preview::common::view::posed_on(
            bound.node,
            bound.center,
            [1.0, 0.0, 0.0],
            bones,
        )
        .0;
        Some((center, bound.radius))
    };
    let (center, mut radius) = shields
        .iter()
        .find(|shield| shield.object == object)
        .and_then(posed)?;
    if object == 0 {
        for (child, child_radius) in shields
            .iter()
            .filter(|shield| shield.object != 0)
            .filter_map(posed)
        {
            let distance = (0..3)
                .map(|axis| (child[axis] - center[axis]).powi(2))
                .sum::<f32>()
                .sqrt();
            radius = radius.max(distance + child_radius);
        }
    }
    Some([center[0], center[1], center[2], radius])
}

/// `shield_dynamic_quantities`, as `render_shield_impact_mesh_part` (halo3.dll
/// 0x1806E43C0; Ares `render/render_objects.cpp` 1314-1318) sets it: game
/// time, the damage byte over 255 (`decompress_shield_damage`), and the
/// overshield byte times 5/255.
pub(in crate::app::model_preview) fn gen3_shield_quantities(
    time: f32,
    values: Option<&functions::FunctionValues>,
    object: Option<&Gen3ObjectShield>,
) -> [f32; 4] {
    let [damage, overshield] = shield_bytes(values, object);
    [
        time,
        f32::from(damage) / 255.0,
        f32::from(overshield) * 5.0 / 255.0,
        0.0,
    ]
}

/// The object's function values with the drawing screen shader's `alpha` overlaid —
/// the only place the pipeline copies a frame's map, because the overlay owns it.
/// `None` when no `shader_screen` is drawing (`screen_alpha`) and when the material
/// animates nothing, which is what that copy is for. `draw_pass` builds it once per
/// pass; it used to be rebuilt once per uniform.
pub(in crate::app::model_preview) fn screen_overlay(
    frame: &ModelGpuFrame,
    object: usize,
    animations: &[Gen3Animation],
    screen_alpha: Option<f32>,
) -> Option<functions::FunctionValues> {
    let alpha = screen_alpha.filter(|_| !animations.is_empty())?;
    let mut values =
        functions::copied_function_values(frame.function_values_of(object)).unwrap_or_default();
    values.insert("alpha".to_owned(), alpha);
    Some(values)
}

impl RenderCore {
    /// A material's translated passes, if this context can run them.
    pub(in crate::app::model_preview) fn gen3_material<'a>(
        &self,
        frame: &'a ModelGpuFrame,
        material: usize,
    ) -> Option<&'a Arc<Gen3Material>> {
        if !self.gen3_supported {
            return None;
        }
        frame.textures.as_ref()?.get(material)?.gen3.as_ref()
    }

    pub(in crate::app::model_preview) fn gen3_draws(&self, frame: &ModelGpuFrame) -> bool {
        frame.game_shaders
            && self.gen3_supported
            && frame
                .textures
                .iter()
                .any(|textures| textures.iter().any(|texture| texture.gen3.is_some()))
    }

    /// `cloth_render_opaque` builds its mesh from where the sheet is now.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn move_cloth(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
    ) {
        if frame.preview.cloth.is_empty() {
            return;
        }
        let uploaded = &mut self.slots[slot];
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let written = uploaded
            .simulations
            .cloth
            .advance(&frame.preview.cloth, bones, frame.time, frame.geometry_id);
        for (first, moved) in written {
            unsafe { uploaded.rewrite_vertices(gl, frame, first, moved) };
        }
    }
}

/// What a gen3 frame's stages share: the frame and its slot, the targets'
/// size and names, the batches the pipeline draws, and the screen effects.
pub(super) struct Gen3Frame<'a> {
    pub(super) gl: &'a glow::Context,
    pub(super) frame: &'a ModelGpuFrame,
    pub(super) slot: usize,
    pub(super) order: &'a [usize],
    size: [i32; 2],
    framebuffer: glow::NativeFramebuffer,
    albedo_target: glow::NativeFramebuffer,
    pub(super) accumulation_target: glow::NativeFramebuffer,
    accumulation: glow::NativeTexture,
    pub(super) batches: Vec<Gen3Batch>,
    bloomed: bool,
    screen: gen3::effects::screen::Gen3ScreenSettings,
    shaders: Vec<gen3::effects::screen::Gen3ScreenShader>,
}

impl Gen3State {
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn draw_pass(
        &mut self,
        core: &mut RenderCore,
        at: FrameSlot<'_>,
        batch: &RenderModelPreviewBatch,
        material: &Gen3Material,
        pass: &Arc<Gen3Pass>,
        shield: Option<ShieldImpactDraw<'_>>,
    ) {
        let FrameSlot { gl, frame, slot } = at;
        let range = model_draw_range(
            batch.index_start,
            batch.index_count,
            frame.preview.indices.len(),
        );
        if range.is_none() && !pass.fullscreen {
            return;
        }
        unsafe {
            self.with_program(core, gl, pass, |state, this, program| {
                gl.use_program(Some(program.program));
                // A decorator set's meshes and placements, its wind run on.
                if material.decorator {
                    let locations = match state.decorator_attributes {
                        Some((asked, locations)) if asked == this.program => locations,
                        _ => {
                            let locations = ["a_position", "a_texcoord", "a_normal"]
                                .map(|name| gl.get_attrib_location(this.program, name));
                            state.decorator_attributes = Some((this.program, locations));
                            locations
                        }
                    };
                    DecoratorBuffers::sync(&mut this.slots[slot].decorators, gl, frame, locations);
                }
                let size = state
                    .targets
                    .as_ref()
                    .map_or([1, 1], |targets| targets.size);
                let draw_values = state.hooks.draw_values(frame, batch, material, pass);
                // Loop invariants: the object whose values this pass's animations read,
                // its owner, and the map with this screen shader's `alpha` overlaid. They
                // used to be computed inside the uniform loop, so while a `shader_screen`
                // drew, every uniform of the pass paid a whole-map clone and a re-keyed
                // `"alpha"` (the audit's WP16a-03).
                let object = batch.material_index as usize;
                let screen_values =
                    screen_overlay(frame, object, &material.animations, state.screen_alpha);
                let values = screen_values.as_ref().or_else(|| frame.function_values_of(object));
                let owner = frame
                    .preview
                    .materials
                    .get(object)
                    .map_or(0, |material| material.object);
                for (name, ty) in &pass.uniforms {
                    let location = program.location(gl, name);
                    if location.is_none() {
                        continue;
                    }
                    match name.as_str() {
                        "View_Projection" => {
                            let matrix = state
                                .shadow_view_projection
                                .unwrap_or_else(|| view_projection(&frame.camera));
                            gl.uniform_matrix_4_f32_slice(location.as_ref(), false, &matrix);
                            continue;
                        }
                        "View" => {
                            gl.uniform_matrix_4_f32_slice(
                                location.as_ref(),
                                false,
                                &view_matrix(frame),
                            );
                            continue;
                        }
                        "Camera_To_World" => {
                            gl.uniform_matrix_4_f32_slice(
                                location.as_ref(),
                                false,
                                &camera_to_world(frame),
                            );
                            continue;
                        }
                        "Nodes" | "vs_model_skinning_matrices" => {
                            state.nodes(gl, frame, location.as_ref(), ty);
                            continue;
                        }
                        "simple_lights" => {
                            if let Some(lit) = &state.light {
                                gl.uniform_4_f32_slice(location.as_ref(), lit.rows.as_flattened());
                            } else if let Some(inline) = state
                                .hooks
                                .inline_simple_lights(material, &state.inline_lights)
                            {
                                gl.uniform_4_f32_slice(location.as_ref(), inline);
                            }
                            continue;
                        }
                        "Shadow_Projection" => {
                            if let Some(lit) = &state.light {
                                gl.uniform_matrix_4_f32_slice(
                                    location.as_ref(),
                                    false,
                                    &lit.projection,
                                );
                            }
                            continue;
                        }
                        _ => {}
                    }
                    if state.hooks.set_matrix(
                        gl,
                        location.as_ref(),
                        frame,
                        material,
                        name,
                        state.shadow_view_projection,
                    ) {
                        continue;
                    }
                    // The dynamic pass borrows this constant for its gel's xform.
                    if name == "p_lighting_constant_4" && state.light.is_some() {
                        gl.uniform_4_f32(location.as_ref(), 1.0, 1.0, 0.0, 0.0);
                        continue;
                    }
                    let change_color = material
                        .change_colors
                        .iter()
                        .find(|(uniform, _)| uniform == name);
                    let change_color = change_color.map(|(_, channel)| {
                        let [r, g, b] =
                            frame.change_colors_of(batch.material_index as usize)[*channel];
                        Gen3Value::Floats([r, g, b, 1.0])
                    });
                    let light = state
                        .hooks
                        .light_value(material, name, &state.inline_lights);
                    let decorator = material
                        .decorator
                        .then(|| Some((frame.preview.decorators.as_ref()?, this.slots[slot].decorators.as_ref()?)))
                        .flatten()
                        .and_then(|(set, buffers)| decorator_value(set, buffers, name));
                    let mut value = change_color
                        .or(light)
                        .or(decorator)
                        .or_else(|| (state.frame_values)(frame, name, size, state.stops))
                        .or_else(|| {
                            draw_values
                                .as_ref()
                                .and_then(|values| values.get(name))
                                .cloned()
                        })
                        .or_else(|| material.values.get(name).cloned());
                    for animation in material
                        .animations
                        .iter()
                        .filter(|animation| animation.uniform == *name)
                    {
                        let mut slot = match value {
                            Some(Gen3Value::Floats(slot)) => slot,
                            _ => [0.0; 4],
                        };
                        animation.apply(&mut slot, frame.time, owner, values);
                        value = Some(Gen3Value::Floats(slot));
                    }
                    if let Some(value) = value {
                        set_value(gl, location.as_ref(), ty, &value);
                    }
                    if let Some(value) = state.pass_values.get(name.as_str()) {
                        set_value(gl, location.as_ref(), ty, &Gen3Value::Floats(*value));
                    }
                    if let Some(value) = shield.and_then(|shield| shield.settings.values.get(name))
                    {
                        set_value(gl, location.as_ref(), ty, value);
                    }
                    if name == "shield_dynamic_quantities" {
                        // The batch's own object's shield, not the opened one's.
                        let object = shield.and_then(|shield| shield.object);
                        let quantities = gen3_shield_quantities(frame.time, values, object);
                        gl.uniform_4_f32_slice(location.as_ref(), &quantities);
                    }
                    if name == "bound_sphere"
                        && let Some(sphere) = shield.and_then(|shield| shield.bound)
                    {
                        gl.uniform_4_f32_slice(location.as_ref(), &sphere);
                    } else if name == "bound_sphere" {
                        // No object sphere (a game that keeps none per
                        // object, or a `.model` opened alone): the preview's
                        // own bounds.
                        let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
                        let center: [f32; 3] =
                            std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
                        let reach: [f32; 3] = std::array::from_fn(|axis| high[axis] - center[axis]);
                        let radius =
                            (reach[0] * reach[0] + reach[1] * reach[1] + reach[2] * reach[2])
                                .sqrt();
                        gl.uniform_4_f32(
                            location.as_ref(),
                            center[0],
                            center[1],
                            center[2],
                            radius,
                        );
                    }
                }
                let targets = state.targets.as_ref();
                let uploaded = this.slots[slot]
                    .gen3_textures
                    .materials
                    .get(batch.material_index as usize);
                let mut picture_samplers: Vec<(u32, glow::NativeSampler)> = Vec::new();
                for (unit, (name, kind)) in pass.textures.iter().enumerate() {
                    gl.active_texture(glow::TEXTURE0 + unit as u32);
                    let texture = match name.as_str() {
                        "albedo_texture" | "ps_view_albedo" => {
                            targets.map(|targets| targets.albedo)
                        }
                        "normal_texture" | "ps_view_normal" => {
                            targets.map(|targets| targets.normal)
                        }
                        // No level casts shadows into Halo 4's mask: white.
                        "ps_view_shadow_mask" => state.shadow_mask.or(this.placeholder),
                        gen3::shaders::SCENE_LDR_TEXTURE => targets.map(|targets| targets.behind),
                        // Halo 4's camo: what the object hides.
                        "sceneTexture_texture" => state
                            .hooks
                            .camo_scene()
                            .or(targets.map(|targets| targets.behind)),
                        "depth_buffer" | "psDepthSampler_texture" => state.depth_copy,
                        "shadow_mask_texture" => state.shadow_mask,
                        other
                            if material
                                .screen_maps
                                .iter()
                                .any(|map| other.ends_with(map.as_str())) =>
                        {
                            targets.map(|targets| targets.behind)
                        }
                        "UserParameterTexture_dynamic_light_gel_texture" => {
                            state.light.as_ref().and_then(|light| light.gel)
                        }
                        other => uploaded
                            .and_then(|map| {
                                let key = state.uploaded_key(frame, batch, material, other);
                                map.get(&*key).or_else(|| map.get(other))
                            })
                            .copied()
                            .or_else(|| {
                                let noise = other.strip_prefix("LocalTexture_").unwrap_or(other);
                                let textures = &this.slots[slot].gen3_textures;
                                // An object's own override binds its own noise.
                                shield
                                    .and_then(|shield| textures.shield_override(shield.settings))
                                    .and_then(|maps| maps.get(noise))
                                    .or_else(|| textures.shield.get(noise))
                                    .copied()
                            }),
                    };
                    match kind {
                        TextureKind::Line => gl.bind_texture(glow::TEXTURE_1D, texture),
                        TextureKind::Flat => {
                            gl.bind_texture(glow::TEXTURE_2D, texture.or(this.placeholder))
                        }
                        TextureKind::Cube => {
                            gl.bind_texture(glow::TEXTURE_CUBE_MAP, texture.or(this.black_cube))
                        }
                        TextureKind::Volume => {
                            gl.bind_texture(glow::TEXTURE_3D, texture.or(this.black_volume))
                        }
                        // The kit's arrays (light probes, the dominant light's
                        // intensity, water) are built by the game, never authored.
                        TextureKind::FlatArray => {
                            gl.bind_texture(glow::TEXTURE_2D_ARRAY, this.black_array)
                        }
                        // Reach's per-vertex light probes, which only level
                        // geometry's `static_per_vertex` reads.
                        TextureKind::Bytes => gl.bind_texture(glow::TEXTURE_BUFFER, None),
                    }
                    let location = program.location(gl, name);
                    gl.uniform_1_i32(location.as_ref(), unit as i32);
                    // A screen-extern parameter samples `behind` with its own
                    // sampler, as the game sets it before binding the surface.
                    if let Some(map) = material.screen_maps.iter().find(|map| name.ends_with(map.as_str()))
                        && let Some(texture) = material
                            .textures
                            .iter()
                            .find(|texture| texture.uniform == *name || texture.uniform.ends_with(map.as_str()))
                        && let Some(made) = crate::app::model_preview::gl::texture::gen3_picture_sampler(gl, texture)
                    {
                        gl.bind_sampler(unit as u32, Some(made));
                        picture_samplers.push((unit as u32, made));
                    } else if name == gen3::shaders::SCENE_LDR_TEXTURE
                        && let Some(made) = crate::app::model_preview::gl::texture::gen3_scene_ldr_sampler(gl)
                    {
                        gl.bind_sampler(unit as u32, Some(made));
                        picture_samplers.push((unit as u32, made));
                    }
                }
                let group = frame
                    .preview
                    .materials
                    .get(batch.material_index as usize)
                    .map(|known| known.shader_group);
                let set = frame.preview.decorators.as_ref().filter(|_| material.decorator);
                // The set's half of `Gen3Material::draws_both_sides`, which
                // Inspect reads for the whole material; the hook narrows the
                // game's half to the material's own passes.
                let two_sided = !frame.show_backfaces
                    && (state.hooks.two_sided(material, pass, group)
                        || (set.is_some() && material.draws_both_sides(None, set.is_some_and(|set| set.two_sided))));
                if two_sided {
                    gl.disable(glow::CULL_FACE);
                }
                match range {
                    // A type's mesh, once per placement.
                    _ if set.is_some() => {
                        let drawn = set.and_then(|set| set.type_of_region(&batch.region_name));
                        if let (Some(type_index), Some(buffers), Some(set)) =
                            (drawn, this.slots[slot].decorators.as_ref(), set)
                        {
                            let instance_data = program.location(gl, "instance_data");
                            buffers.draw(gl, set, type_index, &frame.camera, instance_data.as_ref());
                            gl.bind_vertex_array(Some(this.slots[slot].vertex_array));
                        }
                    }
                    Some((offset, count)) if !pass.fullscreen => {
                        gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, offset);
                    }
                    _ => gl.draw_arrays(glow::TRIANGLES, 0, 3),
                }
                for (unit, made) in picture_samplers.drain(..) {
                    gl.bind_sampler(unit, None);
                    gl.delete_sampler(made);
                }
                if two_sided {
                    gl.enable(glow::CULL_FACE);
                }
            });
        }
    }

    /// The object's passes, between the preview's own draw and the scene's end.
    /// The gen3 pipeline, `game` filling in where the gen3 games differ.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn draw(
        &mut self,
        core: &mut RenderCore,
        game: &mut dyn Gen3Game,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
        order: &[usize],
    ) {
        unsafe {
            let Some(drawing) = self.begin_frame(core, game, gl, frame, slot, order) else {
                return;
            };
            self.albedo_pass(core, &drawing);
            self.albedo_decals(core, &drawing);
            game.after_albedo(
                &mut Gen3Cx {
                    gl,
                    frame,
                    core,
                    slot,
                    state: self,
                },
                drawing.albedo_target,
                drawing.size,
            );
            game.self_shadow(
                &mut Gen3Cx {
                    gl,
                    frame,
                    core,
                    slot,
                    state: self,
                },
                &drawing.batches,
                order,
                drawing.framebuffer,
            );
            let blended = self.static_lighting(core, game, &drawing);
            self.dynamic_lights(core, game, &drawing);
            game.screen_lights(
                &mut Gen3Cx {
                    gl,
                    frame,
                    core,
                    slot,
                    state: self,
                },
                drawing.accumulation_target,
            );
            let sprites = self.begin_transparents(core, game, &drawing);
            self.copy_scene_behind(&drawing);
            let camo = self.camo(core, game, &drawing);
            let camo_light = self.blended_transparents(core, game, &drawing, blended, sprites, camo);
            self.pass_values.clear();
            self.shield_impact(core, &*game, &drawing);
            game.shield(&mut Gen3Cx {
                gl,
                frame,
                core,
                slot,
                state: self,
            });
            // `c_player_view::render`: after the transparents, before the bloom
            // and the tone curve, so these are in the same light as the scene.
            if sprites {
                self.draw_sprites(core, game, gl, frame, slot, SpriteStage::Rest);
                game.late_sprites(&mut Gen3Cx {
                    gl,
                    frame,
                    core,
                    slot,
                    state: self,
                });
            }
            // The bloom, once, after everything that lights the scene, camo
            // among it, as `c_player_view::render` builds it.
            let source = if drawing.bloomed && camo_light && !core.held_bloom {
                self.camo_bloom_source(&drawing)
            } else {
                drawing.accumulation
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(drawing.framebuffer));
            let bloom = if drawing.bloomed {
                self.bloom(core, game, FrameSlot { gl, frame, slot }, drawing.framebuffer, source, drawing.size)
            } else {
                None
            };
            let (framebuffer, accumulation, screen, size) = (
                drawing.framebuffer,
                drawing.accumulation,
                drawing.screen,
                drawing.size,
            );
            game.composite(
                &mut Gen3Cx {
                    gl,
                    frame,
                    core,
                    slot,
                    state: self,
                },
                framebuffer,
                accumulation,
                bloom,
                screen,
                size,
            );
            self.stops = 0.0;
            self.finish_picture(
                core,
                game,
                FrameSlot { gl, frame, slot },
                framebuffer,
                size,
                (&screen, &drawing.shaders),
            );
            gl.depth_mask(true);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(core.slots[slot].vertex_array));
        }
    }

    /// The frame's targets, sized to the scene, and what the pipeline draws
    /// with: the slot's maps, the cloth moved, what camo hides, the batches
    /// with the game's own taken out, and the screen effects sampled. `None`
    /// when there is nothing to draw into.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn begin_frame<'a>(
        &mut self,
        core: &mut RenderCore,
        game: &mut dyn Gen3Game,
        gl: &'a glow::Context,
        frame: &'a ModelGpuFrame,
        slot: usize,
        order: &'a [usize],
    ) -> Option<Gen3Frame<'a>> {
        // Direct3D 11 always filters across a cube's faces; OpenGL has to be asked.
        unsafe { gl.enable(glow::TEXTURE_CUBE_MAP_SEAMLESS) };
        let scene = core.scene.as_ref()?;
        let (size, depth, framebuffer) = (scene.size, scene.depth, scene.framebuffer);
        unsafe {
            let fits = |targets: &Gen3Targets| targets.size == size && targets.depth == depth;
            if self.targets.as_ref().is_none_or(|targets| !fits(targets)) {
                if let Some(old) = self.targets.take()
                    && let Some(evicted) = keep_sized(&mut core.gen3_targets, old)
                {
                    evicted.delete(gl);
                }
                let failed = &mut self.targets_failed;
                self.targets = take_sized(&mut core.gen3_targets, fits).or_else(|| {
                    failed.make((size, depth), || Gen3Targets::new(gl, size, depth))
                });
            }
            let Some(targets) = self.targets.as_ref() else {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                return None;
            };
            let (albedo_target, accumulation_target) =
                (targets.albedo_framebuffer, targets.accumulation_framebuffer);
            let accumulation = targets.accumulation;
            self.upload(core, game, gl, frame, slot);
            core.move_cloth(gl, frame, slot);
            if frame.active_camo {
                // What the object hides, before anything of it lands. The copy
                // is sRGB so that sampling it reads the linear light it was.
                let behind = self.targets.as_ref().map(|targets| targets.behind);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                gl.bind_texture(glow::TEXTURE_2D, behind);
                gl.copy_tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::SRGB8_ALPHA8,
                    0,
                    0,
                    size[0],
                    size[1],
                    0,
                );
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            gl.bind_vertex_array(Some(core.slots[slot].vertex_array));
            gl.disable(glow::BLEND);
            gen3_set_cull(gl, frame);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(true);
            gl.color_mask(true, true, true, true);
            let batches: Vec<_> = order
                .iter()
                .filter_map(|&index| Gen3BatchRef::new(&frame.preview, index))
                .filter_map(|batch| {
                    let material = core.gen3_material(frame, batch.material_index as usize)?;
                    Some((batch, Arc::clone(material)))
                })
                .collect();
            let mut batches = batches;
            game.split(frame, &mut batches);
            let bloomed = frame.bloom;
            // `screen_effect_sample`, ahead of the scene: Reach's
            // `c_player_view::render` hands its exposure stops to
            // `setup_camera_fx_parameters` before anything draws.
            let (screen, shaders) = {
                let uploaded = &mut core.slots[slot];
                let values = |object: u8| frame.function_values_of_object(object);
                let view = camera_view_frame(&frame.camera);
                let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
                let effects = &frame.preview.gen3.screen_effects;
                gen3::effects::screen::gen3_screen_settings(
                    effects,
                    values,
                    &mut uploaded.simulations.effect_onsets,
                    bones,
                    &view,
                    frame.time,
                )
            };
            self.stops = game.stops(&screen);
            Some(Gen3Frame {
                gl,
                frame,
                slot,
                order,
                size,
                framebuffer,
                albedo_target,
                accumulation_target,
                accumulation,
                batches,
                bloomed,
                screen,
                shaders,
            })
        }
    }

    /// The albedo pass, into its own target. It lays depth down for the lit
    /// pass to meet exactly. The depth it shares with the scene is kept: the
    /// plain draw before it skips the batches these passes replace, so what
    /// it holds is only the parts drawn plain, which should hide what lies
    /// behind them.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn albedo_pass(&mut self, core: &mut RenderCore, drawing: &Gen3Frame<'_>) {
        let Gen3Frame {
            gl, frame, slot, ..
        } = *drawing;
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(drawing.albedo_target));
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            for (batch, material) in &drawing.batches {
                if let Some(pass) = material.albedo.as_ref() {
                    self.draw_pass(core, FrameSlot { gl, frame, slot }, batch, material, pass, None);
                }
            }
        }
    }

    /// `render_albedo_decals`, with `_z_buffer_mode_decals`' bias.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn albedo_decals(&mut self, core: &mut RenderCore, drawing: &Gen3Frame<'_>) {
        let Gen3Frame {
            gl, frame, slot, ..
        } = *drawing;
        unsafe {
            gl.enable(glow::BLEND);
            gl.depth_mask(false);
            gl.enable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_offset(DECAL_SLOPE_BIAS, DECAL_DEPTH_BIAS * DEPTH_UNITS);
            for (batch, material) in drawing
                .batches
                .iter()
                .filter(|(_, material)| material.decal && !material.after_lighting)
            {
                gen3_set_blend(gl, material.blend);
                // `render_mesh_part_default` (Reach X360 0x826754D8): a
                // decal that leaves the specular mask writes the albedo's RGB
                // alone. One that modulates writes alpha too, under a separate
                // alpha blend this preview does not set [inferred: it keeps
                // the colour blend's].
                let keeps_mask =
                    material.dialect() == Gen3Dialect::Reach && !material.decal_modulates_specular;
                gl.color_mask_draw_buffer(0, true, true, true, !keeps_mask);
                // The blend's mask opens every target, so the normals'
                // is set after it. Halo 4's normal decals (`DECAL_OUTPUT_NORMAL`)
                // write the encoded normal's two channels, z and w masked
                // (`decals.fxh`); nothing else here writes normals.
                let normals = material.dialect() == Gen3Dialect::Halo4
                    && material.lit.pixel.contains("o_target1");
                gl.color_mask_draw_buffer(1, normals, normals, false, false);
                self.draw_pass(core, FrameSlot { gl, frame, slot }, batch, material, &material.lit, None);
            }
            gl.blend_equation(glow::FUNC_ADD);
            gl.color_mask(true, true, true, true);
            gl.disable(glow::POLYGON_OFFSET_FILL);
            gl.disable(glow::BLEND);
        }
    }

    /// `c_transparency_renderer`'s setup: the scene's depth copied for the
    /// soft sprites, and `submit_distortions` into their own target. Whether
    /// the frame draws its object's sprites.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn begin_transparents(
        &mut self,
        core: &mut RenderCore,
        game: &mut dyn Gen3Game,
        drawing: &Gen3Frame<'_>,
    ) -> bool {
        let Gen3Frame {
            gl, frame, slot, ..
        } = *drawing;
        let sprites = core.draws_object_sprites(frame);
        unsafe {
            if sprites
                && let Some(targets) = self.targets.as_ref() {
                    blit_depth(
                        gl,
                        targets.accumulation_framebuffer,
                        targets.depth_copy_framebuffer,
                        targets.size,
                    );
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(targets.accumulation_framebuffer));
                    self.depth_copy = Some(targets.depth_copy);
                    // `submit_distortions`.
                    self.distorted = false;
                    if frame
                        .preview
                        .particles
                        .iter()
                        .any(|system| system.look.shader.distortion.is_some())
                    {
                        gl.bind_framebuffer(
                            glow::FRAMEBUFFER,
                            Some(targets.distortion_framebuffer),
                        );
                        // `setup_targets_distortion`'s clear, at the rest the
                        // apply subtracts (F7-DIST: it was 0).
                        let rest = super::GL_DISTORTION_REST;
                        gl.clear_color(rest, rest, 0.0, 0.0);
                        gl.clear(glow::COLOR_BUFFER_BIT);
                        gl.clear_color(0.0, 0.0, 0.0, 0.0);
                        self.draw_sprites(core, game, gl, frame, slot, SpriteStage::Distortions);
                        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(drawing.accumulation_target));
                    }
                }
        }
        sprites
    }

    /// The scene so far into `behind`, for a material that reads what lies
    /// behind it (`scene_ldr_texture`, a screen map): the game resolves the
    /// scene before its transparents. With camo on, `behind` already holds
    /// what camo hides and stays as it is; otherwise it would hold the last
    /// frame's finished picture, or nothing at all.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn copy_scene_behind(&self, drawing: &Gen3Frame<'_>) {
        let (gl, frame) = (drawing.gl, drawing.frame);
        if frame.active_camo
            || !drawing
                .batches
                .iter()
                .any(|(_, material)| material.samples_scene_behind())
        {
            return;
        }
        let Some(targets) = self.targets.as_ref() else {
            return;
        };
        unsafe {
            let srgb = gl.is_enabled(glow::FRAMEBUFFER_SRGB);
            // Written as sRGB, as the camo copy is, so sampling it reads the
            // light it was; the same way up as the scene.
            gl.enable(glow::FRAMEBUFFER_SRGB);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(drawing.accumulation_target));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(targets.behind_framebuffer));
            let size = drawing.size;
            gl.blit_framebuffer(
                0,
                0,
                size[0],
                size[1],
                0,
                0,
                size[0],
                size[1],
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            if !srgb {
                gl.disable(glow::FRAMEBUFFER_SRGB);
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(drawing.accumulation_target));
        }
    }

    /// `c_transparency_renderer`: what blends, far to near, sprites among
    /// the materials and `camo` at the object's origin, then the sprites
    /// nearer than all of them and the distortions applied. Whether the camo
    /// left its light in `camo_light` for the bloom to take out.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn blended_transparents(
        &mut self,
        core: &mut RenderCore,
        game: &mut dyn Gen3Game,
        drawing: &Gen3Frame<'_>,
        blended: Vec<&Gen3Batch>,
        sprites: bool,
        camo: Option<Gen3Camo>,
    ) -> bool {
        let Gen3Frame {
            gl,
            frame,
            slot,
            size,
            ..
        } = *drawing;
        unsafe {
            // Each with the pass it draws and the blend it draws under: its
            // own, or the alpha blend of an `opaque_alpha_blend` fringe.
            let fringes = drawing.batches.iter().filter_map(|(batch, material)| {
                let fringe = material.fringe.as_ref()?;
                Some((batch, material, fringe, Gen3Blend::AlphaBlend))
            });
            let centroids = &mut self.centroids;
            let mut blended: Vec<_> = blended
                .into_iter()
                .map(|(batch, material)| (batch, material, &material.lit, material.blend))
                .chain(fringes)
                .map(|(batch, material, pass, blend)| {
                    (
                        layered_distance(
                            material.sort_layer,
                            batch_distance(centroids, frame, batch),
                        ),
                        Transparent::Part((batch, material, pass, blend)),
                    )
                })
                .collect();
            let mut camo = camo;
            if camo.is_some() {
                blended.push((camo_sort_distance(&camera_view_frame(&frame.camera)), Transparent::Camo));
            }
            far_to_near(&mut blended);
            let mut camo_light = false;
            for (distance, element) in blended {
                game.blended(
                    &mut Gen3Cx {
                        gl,
                        frame,
                        core,
                        slot,
                        state: self,
                    },
                    distance,
                    size,
                );
                if sprites {
                    self.draw_sprites(
                        core,
                        game,
                        gl,
                        frame,
                        slot,
                        SpriteStage::FartherThan(distance),
                    );
                }
                let (batch, material, pass, blend) = match element {
                    Transparent::Part(part) => part,
                    Transparent::Camo => {
                        if let Some(camo) = camo.take() {
                            camo_light = self.draw_camo(core, drawing, camo);
                        }
                        continue;
                    }
                };
                blended_material_state(frame.show_backfaces, core.slots[slot].vertex_array)
                    .apply(gl);
                gen3_set_blend(gl, blend);
                if material.decal {
                    gl.enable(glow::POLYGON_OFFSET_FILL);
                    gl.polygon_offset(DECAL_SLOPE_BIAS, DECAL_DEPTH_BIAS * DEPTH_UNITS);
                }
                self.draw_pass(core, FrameSlot { gl, frame, slot }, batch, material, pass, None);
                gl.disable(glow::POLYGON_OFFSET_FILL);
            }
            game.blended(
                &mut Gen3Cx {
                    gl,
                    frame,
                    core,
                    slot,
                    state: self,
                },
                f64::NEG_INFINITY,
                size,
            );
            if sprites {
                self.draw_sprites(
                    core,
                    game,
                    gl,
                    frame,
                    slot,
                    SpriteStage::FartherThan(f64::NEG_INFINITY),
                );
                if self.distorted {
                    // The camo's light leans as the scene's does, so the
                    // bloom takes it out where it now lies.
                    if camo_light
                        && let Some((_, camo_target)) = self.targets.as_mut().and_then(|targets| targets.camo_light(gl))
                    {
                        self.apply_distortions(gl, camo_target, size);
                    }
                    self.apply_distortions(gl, drawing.accumulation_target, size);
                    gl.bind_vertex_array(Some(core.slots[slot].vertex_array));
                }
            }
            after_transparents_state(core.slots[slot].vertex_array).apply(gl);
            camo_light
        }
    }

    /// The game's bloom of `accumulation`, or, in a held draw, the bloom the
    /// last draw built (`RenderCore::held_bloom`), which is kept for it.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn bloom(
        &mut self,
        core: &mut RenderCore,
        game: &mut dyn Gen3Game,
        at: FrameSlot<'_>,
        framebuffer: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        size: [i32; 2],
    ) -> Option<glow::NativeTexture> {
        let FrameSlot { gl, frame, slot } = at;
        if core.held_bloom {
            return core.held_bloom_texture;
        }
        let bloom = unsafe {
            game.bloom(&mut Gen3Cx { gl, frame, core, slot, state: self }, framebuffer, accumulation, size)
        };
        core.held_bloom_texture = bloom;
        bloom
    }

    /// Whether the game's camo draws this frame, and how: asked once, ahead
    /// of the blended sort it joins. The pass values the game sets for it are
    /// kept for its own draw, so the parts sorted before it read none.
    fn camo(
        &mut self,
        core: &mut RenderCore,
        game: &mut dyn Gen3Game,
        drawing: &Gen3Frame<'_>,
    ) -> Option<Gen3Camo> {
        let Gen3Frame {
            gl, frame, slot, ..
        } = *drawing;
        if !drawing.batches.iter().any(|(_, material)| material.camo.is_some()) {
            return None;
        }
        let held = std::mem::take(&mut self.pass_values);
        let opaque = game.camo(&mut Gen3Cx {
            gl,
            frame,
            core,
            slot,
            state: self,
        });
        let values = std::mem::replace(&mut self.pass_values, held);
        Some(Gen3Camo {
            opaque: opaque?,
            values,
        })
    }

    /// `render_active_camo_object_context`: the game's camo, one element of
    /// the blended sort, over what lies behind it (`behind`, copied before
    /// the object drew). Nothing already composited is erased: what lies in
    /// front of the object draws after it. With bloom on, the camo's light
    /// is drawn again into `camo_light` for the bloom to take out of its
    /// source, as the preview's backdrop blooms nowhere else. Whether it was.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn draw_camo(&mut self, core: &mut RenderCore, drawing: &Gen3Frame<'_>, camo: Gen3Camo) -> bool {
        let Gen3Frame {
            gl, frame, slot, ..
        } = *drawing;
        let held = std::mem::replace(&mut self.pass_values, camo.values);
        let state = camo_state(camo.opaque, frame.show_backfaces, core.slots[slot].vertex_array);
        unsafe {
            let light = drawing
                .bloomed
                .then(|| self.targets.as_mut()?.camo_light(gl))
                .flatten()
                .map(|(_, framebuffer)| framebuffer);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(drawing.accumulation_target));
            state.apply(gl);
            self.draw_camo_batches(core, drawing);
            if let Some(light) = light {
                // Over nothing, under the same blend: what the camo added to
                // the scene, the difference between it and the object's own
                // light left under the camo.
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(light));
                gl.clear_color(0.0, 0.0, 0.0, 0.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
                self.draw_camo_batches(core, drawing);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(drawing.accumulation_target));
            }
            after_camo_state().apply(gl);
            self.pass_values = held;
            light.is_some()
        }
    }

    /// Each batch's camo pass, under the state set.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn draw_camo_batches(&mut self, core: &mut RenderCore, drawing: &Gen3Frame<'_>) {
        let Gen3Frame {
            gl, frame, slot, ..
        } = *drawing;
        for (batch, material) in &drawing.batches {
            if let Some(pass) = material.camo.as_ref() {
                unsafe { self.draw_pass(core, FrameSlot { gl, frame, slot }, batch, material, pass, None) };
            }
        }
    }

    /// The bloom's source in a frame whose camo drew with bloom on: the
    /// accumulation less `camo_light`, into `scene_copy`, which nothing reads
    /// again until the next frame's distortions. The accumulation itself
    /// when the program does not build.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn camo_bloom_source(&mut self, drawing: &Gen3Frame<'_>) -> glow::NativeTexture {
        let gl = drawing.gl;
        unsafe {
            let linked = self
                .camo_bloom_program
                .get_or_insert_with(|| screen_program(gl, CAMO_BLOOM_FRAGMENT).map(Linked::new));
            let (Some(linked), Some(targets)) = (linked.as_ref(), self.targets.as_mut()) else {
                return drawing.accumulation;
            };
            let (program, output) = (linked.program, targets.scene_copy);
            let scene = linked.location(gl, "scene");
            let camo = linked.location(gl, "camo");
            let target = targets.scene_copy_framebuffer;
            let Some((light, _)) = targets.camo_light(gl) else {
                return drawing.accumulation;
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
            PassState::new()
                .use_program(program)
                .sampler(TextureUnit(0), glow::TEXTURE_2D, Some(drawing.accumulation), scene)
                .sampler(TextureUnit(1), glow::TEXTURE_2D, Some(light), camo)
                .active_texture(TextureUnit(0))
                .disable(glow::DEPTH_TEST)
                .disable(glow::BLEND)
                .color_mask([true, true, true, true])
                .apply(gl);
            gl.bind_vertex_array(Some(self.empty_array(gl)));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.enable(glow::DEPTH_TEST);
            output
        }
    }

    /// `render_object_context`'s shield impact, over every lit part of an
    /// object whose own shield shows: `c_object_renderer` chooses it per
    /// object from that object's render info (Ares
    /// `render/render_objects.cpp` 790-793, 919-922), so an attached object
    /// takes none of the opened object's shield, and only a unit whose own
    /// model has a shield impact effect shows damage.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn shield_impact(
        &mut self,
        core: &mut RenderCore,
        game: &dyn Gen3Game,
        drawing: &Gen3Frame<'_>,
    ) {
        let Gen3Frame {
            gl, frame, slot, ..
        } = *drawing;
        // Halo 3's and ODST's rule, per object; other games share one.
        let shields = game.object_shields(frame);
        let object_of = |batch: &RenderModelPreviewBatch| {
            let owner = frame
                .preview
                .materials
                .get(batch.material_index as usize)
                .map_or(0, |material| material.object);
            shields.map(|shields| object_shield_of(shields, owner))
        };
        let showing = |batch: &RenderModelPreviewBatch| {
            gen3_shield_showing(
                frame.function_values_of(batch.material_index as usize),
                object_of(batch),
            )
        };
        let any_showing = drawing
            .batches
            .iter()
            .any(|(batch, material)| material.shield.is_some() && showing(batch));
        if !any_showing {
            return;
        }
        unsafe {
            gen3_set_blend(gl, Gen3Blend::Additive);
            for (batch, material) in &drawing.batches {
                if !showing(batch) {
                    continue;
                }
                if let Some(shield) = material.shield.as_ref() {
                    // `render_object_shield_impact`: by the settings that win.
                    // Where the game gates per object
                    // (`get_shield_impact_parameters_override`, halo3.dll
                    // 0x1806E52D0), each object's own model override, else
                    // the global settings the material carries; otherwise
                    // the opened object's override, which its parts alone
                    // take.
                    let object = object_of(batch);
                    let settings = match object {
                        Some(object) => object.settings.as_deref(),
                        None => {
                            let opened = frame
                                .preview
                                .materials
                                .get(batch.material_index as usize)
                                .is_none_or(|owner| owner.object == 0);
                            game.shield_settings(frame).filter(|_| opened)
                        }
                    }
                    .unwrap_or(&*shield.settings);
                    let pass = shield
                        .procedural
                        .as_ref()
                        .filter(|_| settings.procedural)
                        .unwrap_or(&shield.pass);
                    let bound = shields.and_then(|shields| {
                        let owner = object.map_or(0, |object| object.object);
                        gen3_bound_sphere(shields, owner, frame.bones.as_deref().map(Vec::as_slice))
                    });
                    let shield = Some(ShieldImpactDraw { settings, object, bound });
                    self.draw_pass(core, FrameSlot { gl, frame, slot }, batch, material, pass, shield);
                }
            }
            gl.color_mask(true, true, true, true);
        }
    }

    /// The object's depth, which tells a composite what it covers, copied
    /// from the lit target; `framebuffer` left bound.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn object_depth(
        &mut self,
        gl: &glow::Context,
        framebuffer: glow::NativeFramebuffer,
    ) -> Option<glow::NativeTexture> {
        self.targets.as_ref().map(|targets| unsafe {
            blit_depth(
                gl,
                targets.accumulation_framebuffer,
                targets.depth_copy_framebuffer,
                targets.size,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            targets.depth_copy
        })
    }
}

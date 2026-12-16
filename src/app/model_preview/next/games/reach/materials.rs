//! Reach's object materials on the wgpu renderer: a render method's passes
//! translated through [`ReachShaders`] with the wgpu back end, and everything
//! they read resolved as the GL preview resolves it (`gen3::materials::prepare`
//! with Reach's rules, `reach::lighting::reach_frame_values`), so the GL
//! preview stays the pixel oracle.
//!
//! Where Reach differs from Halo 3's [`Halo3Material`](crate::app::model_preview::next::games::halo3::materials::Halo3Material),
//! each from the GL preview's own rule:
//!
//! - **Entries** (`compile_passes`): the lit entry is the first of
//!   `static_sh`, `static_per_vertex`, `default`, `albedo`; a blended method
//!   with `single_pass_single_probe` lights with it instead
//!   (`Gen3Rules::single_pass_entries`, Reach's rule). An opaque method with
//!   `albedo` draws it first.
//! - **The binormal's handedness.** Reach's `always_local_to_view` takes it
//!   from the position's w (`binormal_scale = w * 2 - 1`, kit
//!   `templated\deform.fx`). The GL preview's three-component positions leave
//!   w at 1, so it patches the text to take the sign from the authored
//!   binormal (blam-shade's `shader_compiler_gen3`, `AUTHORED_BINORMAL_SCALE`). Here the
//!   position stream is four floats and w carries that same sign as the game
//!   stores it (0 or 1), so the translated text is not touched. Nothing else
//!   of the vertex reads w (the deforms carry it through; only the object
//!   imposter, not drawn here, reads it as a node index).
//! - **Faces.** Foliage (`rmfl`) draws both faces of its own passes
//!   (`reach_draws_two_sided`, `c_render_method::get_culling_mode`).
//! - **Globals.** The object view's are `reach_frame_values` (the dual vMF,
//!   the analytical light, the exposure by stops), with
//!   `simple_light_count` 0 ahead of them (`ReachPassHooks::light_value`
//!   with no inline lights). A level draw takes its instance's
//!   [`ReachObjectLighting`] through [`reach_level_global`].
//! - **Inlined and re-render lights** (W6's [`super::lights`], wired here by
//!   W7b): a level draw's static passes read the view's inline lights as
//!   `simple_light_count` / `simple_lights` (`add_simple_light_callback`,
//!   X `0x826A4C90`); a re-render light's draw (one of
//!   [`super::lights::DYNAMIC_LIGHT_ENTRIES`]) takes the method's
//!   `dynamic_light_hq_shadows` pass (else `dynamic_light`), additive, with
//!   that light as simple light 0, `Shadow_Projection`,
//!   `p_vmf_lighting_constant_1`, `dynamic_light_shadowing` and the light's
//!   map at `shadow_depth_map_1` (kit `templated\entry_points.hlsl`
//!   `default_dynamic_light_ps`; `shadows\shadow_generate.hlsl` names the
//!   sampler); the gel reads white.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use blam_tags::render_method::RenderMethod;

use super::shaders::ReachShaders;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::render::render_exposure::stops_alt_exposure;
use blam_sim::render::render_exposure::stops_exposure;
use blam_sim::render::parameter_animation_gen3::Gen3Animated;
use blam_sim::render::render_blend::Gen3Blend;
use crate::app::model_preview::gen3::shaders::Gen3Material;
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::next::cache::shaders::{ShaderCache, ShaderStage, StageSource};
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo3::materials::{
    ALBEDO, BoundTexture, Halo3LevelObjectState, MemberValue, camera_matrices, clamp_prt_ravi, direct_depth_decode, level_global, material_texture, node_rows, pass_state, patch_stage, prt_stream, sampler_groups, write_member,
};
use crate::app::model_preview::next::games::halo3::shaders::Halo3Vertex;
use crate::app::model_preview::next::gpu::{BlendKey, CullKey, DepthBiasKey, PassState, ShaderId};
use crate::app::model_preview::next::scene::material::{MaterialTexture, SortLayer, StorageData};
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat, VertexLayout};
use crate::app::model_preview::next::scene::{DrawContext, EntryName, InstanceLighting, MaterialPasses, PassRef, VertexKind};
use blam_sim::render::render_objects_static_lighting_reach::{ReachObjectLighting, reach_default_object_lighting};
use blam_shade::hlsl::emit::Stage;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, TextureOrigin, UniformBlock, ValueType, WgpuInterface, texture_binding_name};

/// The material's lit pass (see the module doc): opaque parts into the
/// accumulation after the albedo pass, blended parts among the transparents.
pub const LIT: EntryName = EntryName("reach_object_lit");

/// A decal family drawn before the lights (`render_albedo_decals`): its
/// `default` entry into the albedo target over what the albedo pass laid,
/// to be lit with what is under it (`gen3::pipeline::stages::albedo_decals`).
/// A decal whose `render_pass` is `post_lighting` answers [`LIT`] instead and
/// sorts with the transparents.
pub const DECAL: EntryName = EntryName("reach_albedo_decal");

/// A re-render light's draw: the method's `dynamic_light` pass, whichever of
/// [`super::lights::DYNAMIC_LIGHT_ENTRIES`] the stage asks for.
pub const DYNAMIC_LIGHT: EntryName = EntryName("reach_dynamic_light");

/// The object view's self shadow map (`render_fullscreen_shadow_buffer`'s
/// `render_shadow_generate`, the GL preview's `generate_shadow_depth`): an
/// opaque, non-decal material with a `shadow_generate` pass draws its parts'
/// depth from the light ([`ReachMaterial::add_object_shadow_generate`]).
pub const OBJECT_SHADOW_GENERATE: EntryName = EntryName("reach_object_shadow_generate");

/// The object view's active camo (`render_active_camo_object_context`, the
/// GL preview's `Gen3State::draw_camo`): a material's `active_camo` pass,
/// its return rewritten as the GL preview's (`camo_pass`: the
/// light it samples written back encoded, squared and down three stops, so
/// the composite's `pow(8x, ½)` gives the picture back), over the lit object
/// under [`camo_state`], reading what the object hides at
/// `scene_ldr_texture` ([`ReachMaterial::set_scene_behind`]) and, for this
/// draw alone, `k_vs_active_camo_factor` and `p_lighting_constant_9` (which
/// `k_ps_active_camo_factor` is initialised from) as the camo's factor
/// ([`ReachObjectValues::camo_factor`]; `ReachGame::camo`).
pub const CAMO: EntryName = EntryName("reach_object_camo");

/// The object view's PRT lit pass (S2-RE; `compile_passes`' `prt[0]` slot,
/// drawn in place of the lit pass by `gen3_lit_pass` where the part's mesh
/// baked `PRT Ambient`): an opaque method's `static_prt_ambient`, a blended
/// method's `single_pass_single_probe_ambient` when it lights by
/// `single_pass_single_probe` (`Gen3Rules::single_pass_entries`, Reach's
/// rule). Reach keeps only the ambient term: its tool lights linear and
/// quadratic meshes by `static_sh` (`gen3::prt`, `sub_140B14EB0`), and the
/// preview reads those as no PRT. Both entries read the coefficient as a
/// `float` at `BLENDWEIGHT1` (kit `templated\entry_points`,
/// `static_prt_ambient_vs`, `#if defined(pc) || (DX_VERSION == 11)`), the
/// PRT stream beside the skinned vertex ([`reach_prt_layout_id`]).
pub const PRT_AMBIENT: EntryName = EntryName("reach_object_prt_ambient");

/// The rmdf entry [`PRT_AMBIENT`] translates for a method of `blend`
/// (see there); `None` where the method has neither.
pub fn reach_prt_entry(entry_points: &[String], blend: Gen3Blend) -> Option<&'static str> {
    let has = |entry: &str| entry_points.iter().any(|known| known == entry);
    if blend == Gen3Blend::Opaque {
        has("static_prt_ambient").then_some("static_prt_ambient")
    } else {
        (has("single_pass_single_probe") && has("single_pass_single_probe_ambient")).then_some("single_pass_single_probe_ambient")
    }
}

/// The layout id of [`reach_skinned_layout`] with the PRT stream bound
/// beside it (Halo 3's [`prt_stream`]: nine floats a vertex, the first
/// four at `BLENDWEIGHT1`): what every pass drawing a mesh that carries the
/// stream names (the executor skips a pass whose layout is not its mesh's).
pub fn reach_prt_layout_id() -> crate::app::model_preview::next::gpu::VertexLayoutId {
    crate::app::model_preview::next::scene::mesh::layout_id_with(&reach_skinned_layout(), [&prt_stream(None)])
}

/// The camo pass's state (`camo_state`): the blended parts' state (depth
/// tested, not written) with `SRC_ALPHA, ONE_MINUS_SRC_ALPHA` on colour and
/// alpha; opaque camo (full transparency, `ReachCamoDraw::opaque`) draws
/// with no blend, depth written. Culled as the model is.
pub fn camo_state(opaque: bool, two_sided: bool) -> PassState {
    let cull = if two_sided { CullKey::NONE } else { CullKey::BACK };
    if opaque {
        return PassState { cull, ..PassState::opaque() };
    }
    let alpha = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
    PassState { cull, ..PassState::blended(BlendKey::new(Some(wgpu::BlendState { color: alpha, alpha }))) }
}

/// The GL preview's camo rewrite (`camo_pass`) of a translated
/// `active_camo` pixel stage; an error when its text no longer ends as the
/// rewrite expects (the GL preview notes "active camo not drawn").
pub fn camo_rewrite(pixel: &str) -> Result<String, String> {
    let pass = blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass { fullscreen: false, vertex: String::new(), pixel: pixel.to_owned(), uniforms: Vec::new(), textures: Vec::new() };
    camo_pass(&pass).map(|pass| pass.pixel)
}

/// `_z_buffer_mode_decals`' bias on the reversed float depth: the slope is
/// the GL preview's (`DECAL_SLOPE_BIAS` −0.5, negated), the constant Halo 3's
/// measured float bias ([`DECAL_FLOAT_BIAS`](crate::app::model_preview::next::games::halo3::decals::DECAL_FLOAT_BIAS),
/// 8192 steps, about 0.1% of the fragment's distance). The game's
/// −0.000005 of a fixed 24-bit range has no float equivalent: taken as GL
/// steps (−0.000005 × 2^24 = 84) it is about 1e-5 of the distance, and the
/// lead measured on Halo 3 that decal geometry not bit-coplanar with the
/// surface under it needs more than 100 steps (0 → 8192 turned 45 of 48
/// cameras' decals on). Reach's structure decal parts are separate
/// vertices over the same surfaces, so they take the same constant [not
/// measured on a Reach kit].
pub fn decal_bias() -> DepthBiasKey {
    DepthBiasKey::new(crate::app::model_preview::next::games::halo3::decals::DECAL_FLOAT_BIAS, 0.5)
}

/// The state a decal's `default` draws under (`albedo_decals`): its blend,
/// depth tested and not written, the decal bias; into the albedo target
/// only, its RGB alone where the decal leaves the specular mask in alpha
/// (`render_mesh_part_default`, Reach X360 `0x826754D8`: only a `modulate`
/// specular writes alpha), and never the normal target.
pub fn decal_state(blend: Gen3Blend, two_sided: bool, modulates_specular: bool) -> PassState {
    let mut state = pass_state(DECAL, blend, two_sided);
    state.depth_write = false;
    state.bias = decal_bias();
    let mask = if modulates_specular { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::COLOR };
    state.write_mask = [mask.bits() as u8, 0, 0, 0];
    state
}

/// A post-lighting decal's state: blended among the transparents
/// (`blended_material_state`) with the decal bias.
pub fn post_lighting_decal_state(blend: Gen3Blend, two_sided: bool) -> PassState {
    let mut state = pass_state(LIT, blend, two_sided);
    state.depth_write = false;
    state.bias = decal_bias();
    state
}

/// The level frame's lit entries a Reach material answers with its own
/// [`LIT`] pass: opaque parts in static lighting, blended parts in the
/// transparents (the part's kind picks the stage).
fn canonical(entry: EntryName) -> EntryName {
    use super::level_frame::{STATIC_LIGHTING, TRANSPARENT};
    if entry == STATIC_LIGHTING || entry == TRANSPARENT {
        LIT
    } else if super::lights::DYNAMIC_LIGHT_ENTRIES.contains(&entry) {
        DYNAMIC_LIGHT
    } else {
        entry
    }
}

/// The rmdf entry a re-render light's draw takes: `dynamic_light_hq_shadows`
/// where the definition has it (MCC's `high_quality_shadows` globals, 1 by
/// default, 1-reach §1.3), else `dynamic_light`; `None` with neither.
pub fn dynamic_light_entry(entry_points: &[String]) -> Option<&'static str> {
    ["dynamic_light_hq_shadows", "dynamic_light"].into_iter().find(|entry| entry_points.iter().any(|known| known == entry))
}

/// Whether uniform `name` is the static passes' `simple_lights` rows.
pub(super) fn is_simple_lights(name: &str) -> bool {
    name == "simple_lights" || name.ends_with(".simple_lights") || name.ends_with("_simple_lights")
}

/// The level's inline and re-render lights a material reads, and the
/// re-render lights' shadow map.
#[derive(Default, Clone)]
pub struct SimpleLightBindings {
    pub inline: Option<Arc<super::lights::ReachInlineLights>>,
    pub rerender: Option<Arc<super::lights::ReachRerenderLights>>,
    pub map: Option<crate::app::model_preview::next::stages::desc::TargetRef>,
}

/// What a draw's simple-light globals are, by name, for `entry` (the stage's
/// own entry): a re-render light's draw reads its light (simple light 0) and
/// shadow constants, every other draw the view's inline lights; `None` for
/// a name that is not theirs, or with no lights set.
pub fn simple_light_global(name: &str, entry: EntryName, lights: &SimpleLightBindings) -> Option<Gen3Value> {
    let dynamic = lights.rerender.as_ref().and_then(|r| r.constants(entry));
    if let Some(d) = &dynamic {
        match name {
            // HLSL row i of `mul(p, Shadow_Projection)` is column i of the
            // column-major matrix (as `View_Projection`'s bytes).
            "Shadow_Projection" => return Some(Gen3Value::FloatArray(d.shadow_projection.to_vec())),
            "p_vmf_lighting_constant_1" => return Some(Gen3Value::Floats(d.shadow_forward)),
            "dynamic_light_shadowing" => return Some(Gen3Value::Integer(i32::from(d.shadowing))),
            _ => {}
        }
    }
    let inline = lights.inline.as_ref().map(|i| i.constants());
    let simple = dynamic.as_ref().map(|d| &d.simple).or(inline.as_deref())?;
    if name == "simple_light_count" {
        Some(Gen3Value::Integer(simple.count as i32))
    } else if is_simple_lights(name) {
        Some(Gen3Value::FloatArray(simple.rows.clone()))
    } else {
        None
    }
}

/// The shader group `c_render_method::get_culling_mode` draws with no face
/// culled: `shader_foliage`.
pub const FOLIAGE_GROUP: u32 = u32::from_be_bytes(*b"rmfl");

/// Bytes of one [`reach_skinned_layout`] vertex.
pub const REACH_SKINNED_STRIDE: u32 = 80;

/// The skinned vertex every Reach object part is drawn from, at the
/// attribute locations of `core::hlsl::wgpu` (by semantic): `s_skinned_vertex`
/// (kit `hlsl_vertex_types.fx`: `float4 position`, `float2 texcoord`,
/// `float3 normal`, `float3 tangent`, `float4 node_indices` under DX9's
/// declaration as the translated stages read it, `float4 node_weights`), all
/// floats, the position's w the binormal's handedness. 80 bytes.
pub fn reach_skinned_layout() -> VertexLayout {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    let attribute = |semantic: &str, format, offset| VertexAttribute { location: at(semantic), format, offset };
    VertexLayout {
        stride: REACH_SKINNED_STRIDE,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x4, 0),
            attribute("NORMAL0", VertexFormat::Float32x3, 16),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 28),
            attribute("TANGENT0", VertexFormat::Float32x3, 36),
            attribute("BLENDINDICES0", VertexFormat::Float32x4, 48),
            attribute("BLENDWEIGHT0", VertexFormat::Float32x4, 64),
        ],
    }
}

/// The semantics [`reach_skinned_layout`] feeds, with the types a stage may
/// read them as.
const SKINNED_SEMANTICS: [(&str, &[ValueType]); 6] = [
    ("POSITION0", &[ValueType::Vec3, ValueType::Vec4]),
    ("NORMAL0", &[ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD0", &[ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
    ("TANGENT0", &[ValueType::Vec3, ValueType::Vec4]),
    ("BLENDINDICES0", &[ValueType::Vec4]),
    ("BLENDWEIGHT0", &[ValueType::Vec4]),
];

/// [`SKINNED_SEMANTICS`] with the PRT stream's first attribute beside them
/// (the PRT entries read one coefficient as a `float` from the stream's
/// four-wide `BLENDWEIGHT1`: a narrower input takes its first).
const PRT_SKINNED_SEMANTICS: [(&str, &[ValueType]); 7] = [
    ("POSITION0", &[ValueType::Vec3, ValueType::Vec4]),
    ("NORMAL0", &[ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD0", &[ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
    ("TANGENT0", &[ValueType::Vec3, ValueType::Vec4]),
    ("BLENDINDICES0", &[ValueType::Vec4]),
    ("BLENDWEIGHT0", &[ValueType::Vec4]),
    ("BLENDWEIGHT1", &[ValueType::Float, ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
];

/// Why a pass's attributes cannot be fed from [`reach_skinned_layout`] (an
/// explicit pass drawn over an object's parts: the shield impact).
pub(super) fn skinned_attributes_fed(interface: &WgpuInterface) -> Result<(), String> {
    attributes_fed_by(interface, &SKINNED_SEMANTICS)
}

/// The semantics a vertex layout feeds, with the types a stage may read
/// them as.
pub type FedSemantics = &'static [(&'static str, &'static [ValueType])];

/// Why a pass's attributes cannot be fed from [`reach_skinned_layout`].
/// The camo pass, made to write what it samples back as the light it was.
/// The game copies its HDR target and writes it straight back; the preview's
/// copy is of the finished picture, which the composite took the root of.
/// An error when the translation no longer ends as the rewrite expects.
fn camo_pass(pass: &blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass) -> Result<blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass, String> {
    use blam_sim::render::render_exposure::REACH_DARK_MULTIPLIER;
    const RETURN: &str = "return vec4(l_color.rgb, g_k_ps_active_camo_factor.x);";
    if !pass.pixel.contains(RETURN) {
        return Err(format!("the camo pass does not end `{RETURN}`, which the preview rewrites"));
    }
    let pixel = pass.pixel.replace(
        RETURN,
        &format!(
            "vec3 l_camo_encoded = mix(l_color.rgb * 12.92, 1.055 * pow(l_color.rgb, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), l_color.rgb));
return vec4(l_camo_encoded * l_camo_encoded / {REACH_DARK_MULTIPLIER:?}, g_k_ps_active_camo_factor.x);"
        ),
    );
    Ok(blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass {
        fullscreen: pass.fullscreen,
        vertex: pass.vertex.clone(),
        pixel,
        uniforms: pass.uniforms.clone(),
        textures: pass.textures.clone(),
    })
}

#[cfg(test)]
mod camo_pass_tests {
    use super::camo_pass;
    use blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass;

    /// A camo pass whose translation no longer ends as the rewrite expects
    /// says so, for the panel (owner answer 10), rather than vanishing;
    /// one that does is rewritten.
    #[test]
    fn a_camo_pass_the_rewrite_does_not_match_is_an_error() {
        let pass = |pixel: &str| Gen3Pass {
            fullscreen: false,
            vertex: String::new(),
            pixel: pixel.to_owned(),
            uniforms: Vec::new(),
            textures: Vec::new(),
        };
        let error = camo_pass(&pass("return vec4(0.0);")).unwrap_err();
        assert!(error.contains("rewrites"), "{error}");
        let rewritten =
            camo_pass(&pass("return vec4(l_color.rgb, g_k_ps_active_camo_factor.x);")).unwrap();
        assert!(rewritten.pixel.contains("l_camo_encoded"));
    }

}

#[cfg(test)]
fn attributes_fed(interface: &WgpuInterface) -> Result<(), String> {
    attributes_fed_by(interface, &SKINNED_SEMANTICS)
}

/// Why a pass's attributes cannot be fed from a layout feeding `semantics`.
fn attributes_fed_by(interface: &WgpuInterface, semantics: FedSemantics) -> Result<(), String> {
    for attribute in &interface.attributes {
        let Some((_, types)) = semantics.iter().find(|(semantic, _)| *semantic == attribute.semantic) else {
            return Err(format!("it reads {}, which the vertex has not", attribute.semantic));
        };
        if !types.contains(&attribute.ty) {
            return Err(format!("it reads {} as {:?}", attribute.semantic, attribute.ty));
        }
    }
    Ok(())
}

/// The position's w for a vertex of `normal`, `tangent` and authored
/// `binormal`: 1 where the binormal lies on `normal × tangent`'s side (scale
/// +1), 0 where it is mirrored (scale −1). The GL preview's patch:
/// `(dot(cross(N, T), B) < 0) ? -1 : 1`.
pub fn handedness_w(normal: [f32; 3], tangent: [f32; 3], binormal: [f32; 3]) -> f32 {
    let [n, t] = [normal, tangent];
    let cross = [n[1] * t[2] - n[2] * t[1], n[2] * t[0] - n[0] * t[2], n[0] * t[1] - n[1] * t[0]];
    let side = cross[0] * binormal[0] + cross[1] * binormal[1] + cross[2] * binormal[2];
    if side < 0.0 { 0.0 } else { 1.0 }
}

/// The entries the GL preview draws a Reach method with (`compile_passes`):
/// `(ALBEDO, "albedo")` first for an opaque method that has it, then the lit
/// entry. `None` where the definition has no lit entry.
pub fn reach_entries(entry_points: &[String], blend: Gen3Blend) -> Option<Vec<(EntryName, &'static str)>> {
    let has = |entry: &str| entry_points.iter().any(|known| known == entry);
    let opaque = blend == Gen3Blend::Opaque;
    let mut lit = ["static_sh", "static_per_vertex", "default", "albedo"].into_iter().find(|entry| has(entry))?;
    if !opaque && has("single_pass_single_probe") {
        lit = "single_pass_single_probe";
    }
    let mut entries = vec![(LIT, lit)];
    if opaque && has("albedo") {
        entries.insert(0, (ALBEDO, "albedo"));
    }
    Some(entries)
}

/// The render method at `path` as the GL preview resolves it for Reach
/// before it translates (`materials::resolve`): `version_update` (Reach runs
/// it on every `shader` it loads; old Spartan helmets keep a `misc` option
/// that otherwise turns every map on them by a radian) and the `reference`
/// template laid under it (tool's `postprocess_as_child`, 0x141166270).
/// Reading the tag's own options alone translates another permutation than
/// the GL preview's (the spartans gate's helmet).
pub(in crate::app::model_preview) fn reach_read_method(reader: &crate::app::model_preview::load::TagReader, path: &str, extension: &str, group: u32) -> Result<RenderMethod, String> {
    use crate::app::model_preview::gen3::materials::{reference_shader, shader_version_update};
    let tag = reader.load(path, extension, group.to_be_bytes()).map_err(|error| format!("{path}: {error}"))?;
    let mut method = RenderMethod::from_tag(&tag).map_err(|error| format!("{path}: {error:?}"))?;
    if reader.rules().sim.reference_shaders
        && let Some(definition) = reader.render_method_definition(&method.definition_path)
    {
        shader_version_update(&mut method, &definition);
        let mut cache = HashMap::new();
        let reference = reference_shader(reader, &method, path, &definition, &mut cache);
        method.apply_reference_shader(&definition, reference.as_deref());
        // After the reference merge, as the load postprocess runs it
        // (`shader_version_update`).
        method.specular_color_by_angle_to_components(&definition);
    }
    Ok(method)
}

/// The texture uniforms of `method` whose parameter is the engine's
/// `dynamic environment map 1` / `2` extern (`UserParameterTexture_<name>`),
/// which a level draw takes from its instance's cubemap
/// (`render_method_submit_dynamic_cubemap`, M `0x140809250`), as B-6's
/// `method_parameters` finds them for Halo 3.
pub(in crate::app::model_preview) fn reach_dynamic_cubemaps(reader: &crate::app::model_preview::load::TagReader, method: &RenderMethod) -> Vec<String> {
    use blam_tags::render_method::{ParameterSource, ResolvedRenderMethod};
    let Some(definition) = reader.render_method_definition(&method.definition_path) else { return Vec::new() };
    let resolved = ResolvedRenderMethod::resolve(method, &definition, |path| reader.render_method_option(path).map(|option| (*option).clone()));
    resolved
        .parameters
        .iter()
        .filter(|parameter| match &parameter.source {
            ParameterSource::Extern(source) => {
                let source: &'static str = source.into();
                source.starts_with("dynamic environment map")
            }
            ParameterSource::Inline(_) => false,
        })
        .map(|parameter| format!("UserParameterTexture_{}", parameter.name))
        .collect()
}

/// The engine's default cube (`rasterizer_globals`' default dynamic cubemap,
/// as `gen3_extern_bitmap` binds it with no level).
pub const DEFAULT_DYNAMIC_CUBEMAP: &str = "shaders\\default_bitmaps\\bitmaps\\default_dynamic_cube_map";

/// A Reach level's cubemaps by checksum (R-E's `structure_bsp_build_cubemaps_from_scenario_reach`):
/// per BSP its cubemap bitmap and each cluster's image. A draw's image is its
/// instance's own (`cubemap sample 0` of a placed instance, a cluster's
/// first list element), else its cluster's; with no bitmap or image, the
/// default cube.
#[derive(Clone, Default)]
pub struct ReachCubemapTable {
    pub source: Option<crate::core::source::TagSource>,
    /// `(bsp, bitmap path, image per cluster)`.
    pub bsps: Vec<(u8, Option<String>, Vec<Option<u16>>)>,
}

impl ReachCubemapTable {
    /// The bitmap and image `instance` binds, `None` for the default cube.
    pub fn choice(&self, cluster: Option<(u8, u16)>, own: Option<u16>) -> Option<(&str, u16)> {
        let (bsp, cluster) = cluster?;
        let (_, path, clusters) = self.bsps.iter().find(|(b, _, _)| *b == bsp)?;
        let image = own.or_else(|| clusters.get(usize::from(cluster)).copied().flatten())?;
        Some((path.as_deref()?, image))
    }

    /// The cube `instance` binds.
    pub fn texture(&self, cluster: Option<(u8, u16)>, own: Option<u16>) -> MaterialTexture {
        let sampler = crate::app::model_preview::next::gpu::SamplerState {
            address: [wgpu::AddressMode::ClampToEdge; 3],
            filter: crate::app::model_preview::next::gpu::Filter::Trilinear,
            anisotropy: 1,
            border: None,
            lod: [None; 2],
        };
        let Some(source) = &self.source else {
            return crate::app::model_preview::next::games::halo3::level_frame::constant_texture(InterfaceTextureKind::Cube, [255; 4]);
        };
        let (path, image) = self.choice(cluster, own).unwrap_or((DEFAULT_DYNAMIC_CUBEMAP, 0));
        crate::app::model_preview::next::games::halo3::level_frame::BitmapSource { source: source.clone(), path: path.to_owned(), image: image as i16, kind: InterfaceTextureKind::Cube }.texture(sampler)
    }
}

/// The halogram's `global_depth_constants` (`self_illumination_halogram.fx`),
/// whose option (`illum_palettized_plasma`, `_change_color`,
/// `illum_palettized_depth_fade`) binds it to the `depth constants` extern.
pub const REACH_DEPTH_CONSTANTS: &str = "UserParameter_global_depth_constants";
/// Its `global_camera_forward`, bound to the `camera forward` extern.
pub const REACH_CAMERA_FORWARD: &str = "UserParameter_global_camera_forward";

/// The foliage's `g_tree_animation_coeff` (`templated\foliage.hlsl`), which
/// every `foliage_options` material option binds to the `tree animation
/// timer` extern: the phase `vibration` sways each branch by
/// (`abs(frac(offset + coeff) − 0.5)·2`), its reach scaled by the method's
/// `animation_amplitude_horizontal`. Halo 3 and ODST name it the same.
pub const TREE_ANIMATION_COEFF: &str = "UserParameter_g_tree_animation_coeff";

/// Reach's `tree animation timer` extern at `time` seconds (REACH-WIND). MCC
/// Reach (haloreach.dll `0x18026268A`; Sapien's extern switch
/// `0x140B593D0`, case 29): `((N mod 0x19999) / 2¹⁶) · 0.625`, `N` the
/// render clock's 16.16 seconds (`+= (int)(dt·65536)` a frame, dll
/// `0x180285BFC` / Sapien `0x140B87330`, `dt` the frame's game time): a
/// 0..1 saw that wraps every 1.6 s. The preview's `N` is its time's (the
/// game's per-frame truncation drifts it by under 1/65536 s a frame). Left
/// at the parameter's default 0, as before, every branch held its offset
/// and the pines only breathed with their 40 s amplitude.
pub fn reach_tree_animation_timer(time: f32) -> f32 {
    let n = ((f64::from(time) * 65536.0).floor() as i64).rem_euclid(1 << 32) as u32;
    (n % 0x19999) as f32 * (1.0 / 65536.0) * 0.625
}

/// The level stage whose draws may sample the scene depth for
/// `compute_depth_fade`: the transparents, which hold it read-only
/// (`level_frame::reach_frame`); the fade is 1 for an opaque blend.
pub const REACH_DEPTH_READ_STAGE: &str = "transparents";

/// `global_depth_constants` for `view`: `compute_depth_fade` reads the
/// scene's distance as `1 / (z − d·y)` from the depth `d`, so `z = a` and
/// `y = −b` of [`direct_depth_decode`]. `x` and `w` are read by nothing
/// (`x` only in a commented-out decode), and stay 0.
pub fn reach_depth_constants(view: &View) -> Option<[f32; 4]> {
    direct_depth_decode(view).map(|(a, b)| [0.0, -b, a, 0.0])
}

/// `textures` (a pass's, in binding order) with the engine's `depth_buffer`
/// (`hlsl_constant_global_list`: sampler 11, point) on the frame's depth,
/// which [`reach_depth_constants`] decodes. Left on the placeholder, the
/// palettized halograms' depth fade read nothing and never faded (the
/// `depthglow`, shield dome and forcefield shaders).
pub fn bind_depth_buffer(interface: &WgpuInterface, textures: &mut [MaterialTexture]) {
    let mut bindings: Vec<_> = interface.textures.iter().collect();
    bindings.sort_by_key(|binding| binding.binding);
    for (binding, texture) in bindings.iter().zip(textures.iter_mut()) {
        if engine_name(&binding.name) == "depth_buffer" && binding.kind == InterfaceTextureKind::D2 {
            *texture = MaterialTexture::frame(crate::app::model_preview::next::stages::desc::TargetRef::Depth, crate::app::model_preview::next::gpu::SamplerState::point_clamp());
        }
    }
}

/// FALLS-3: the vertex fog of a pass drawn among the transparents. Reach's
/// single-pass entries fog themselves: `compute_scattering` (the kit's
/// `shared\atmosphere.hlsl_include`, called from
/// `templated\entry_points.hlsl_include`'s single-pass vertex stages) reads
/// `get_atmosphere_fog_optimized_LUT(k_vs_sampler_atm_fog_table,
/// k_vs_LUT_constants, k_vs_fog_constants, …, k_vs_boolean_enable_atm_fog)`,
/// and the pixel stage takes `colour · extinction + inscatter`. Those are
/// the screen fog's own LUT and fog-light constants for the view
/// ([`super::screen_fog::fog_member`]), and the fog table stage 12 makes.
pub(in crate::app::model_preview) fn is_transparent_fog_constant(name: &str) -> bool {
    name == "k_vs_boolean_enable_atm_fog"
        || (name.starts_with("k_vs_") && ["atmosphere_lut_constants", "LUT_constants", "atmosphere_fog_constants", "fog_constants"].iter().any(|block| name.contains(&format!("{block}."))))
}

/// Whether `method`'s transparent draws take the view's fog: its `shader
/// flags` lack `don't fog me` (`render_method_submit_volatile_per_shader`,
/// [`is_transparent_fog_constant`]). One rule for every class: structure,
/// objects and the sky.
pub fn takes_transparent_fog(method: &RenderMethod) -> bool {
    !method.flags.contains(blam_tags::render_method::GlobalRenderMethodFlags::DontFogMe)
}

/// The value of transparent fog constant `name` ([`is_transparent_fog_constant`])
/// with `fog`: the enable bool off without it.
pub(in crate::app::model_preview) fn reach_transparent_fog(name: &str, fog: Option<&super::screen_fog::FogValues>) -> Option<Gen3Value> {
    if name == "k_vs_boolean_enable_atm_fog" {
        return Some(Gen3Value::Integer(i32::from(fog.is_some())));
    }
    match super::screen_fog::fog_member(name, fog?)? {
        crate::app::model_preview::next::games::halo3::materials::MemberValue::Value(value) => Some(value),
        _ => None,
    }
}

/// `textures` with the vertex stage's fog table (`k_vs_sampler_atm_fog_table`,
/// bilinear, clamped: `tfetch2D … MagFilter=linear`) on the frame's fog table.
pub fn bind_fog_table(interface: &WgpuInterface, textures: &mut [MaterialTexture]) {
    use crate::app::model_preview::next::gpu::SamplerState;
    let mut bindings: Vec<_> = interface.textures.iter().collect();
    bindings.sort_by_key(|binding| binding.binding);
    for (binding, texture) in bindings.iter().zip(textures.iter_mut()) {
        if engine_name(&binding.name).ends_with("atm_fog_table") && binding.kind == InterfaceTextureKind::D2 {
            *texture = MaterialTexture::frame(super::level_frame::FOG_TABLE_TARGET, SamplerState::bilinear_clamp());
        }
    }
}

/// What a Reach level's globals hold for an object drawn from `view`, lit by
/// `light` (its probe; the default sample's where it has none), by uniform
/// name: `reach_frame_value`'s rules with a level's light in place of the
/// preview's, then Halo 3's frame constants (`level_global`) for the rest,
/// but never Halo 3's lighting constants past the four vMF.
pub(in crate::app::model_preview) fn reach_level_global(name: &str, view: &View, light: Option<&ReachObjectLighting>) -> Option<Gen3Value> {
    let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
    let fallback = reach_default_object_lighting(0.0);
    let light = light.unwrap_or(&fallback);
    if let Some(index) = name
        .strip_prefix("p_lighting_constant_")
        .or_else(|| name.strip_prefix("v_lighting_constant_"))
        .and_then(|index| index.parse::<usize>().ok())
    {
        return light.dual_vmf.get(index).copied().map(Gen3Value::Floats);
    }
    match name {
        "k_ps_analytical_light_direction" | "v_analytical_light_direction" => {
            let [x, y, z] = light.direction;
            floats([x, y, z, 0.0])
        }
        "k_ps_analytical_light_intensity" | "v_analytical_light_intensity" => {
            let [r, g, b] = light.intensity;
            floats([r, g, b, 0.0])
        }
        "k_ps_bool_is_uber_light_directional" => Some(Gen3Value::Integer(1)),
        "k_ps_bounce_light_direction" => floats(light.bounce.map_or([0.0; 4], |(direction, _)| direction)),
        "k_ps_bounce_light_intensity" => floats(light.bounce.map_or([0.0; 4], |(_, [r, g, b])| [r, g, b, 0.0])),
        "shadow_mask_enabled" | "vs_boolean_enable_wet_effect" | "ps_boolean_enable_wet_effect" | "simple_light_count" => Some(Gen3Value::Integer(0)),
        "dynamic_environment_blend" => floats([0.0, 0.0, 0.0, 1.0]),
        "g_exposure" => floats(stops_exposure(0.0)),
        "g_alt_exposure" => floats(stops_alt_exposure(0.0)),
        "object_velocity" | "antialias_scalars" => floats([0.0; 4]),
        // The `depth constants` and `camera forward` externs (the halogram's
        // palettized self-illumination, `compute_depth_fade`:
        // `1 / (z − d·y)` the scene's distance, the fragment's along the
        // forward axis): the decode of this frame's depth. Only where the
        // view's depth can be decoded; elsewhere unset, as before.
        REACH_DEPTH_CONSTANTS => reach_depth_constants(view).map(Gen3Value::Floats),
        REACH_CAMERA_FORWARD => direct_depth_decode(view).map(|_| {
            let [x, y, z] = view.forward;
            Gen3Value::Floats([x, y, z, 0.0])
        }),
        _ => level_global(name, view, None),
    }
}

/// The texture binding `name` of `kind` reads, the GL preview's way
/// (`draw_pass`'s texture loop): a 2D-array binding always reads the black
/// array (`TextureKind::FlatArray => black_array`: the kit's arrays are the
/// game's own, never authored), and a material map whose image is of
/// another kind than the binding reads the binding kind's fallback, as GL's
/// unit of that target does; anything else is B-5's `material_texture`.
fn bound_texture(gen3: &Gen3Material, name: &str, kind: InterfaceTextureKind, frame: Option<usize>) -> BoundTexture {
    let image_kind = gen3.textures.iter().find(|texture| texture.uniform == name).map(|texture| match &*texture.image {
        Image::Flat(_) => InterfaceTextureKind::D2,
        Image::Cube { .. } => InterfaceTextureKind::Cube,
        Image::Volume { .. } => InterfaceTextureKind::D3,
    });
    let fallback = kind == InterfaceTextureKind::D2Array || image_kind.is_some_and(|image| image != kind);
    // No uniform and no frame target is named "": the fallback of `kind`.
    material_texture(gen3, if fallback { "" } else { name }, kind, frame)
}

/// Tests: whether a bound key is [`bound_texture`]'s stand-in (B-5's
/// `material_texture` solid), what a binding nothing resolves takes.
#[cfg(test)]
pub(crate) fn is_stand_in(key: &crate::app::model_preview::next::cache::textures::TextureKey) -> bool {
    key.tag.starts_with("<halo3 solid")
}

/// The parse kind a pass interface's texture kind declares (what
/// [`crate::app::model_preview::gen3::materials::parameter_textures`] reads a
/// bitmap as).
fn parse_texture_kind(kind: InterfaceTextureKind) -> blam_shade::hlsl::parse::TextureKind {
    use blam_shade::hlsl::parse::TextureKind as Parse;
    match kind {
        InterfaceTextureKind::D2 => Parse::Flat,
        InterfaceTextureKind::D2Array => Parse::FlatArray,
        InterfaceTextureKind::Cube => Parse::Cube,
        InterfaceTextureKind::D3 => Parse::Volume,
    }
}

/// Whether a parameter texture's image is of the shape its binding declares
/// (else [`bound_texture`]'s fallback of that kind binds, as for the
/// material's own).
fn parameter_kind_fits(texture: &blam_sim::render_methods::render_method_types::Gen3Texture, kind: InterfaceTextureKind) -> bool {
    let image = match &*texture.image {
        Image::Flat(_) => InterfaceTextureKind::D2,
        Image::Cube { .. } => InterfaceTextureKind::Cube,
        Image::Volume { .. } => InterfaceTextureKind::D3,
    };
    image == kind
}

/// Each part's node map, by (mesh index, part index): slot `k` of the part's
/// `Nodes` holds the model's node `map[k]`. The game skins a mesh through its
/// own node map (`Nodes[70]` holds one map at a time), so no draw needs more
/// slots than its map has.
pub type NodeMaps = HashMap<(u32, u32), Arc<[usize]>>;

/// `pose` (three rows a model node) as a part's slots: slot `k` takes node
/// `map[k]`'s rows; a node the pose does not reach stays at the bind pose
/// (identity rows).
pub fn mapped_pose(pose: &[[f32; 4]], map: &[usize]) -> Vec<[f32; 4]> {
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    map.iter().flat_map(|&node| std::array::from_fn::<_, 3, _>(|row| pose.get(node * 3 + row).copied().unwrap_or(identity[row]))).collect()
}

/// `name` with `GlobalTexture_` (the translator's prefix for an engine
/// texture) taken off.
fn engine_name(name: &str) -> &str {
    match texture_binding_name(name) {
        // A method parameter is never an engine texture, whatever its name.
        (TextureOrigin::UserParameter, _) => name,
        (_, bare) => bare,
    }
}

/// The lightmap texture a structure pass's binding `name` reads, if it is
/// one of the lightmap's engine textures (`lightmap_sampling.fx`). The
/// per-vertex path's direction LUT is not one: it is a method parameter
/// (`PARAM_SAMPLER_2D(g_direction_lut)`), bound with every other parameter
/// texture ([`ReachMaterial`]'s parameter textures).
pub fn level_texture(name: &str, level: &ReachLevelBindings) -> Option<MaterialTexture> {
    match engine_name(name) {
        "lightprobe_dir_and_bandwidth_ps" => level.direction.clone(),
        "lightprobe_hdr_color_ps" => level.intensity.clone(),
        _ => None,
    }
}

/// A structure pass's lightmap constants for a draw lit by `lighting`:
/// `p_lightmap_compress_constant_0` (the BSP's per-pixel scalar) and
/// `per_vertex_lighting_offset` (`static_per_vertex_vs`: probe =
/// `SV_VertexID − x`; x is a cluster's `pervertex block offset` as stored,
/// so the probe is the vertex less it, an instance's 0: MCC
/// `render_cluster_mesh_part`, `reach_tag_test` `0x14080ABF0`, sets
/// `(float)offset`; y the block's hdr scale).
pub fn level_uniform(name: &str, level: &ReachLevelBindings, lighting: InstanceLighting) -> Option<Gen3Value> {
    match name {
        "p_lightmap_compress_constant_0" => Some(Gen3Value::Floats(level.compress)),
        "per_vertex_lighting_offset" => {
            let hdr = level.per_vertex.as_ref().map_or(0.0, |(_, hdr)| *hdr);
            let first = match lighting {
                InstanceLighting::PerVertex { offset, .. } => offset as i32 as f32,
                _ => 0.0,
            };
            Some(Gen3Value::Floats(blam_sim::render::lighting_interface_reach::per_vertex_lighting_offset_signed(first, hdr)))
        }
        _ => None,
    }
}

/// Level instances' analytical lights ([`ReachMaterial::set_instance_lights`]):
/// scene instance → light table index, and which table entries are omni
/// uber lights (`is_uber_light_directional` 0, the light's byte +24 in
/// `set_lightmap_analytical_light_constants`).
#[derive(Debug, Default)]
pub struct InstanceLights {
    pub by_instance: HashMap<u32, u32>,
    pub omni: std::collections::HashSet<u32>,
    /// Scene instance → its structure instance index, the render method
    /// context a structure instance part submits (MCC
    /// `setup_structure_instance_part`, the 360's 0x826f0cc0: the visible
    /// instance's index), which `unique_id` animations read as
    /// `(index & 0xFFF) × 1.37317` (`evaluate_function`).
    pub unique_ids: HashMap<u32, u16>,
}

/// Sky instances whose model sets `If sky attaches to camera`: scene
/// instance → (the sky's root node position, its `Sky parallax percent`).
/// `adjust_sky_object_position` (MCC Reach Sapien `0x140BAE970`, the 360's
/// `c_object_renderer::adjust_sky_object_position`; Halo 4's the same)
/// moves every node of the frame's sky by `(camera − root) × (1 − parallax)`
/// each frame: 0 keeps the sky on the camera, 1 leaves it in the world.
pub type SkyFollow = HashMap<u32, ([f32; 3], f32)>;

/// `transform` moved as [`SkyFollow`] moves a camera-attached sky instance
/// for a camera at `camera`.
pub fn sky_follow_transform(mut transform: [f32; 12], root: [f32; 3], parallax: f32, camera: [f32; 3]) -> [f32; 12] {
    for k in 0..3 {
        transform[9 + k] += (camera[k] - root[k]) * (1.0 - parallax);
    }
    transform
}

/// F17 R-MAT diagnostic (tests only): `BABOON_REACH_DIAG=<modes>` zeroes
/// one input of a per-vertex lit level draw so a shot shows which term
/// makes it: `sun0` the analytical light, `pv0` the per-vertex probes'
/// hdr scale (no vMF), `mask0` the shadow mask off.
#[cfg(test)]
fn diagnostic_value(name: &str, lighting: InstanceLighting, value: Option<Gen3Value>) -> Option<Gen3Value> {
    let Ok(modes) = std::env::var("BABOON_REACH_DIAG") else { return value };
    if !matches!(lighting, InstanceLighting::PerVertex { .. }) {
        return value;
    }
    let has = |mode: &str| modes.split(',').any(|m| m == mode);
    match (name, value) {
        ("k_ps_analytical_light_intensity" | "v_analytical_light_intensity", Some(_)) if has("sun0") => Some(Gen3Value::Floats([0.0; 4])),
        ("per_vertex_lighting_offset", Some(Gen3Value::Floats([x, _, z, w]))) if has("pv0") => Some(Gen3Value::Floats([x, 0.0, z, w])),
        ("shadow_mask_enabled", Some(_)) if has("mask0") => Some(Gen3Value::Integer(0)),
        (_, value) => value,
    }
}

/// What one Reach object's passes read this frame (the object view's, or a
/// level draw's).
#[derive(Debug, Clone, Default)]
pub struct ReachObjectValues {
    pub view_projection: [f32; 16],
    pub view: [f32; 16],
    pub camera_to_world: [f32; 16],
    /// The pose, three rows a node; empty for the bind pose.
    pub pose: Vec<[f32; 4]>,
    /// The object's placement (4×3, column major); `None` at the origin.
    pub transform: Option<[f32; 12]>,
    pub change_colors: [[f32; 3]; 4],
    /// The engine's globals by uniform name (`reach_frame_values`, or
    /// [`reach_level_global`]).
    pub globals: HashMap<String, Gen3Value>,
    pub bound_sphere: [f32; 4],
    pub time: f32,
    /// The `unique_id` context: an object's index, or a structure
    /// instance's (masked to its low 12 bits, as `evaluate_function` reads it).
    pub owner: u16,
    pub functions: Option<FunctionValues>,
    /// The self shadow map's `View_Projection` (rowed as `view_projection`,
    /// in OpenGL's clip depth), which an [`OBJECT_SHADOW_GENERATE`] draw
    /// reads in place of the camera's; `None` with no shadow drawn.
    pub shadow_view_projection: Option<[f32; 16]>,
    /// The camo's factor (`ReachCamoDraw::factor`), which a [`CAMO`] draw
    /// reads as `k_vs_active_camo_factor` and `p_lighting_constant_9`;
    /// `None` with no camo drawn.
    pub camo_factor: Option<[f32; 4]>,
    /// The view's height in pixels, which a self-illum texture's LOD bias
    /// follows (`LodBias::at`).
    pub view_height: u32,
    /// The analytical light's cloud gel (`GlobalTexture_analytical_gel`),
    /// for a draw lit by a sky light whose sky has one (`super::gel`).
    pub gel: Option<MaterialTexture>,
}

#[derive(Debug, Clone)]
struct EntryPass {
    entry: EntryName,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
}

/// What a level structure part's passes read beyond the material's own
/// (4-reach-digest.md section 1a; kit `templated\lightmap_sampling.fx`):
/// its BSP's per-pixel dual-vMF maps and compression scalar, the per-vertex
/// probe buffer (bound as a storage buffer, `per_vertex_lightprobe_buffer`)
/// with its hdr scale, and the light a draw lit by no
/// probe reads (the sky's: its `default dual vmf` and sun,
/// `set_lightmap_analytical_light_constants`).
#[derive(Debug, Clone, Default)]
pub struct ReachLevelBindings {
    /// `lightprobe_dir_and_bandwidth_ps`: the Lbsp's `light direction
    /// texture reference`.
    pub direction: Option<MaterialTexture>,
    /// `lightprobe_hdr_color_ps`: its `light intensity texture reference`
    /// (a 3-layer array).
    pub intensity: Option<MaterialTexture>,
    /// `p_lightmap_compress_constant_0` (`lighting_interface_reach::per_pixel_compress_constant`).
    pub compress: [f32; 4],
    /// The per-vertex block's probes (`PerVertexBuffer::bytes`) and its hdr
    /// scale (`per_vertex_lighting_offset.y`).
    pub per_vertex: Option<(StorageData, f32)>,
    /// The index (in the level's light table, [`ReachMaterial::set_lights`])
    /// of the light a draw not lit by a probe reads.
    pub sky_light: Option<u32>,
}

/// The vertex a material's passes are translated on and fed from.
#[derive(Debug, Clone)]
pub struct ReachVertexSpec {
    pub vertex: Halo3Vertex,
    pub layout: VertexLayout,
    pub semantics: FedSemantics,
}

impl ReachVertexSpec {
    /// An object's: the skinned vertex ([`reach_skinned_layout`]).
    pub fn skinned() -> Self {
        Self { vertex: Halo3Vertex::Skinned, layout: reach_skinned_layout(), semantics: &SKINNED_SEMANTICS }
    }
}

/// A Reach render method drawn on an object, with the GL preview's resolved
/// material (values, maps, change colours, animations); or on a level's
/// structure, with its [`ReachLevelBindings`].
pub struct ReachMaterial {
    gen3: Arc<Gen3Material>,
    /// The method's parameter textures its passes read that `gen3`'s own
    /// passes do not (`bind_parameter_textures`).
    parameter_textures: Vec<blam_sim::render_methods::render_method_types::Gen3Texture>,
    /// The 2D-array parameter textures its passes read, by uniform: bound
    /// by path (the GL preview's images hold no arrays, and its rule gives
    /// every array binding the black array).
    array_parameters: Vec<(String, MaterialTexture)>,
    passes: Vec<EntryPass>,
    stages: Vec<ShaderStage>,
    object: Mutex<Option<Arc<ReachObjectValues>>>,
    /// Each part's node map, by (mesh, part): a part's vertices name its
    /// map's slots, and its draw uploads those nodes' rows ([`NodeMaps`]).
    node_maps: Mutex<Option<Arc<NodeMaps>>>,
    lights: Mutex<Option<Arc<[ReachObjectLighting]>>>,
    /// The level's cloud gels ([`Self::set_gel`]).
    gel: Mutex<Option<Arc<super::gel::ReachGel>>>,
    /// A level instance's analytical light: scene instance → light table
    /// index ([`Self::set_instance_lights`]); instances not named read the
    /// sky's.
    instance_lights: Mutex<Option<Arc<InstanceLights>>>,
    /// Sky instances that follow the camera ([`SkyFollow`]).
    sky_follow: Mutex<Option<Arc<SkyFollow>>>,
    /// The level's turning devices, whose draws take their pose per draw
    /// (`halo3::device_animation`).
    devices: Mutex<Option<crate::app::model_preview::next::games::halo3::device_animation::DeviceAnimations>>,
    /// The level's objects' function values by object index
    /// ([`Self::set_level_objects`]); a draw of no object reads none.
    level_objects: Mutex<Option<Arc<[Halo3LevelObjectState]>>>,
    entries: Vec<(EntryName, String)>,
    /// A structure material's lightmap bindings; `None` for an object's.
    level: Option<Arc<ReachLevelBindings>>,
    /// A pre-lighting decal: drawn at [`DECAL`] only, never as a blended part.
    albedo_decal: bool,
    /// A level draw's exposure in stops (`f32` bits): the camera effects'
    /// (`CameraFxValues::stops`), 0 until set.
    stops: AtomicU32,
    /// The texture uniforms bound to the dynamic environment maps
    /// ([`reach_dynamic_cubemaps`]).
    dynamic: Vec<String>,
    /// A level's cubemaps; `None` binds the material's own (the default
    /// cube, as the object view does).
    cubemaps: Mutex<Option<Arc<ReachCubemapTable>>>,
    shadow_mask: Mutex<Option<crate::app::model_preview::next::stages::desc::TargetRef>>,
    /// The level's inline and re-render lights ([`Self::set_simple_lights`]).
    simple_lights: Mutex<SimpleLightBindings>,
    /// What the object hides, for its camo pass's `scene_ldr_texture`.
    scene_behind: Mutex<Option<crate::app::model_preview::next::stages::desc::TargetRef>>,
    /// The view's atmosphere fog ([`Self::set_fog`]): the transparents'
    /// own vertex fog reads it.
    fog: Mutex<Option<super::screen_fog::FogValues>>,
    /// The method's `shader flags` lack `don't fog me`: its transparent
    /// draws take the view's fog ([`Self::set_fog`]).
    fogged: bool,
}

impl std::fmt::Debug for ReachMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReachMaterial").field("entries", &self.entries).field("blend", &self.gen3.blend).finish()
    }
}

/// One rmdf entry's pass translated on `spec`'s vertex and patched for
/// `depth`: its vertex and fragment ids, its interface, and the stages to
/// keep.
#[allow(clippy::type_complexity)]
fn translate_entry(
    shaders: &mut ReachShaders,
    definition: &blam_tags::render_method::RenderMethodDefinition,
    options: &[usize],
    name: &str,
    spec: &ReachVertexSpec,
    depth: DepthConvention,
    states: &[(&str, u32)],
) -> Result<(ShaderId, Option<ShaderId>, Arc<WgpuInterface>, Vec<ShaderStage>), String> {
    let translated = shaders.method_pass(definition, options, name, spec.vertex, states)?;
    let interface = translated.interface.clone().ok_or_else(|| format!("{name}: a pass without an interface"))?;
    attributes_fed_by(&interface, spec.semantics).map_err(|why| format!("{} {name}: {why}", definition.path))?;
    let mut stages = Vec::new();
    let mut stage_of = |id, kind: Stage| -> Result<_, String> {
        let kept = shaders.stage(id).ok_or_else(|| format!("{name}: a stage the translator did not keep"))?;
        let text = patch_stage(&kept.source, kind, depth).map_err(|why| format!("{} {name}: {why}", definition.path))?;
        let stage = ShaderStage { label: "reach object", source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel }, entry: "main".to_owned() };
        let id = stage.id();
        stages.push(stage);
        Ok(id)
    };
    let vertex = stage_of(translated.vertex, Stage::Vertex)?;
    let fragment = translated.fragment.map(|id| stage_of(id, Stage::Pixel)).transpose()?;
    Ok((vertex, fragment, interface, stages))
}

/// The entries a decal family draws: its `default` at [`DECAL`] before the
/// lights, or at [`LIT`] after them (`render_pass` `post_lighting`; the GL
/// preview's `compile_passes` takes `default` for any decal).
pub fn decal_entries(entry_points: &[String], after_lighting: bool) -> Option<Vec<(EntryName, &'static str)>> {
    entry_points.iter().any(|known| known == "default").then(|| vec![(if after_lighting { LIT } else { DECAL }, "default")])
}

impl ReachMaterial {
    /// The level frame's shadow mask the lit passes read (`shadow_mask.fx`); `None` reads none.
    pub fn set_shadow_mask(&self, mask: Option<crate::app::model_preview::next::stages::desc::TargetRef>) {
        *self.shadow_mask.lock().unwrap_or_else(PoisonError::into_inner) = mask;
    }

    /// The level's inline lights (the static passes' `simple_lights`), its
    /// re-render lights (the [`DYNAMIC_LIGHT`] draws) and their shadow map.
    pub fn set_simple_lights(&self, inline: Option<Arc<super::lights::ReachInlineLights>>, rerender: Option<Arc<super::lights::ReachRerenderLights>>, map: Option<crate::app::model_preview::next::stages::desc::TargetRef>) {
        *self.simple_lights.lock().unwrap_or_else(PoisonError::into_inner) = SimpleLightBindings { inline, rerender, map };
    }

    /// Add the object view's self shadow pass ([`OBJECT_SHADOW_GENERATE`])
    /// under `state`, if the GL preview's `shadow_casters` would take this
    /// material: opaque, not a decal, with a `shadow_generate` pass. The pass
    /// is depth only: the vertex stage of the material's albedo pass (else
    /// its lit pass), the same skinned transform `shadow_generate` runs, with
    /// no fragment stage (the GL preview masks every colour channel off).
    /// Whether it was added.
    pub fn add_object_shadow_generate(&mut self, state: PassState) -> bool {
        if self.gen3.blend != Gen3Blend::Opaque || self.gen3.decal || self.albedo_decal || self.gen3.shadow_generate.is_none() || self.entry_pass(OBJECT_SHADOW_GENERATE).is_some() {
            return false;
        }
        // The object's own shadow generate (entry 10, `c_lightmap_shadows_
        // view`'s generate, reach_tag_test 0x140867F60): its alpha-tested pass
        // where [`Self::add_shadow_generate`] built one, else the depth of the
        // albedo (or lit) pass's vertex stage.
        let own = self.entry_pass(crate::app::model_preview::next::games::halo3::shadows::SHADOW_GENERATE).filter(|pass| pass.pass.fragment.is_some()).cloned();
        let depth_only = || {
            self.entry_pass(ALBEDO).or_else(|| self.entry_pass(LIT)).cloned().map(|mut source| {
                source.pass.fragment = None;
                source
            })
        };
        let Some(source) = own.or_else(depth_only) else {
            return false;
        };
        let pass = PassRef { vertex: source.pass.vertex, fragment: source.pass.fragment, layout: source.pass.layout, interface: source.pass.interface, state };
        self.passes.push(EntryPass { entry: OBJECT_SHADOW_GENERATE, pass, interface: source.interface });
        self.entries.push((OBJECT_SHADOW_GENERATE, "shadow_generate".to_owned()));
        true
    }

    /// Whether it draws into the object view's self shadow map.
    pub fn casts_object_shadow(&self) -> bool {
        self.entry_pass(OBJECT_SHADOW_GENERATE).is_some()
    }

    /// The target holding what the object hides, which its camo pass reads
    /// at `scene_ldr_texture` (the GL preview's `behind`, sampled nearest).
    pub fn set_scene_behind(&self, target: Option<crate::app::model_preview::next::stages::desc::TargetRef>) {
        *self.scene_behind.lock().unwrap_or_else(PoisonError::into_inner) = target;
    }

    /// Add `method`'s `active_camo` pass at [`CAMO`] (the GL preview's
    /// `prepare` takes it for any method whose rmdf has the entry), on the
    /// skinned vertex, its pixel stage rewritten ([`camo_rewrite`]), under
    /// [`camo_state`] (`opaque` as `ReachCamoDraw::opaque`; foliage or
    /// `show_backfaces` both faces). Whether it was added; an error (the
    /// rewrite's, or the translation's) leaves the material as it was.
    pub fn add_camo(&mut self, shaders: &mut ReachShaders, method: &RenderMethod, depth: DepthConvention, show_backfaces: bool, opaque: bool) -> Result<bool, String> {
        let definition = shaders.definition(&method.definition_path).ok_or_else(|| format!("{} did not read", method.definition_path))?;
        if !definition.entry_points.iter().any(|entry| entry == "active_camo") || self.entry_pass(CAMO).is_some() {
            return Ok(false);
        }
        let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
        let groups = sampler_groups(&self.gen3);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let spec = ReachVertexSpec::skinned();
        let (vertex, fragment, interface, mut stages) = translate_entry(shaders, &definition, &options, "active_camo", &spec, depth, &states)?;
        let fragment = fragment.ok_or_else(|| format!("{}: active_camo has no pixel stage", definition.path))?;
        let at = stages.iter().position(|stage| stage.id() == fragment).ok_or_else(|| format!("{}: active_camo's pixel stage was not kept", definition.path))?;
        let (rewritten, is_fragment) = match &stages[at].source {
            StageSource::Glsl { source, fragment } => (camo_rewrite(source).map_err(|why| format!("{}: {why}", definition.path))?, *fragment),
            StageSource::Wgsl(_) => return Err(format!("{}: active_camo is not GLSL", definition.path)),
        };
        let (label, entry) = (stages[at].label, stages[at].entry.clone());
        stages[at] = ShaderStage { label, source: StageSource::Glsl { source: Arc::from(rewritten), fragment: is_fragment }, entry };
        let fragment = stages[at].id();
        let two_sided = show_backfaces || method.group_tag == FOLIAGE_GROUP;
        let pass = PassRef { vertex, fragment: Some(fragment), layout: spec.layout.id(), interface: Some(interface.clone()), state: camo_state(opaque, two_sided) };
        self.stages.extend(stages);
        self.passes.push(EntryPass { entry: CAMO, pass, interface });
        self.entries.push((CAMO, "active_camo".to_owned()));
        Ok(true)
    }

    /// Add `method`'s PRT lit pass at [`PRT_AMBIENT`] ([`reach_prt_entry`]),
    /// as `compile_passes` builds `prt[0]`: on the skinned vertex with the
    /// PRT stream beside it ([`reach_prt_layout_id`]), its vertex stage's
    /// occlusion ratio clamped to 1 (`pass_of`'s `PRT_RAVI` patch,
    /// [`clamp_prt_ravi`]), under the lit pass's state. A pre-lighting decal
    /// and a decal family take none. Whether it was added; an error leaves
    /// the material as it was.
    pub fn add_prt(&mut self, shaders: &mut ReachShaders, method: &RenderMethod, depth: DepthConvention, show_backfaces: bool) -> Result<bool, String> {
        if self.albedo_decal || self.gen3.decal || self.entry_pass(PRT_AMBIENT).is_some() {
            return Ok(false);
        }
        let definition = shaders.definition(&method.definition_path).ok_or_else(|| format!("{} did not read", method.definition_path))?;
        if definition.is_decal() {
            return Ok(false);
        }
        let Some(name) = reach_prt_entry(&definition.entry_points, self.gen3.blend) else {
            return Ok(false);
        };
        let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
        let groups = sampler_groups(&self.gen3);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let spec = ReachVertexSpec { vertex: Halo3Vertex::Skinned, layout: reach_skinned_layout(), semantics: &PRT_SKINNED_SEMANTICS };
        let (vertex, fragment, interface, mut stages) = translate_entry(shaders, &definition, &options, name, &spec, depth, &states)?;
        let at = stages.iter().position(|stage| stage.id() == vertex).ok_or_else(|| format!("{}: {name}'s vertex stage was not kept", definition.path))?;
        let clamped = match &stages[at].source {
            StageSource::Glsl { source, fragment: false } => clamp_prt_ravi(source),
            _ => return Err(format!("{}: {name}'s vertex stage is not GLSL", definition.path)),
        };
        let (label, entry) = (stages[at].label, stages[at].entry.clone());
        stages[at] = ShaderStage { label, source: StageSource::Glsl { source: Arc::from(clamped), fragment: false }, entry };
        let vertex = stages[at].id();
        let two_sided = show_backfaces || method.group_tag == FOLIAGE_GROUP;
        let pass = PassRef { vertex, fragment, layout: reach_prt_layout_id(), interface: Some(interface.clone()), state: pass_state(LIT, self.gen3.blend, two_sided) };
        self.stages.extend(stages);
        self.passes.push(EntryPass { entry: PRT_AMBIENT, pass, interface });
        self.entries.push((PRT_AMBIENT, name.to_owned()));
        Ok(true)
    }

    /// Whether it draws a PRT lit pass ([`Self::add_prt`]).
    pub fn has_prt(&self) -> bool {
        self.entry_pass(PRT_AMBIENT).is_some()
    }

    /// Whether it draws the object's camo ([`Self::add_camo`]).
    pub fn has_camo(&self) -> bool {
        self.entry_pass(CAMO).is_some()
    }

    /// Whether it draws re-render lights ([`Self::add_dynamic_light`]).
    pub fn has_dynamic_light(&self) -> bool {
        self.entry_pass(DYNAMIC_LIGHT).is_some()
    }

    /// Add `method`'s re-render light pass ([`dynamic_light_entry`]) on
    /// `spec`'s vertex: additive (`pass_state` of an additive blend: depth
    /// tested, not written, RGB). An error leaves the material as it was.
    pub fn add_dynamic_light(&mut self, shaders: &mut ReachShaders, method: &RenderMethod, spec: &ReachVertexSpec, depth: DepthConvention, two_sided: bool) -> Result<(), String> {
        let definition = shaders.definition(&method.definition_path).ok_or_else(|| format!("{} did not read", method.definition_path))?;
        let name = dynamic_light_entry(&definition.entry_points).ok_or_else(|| format!("{} has no dynamic_light entry", definition.path))?;
        let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
        let groups = sampler_groups(&self.gen3);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let (vertex, fragment, interface, stages) = translate_entry(shaders, &definition, &options, name, spec, depth, &states)?;
        let state = pass_state(LIT, Gen3Blend::Additive, two_sided);
        let pass = PassRef { vertex, fragment, layout: spec.layout.id(), interface: Some(interface.clone()), state };
        self.stages.extend(stages);
        self.passes.push(EntryPass { entry: DYNAMIC_LIGHT, pass, interface });
        self.entries.push((DYNAMIC_LIGHT, name.to_owned()));
        self.bind_parameter_textures(shaders, method);
        Ok(())
    }

    /// `method` with `gen3`, the GL preview's material for it: its passes
    /// ([`reach_entries`], or [`decal_entries`] for a decal) translated on
    /// the skinned vertex, patched for `depth`. `show_backfaces` (the
    /// preview's toggle) or a foliage method draws both faces.
    pub fn new(shaders: &mut ReachShaders, method: &RenderMethod, gen3: Arc<Gen3Material>, depth: DepthConvention, show_backfaces: bool) -> Result<Self, String> {
        let definition = shaders.definition(&method.definition_path).ok_or_else(|| format!("{} did not read", method.definition_path))?;
        if definition.name == "screen" {
            return Err("a screen shader draws over the picture, which the object frame does not".to_owned());
        }
        let wanted = if definition.is_decal() {
            decal_entries(&definition.entry_points, gen3.after_lighting).ok_or_else(|| format!("{}: a decal without `default`", definition.path))?
        } else {
            reach_entries(&definition.entry_points, gen3.blend).ok_or_else(|| format!("{} has no lit entry", definition.path))?
        };
        let two_sided = show_backfaces || method.group_tag == FOLIAGE_GROUP;
        let mut made = Self::with_entries(shaders, method, gen3, &wanted, &ReachVertexSpec::skinned(), depth, two_sided, None)?;
        made.add_shadow_generate(shaders, &definition, method, &ReachVertexSpec::skinned(), depth);
        Ok(made)
    }

    /// The method's `shadow_generate` (entry 10) as [`SHADOW_GENERATE`], the
    /// pass MCC draws every caster part with: `c_object_renderer::render_
    /// shadows_generate` (reach_tag_test 0x140883CF0) and `c_structure_
    /// renderer::render_shadows_generate` (0x14080B9B0) draw pass 3, entry
    /// 10 by `select_mesh_entry_point_for_pass` (0x14084C910), for an
    /// object's shadow map (`c_lightmap_shadows_view`'s generate 0x140867F60)
    /// and a re-render light's (`generate_shadow` 0x14082DD80, structure and
    /// objects). Where the method alpha-tests (`shadows\shadow_generate`'s
    /// pixel stage clips through `calc_alpha_test_ps`) it is translated on
    /// `spec`'s vertex; otherwise that pixel stage writes nothing the map
    /// keeps, and the pass is the depth the albedo (else lit) pass's vertex
    /// stage lays (`always_local_to_view` in both), no pixel stage. A pass
    /// that does not translate leaves the depth-only one. Whether added.
    ///
    /// [`SHADOW_GENERATE`]: crate::app::model_preview::next::games::halo3::shadows::SHADOW_GENERATE
    pub fn add_shadow_generate(&mut self, shaders: &mut ReachShaders, definition: &blam_tags::render_method::RenderMethodDefinition, method: &RenderMethod, spec: &ReachVertexSpec, depth: DepthConvention) -> bool {
        use crate::app::model_preview::next::games::halo3::shadows::{SHADOW_GENERATE, alpha_tested};
        let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
        if self.gen3.blend != Gen3Blend::Opaque || self.gen3.decal || self.albedo_decal || !definition.entry_points.iter().any(|e| e == "shadow_generate") || self.entry_pass(SHADOW_GENERATE).is_some() {
            return false;
        }
        let state = super::shadows::shadow_generate_state(0.0, 0.0);
        if alpha_tested(definition, &options) {
            let groups = sampler_groups(&self.gen3);
            let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
            if let Ok((vertex, fragment @ Some(_), interface, made)) = translate_entry(shaders, definition, &options, "shadow_generate", spec, depth, &states) {
                self.stages.extend(made);
                let pass = PassRef { vertex, fragment, layout: spec.layout.id(), interface: Some(interface.clone()), state };
                self.passes.push(EntryPass { entry: SHADOW_GENERATE, pass, interface });
                self.entries.push((SHADOW_GENERATE, "shadow_generate".to_owned()));
                return true;
            }
        }
        let Some(source) = self.entry_pass(ALBEDO).or_else(|| self.entry_pass(LIT)).cloned() else {
            return false;
        };
        let pass = PassRef { vertex: source.pass.vertex, fragment: None, layout: source.pass.layout, interface: source.pass.interface, state };
        self.passes.push(EntryPass { entry: SHADOW_GENERATE, pass, interface: source.interface });
        self.entries.push((SHADOW_GENERATE, "shadow_generate (depth only)".to_owned()));
        true
    }

    /// `method`'s `wanted` entries (each `(frame entry, rmdf entry)`)
    /// translated on `spec`'s vertex for `depth`, with `level`'s bindings
    /// for a structure part. A decal's passes take [`decal_state`] (or
    /// [`post_lighting_decal_state`]); everything else `pass_state`.
    #[allow(clippy::too_many_arguments)]
    pub fn with_entries(
        shaders: &mut ReachShaders,
        method: &RenderMethod,
        gen3: Arc<Gen3Material>,
        wanted: &[(EntryName, &'static str)],
        spec: &ReachVertexSpec,
        depth: DepthConvention,
        two_sided: bool,
        level: Option<Arc<ReachLevelBindings>>,
    ) -> Result<Self, String> {
        let definition = shaders.definition(&method.definition_path).ok_or_else(|| format!("{} did not read", method.definition_path))?;
        let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
        let decal = definition.is_decal();
        let groups = sampler_groups(&gen3);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let layout = spec.layout.id();
        let (mut passes, mut stages, mut entries) = (Vec::new(), Vec::new(), Vec::new());
        for &(entry, name) in wanted {
            let (vertex, fragment, interface, made) = translate_entry(shaders, &definition, &options, name, spec, depth, &states)?;
            stages.extend(made);
            let state = match (decal, entry == DECAL) {
                (true, true) => decal_state(gen3.blend, two_sided, gen3.decal_modulates_specular),
                (true, false) => post_lighting_decal_state(gen3.blend, two_sided),
                // `pass_state` keys the albedo pass by Halo 3's ALBEDO, which is ours too.
                (false, _) => pass_state(entry, gen3.blend, two_sided),
            };
            // An object's render model stamps its stencil bit as it lays
            // albedo (mode 16; `setup_per_object_render_state`), which keeps
            // the decal system off it; its albedo decals test mode 31.
            let mut state = state;
            if entry == ALBEDO && spec.vertex == Halo3Vertex::Skinned {
                state.stencil = super::level_frame::reach_stencil_mode(16);
            } else if entry == DECAL {
                state.stencil = super::level_frame::reach_stencil_mode(31);
            }
            let pass = PassRef { vertex, fragment, layout, interface: Some(interface.clone()), state };
            passes.push(EntryPass { entry, pass, interface });
            entries.push((entry, name.to_owned()));
        }
        let albedo_decal = decal && !gen3.after_lighting;
        let mut made = Self { gen3, parameter_textures: Vec::new(), array_parameters: Vec::new(), passes, stages, object: Mutex::new(None), node_maps: Mutex::new(None), lights: Mutex::new(None), gel: Mutex::new(None), instance_lights: Mutex::new(None), sky_follow: Mutex::new(None), devices: Mutex::new(None), level_objects: Mutex::new(None), entries, level, albedo_decal, stops: AtomicU32::new(0), dynamic: Vec::new(), cubemaps: Mutex::new(None), shadow_mask: Mutex::new(None), simple_lights: Mutex::new(SimpleLightBindings::default()), scene_behind: Mutex::new(None), fog: Mutex::new(None), fogged: takes_transparent_fog(method) };
        made.bind_parameter_textures(shaders, method);
        Ok(made)
    }

    /// Bind the method parameter textures (`UserParameterTexture_<name>`)
    /// its passes read that the GL preview's material did not bind: that
    /// material prepares only its own entries' (albedo, `static_sh`, …),
    /// so a level part's `static_per_vertex` would read `g_direction_lut`,
    /// and a pass any other entry alone reads, through the white stand-in.
    /// Each binds as the game does, from the method's resolved parameters
    /// (its own value, else the option's or `global_shader_options`'
    /// default bitmap: `rasterizer\direction_lut_1002` for the LUT).
    fn bind_parameter_textures(&mut self, shaders: &ReachShaders, method: &RenderMethod) {
        // GL-P2's toggle (tests only): binds none, as the GL preview.
        if cfg!(test) && std::env::var_os("BABOON_P2_NO_PARAMETER_TEXTURES").is_some() {
            return;
        }
        let mut wanted: Vec<(String, blam_shade::hlsl::parse::TextureKind)> = Vec::new();
        let mut arrays: Vec<String> = Vec::new();
        for binding in self.passes.iter().flat_map(|pass| pass.interface.textures.iter()) {
            if texture_binding_name(&binding.name).0 != TextureOrigin::UserParameter {
                continue;
            }
            if binding.kind == InterfaceTextureKind::D2Array {
                if !arrays.contains(&binding.name) && !self.array_parameters.iter().any(|(name, _)| *name == binding.name) {
                    arrays.push(binding.name.clone());
                }
                continue;
            }
            let known = |name: &str| self.gen3.textures.iter().chain(&self.parameter_textures).any(|texture| texture.uniform == name);
            if known(&binding.name) || wanted.iter().any(|(name, _)| *name == binding.name) {
                continue;
            }
            wanted.push((binding.name.clone(), parse_texture_kind(binding.kind)));
        }
        let reader = shaders.reader();
        if blam_shade::interface::f17_off("params") {
            wanted.clear();
        }
        if blam_shade::interface::f17_off("arrays") {
            arrays.clear();
        }
        if !wanted.is_empty() {
            let found = crate::app::model_preview::gen3::materials::parameter_textures(reader, method, &wanted, &self.gen3.animations);
            self.parameter_textures.extend(found);
        }
        // An array binds its bitmap where that is an array (an authored 2D
        // map on an array binding keeps the GL rule's black array).
        for (uniform, path, index, sampler) in crate::app::model_preview::gen3::materials::parameter_bitmaps(reader, method, &arrays) {
            let Ok(tag) = reader.load(&path, "bitmap", *b"bitm") else { continue };
            let is_array = blam_sim::bitmaps::bitmap_stored::stored_bitmap(&tag, index.max(0) as usize)
                .is_ok_and(|stored| stored.kind == blam_tags::bitmap::BitmapType::Array);
            if !is_array {
                continue;
            }
            let state = sampler.map_or_else(crate::app::model_preview::next::gpu::SamplerState::wrap, crate::app::model_preview::next::games::halo3::materials::baked_sampler);
            if cfg!(test) && std::env::var_os("BABOON_P2_TRACE_PARAMS").is_some() {
                eprintln!("P2 TRACE array parameter {uniform}: {path} #{index}");
            }
            let texture = crate::app::model_preview::next::games::halo3::level_frame::BitmapSource { source: reader.source().clone(), path, image: index, kind: InterfaceTextureKind::D2Array }.texture(state);
            self.array_parameters.push((uniform, texture));
        }
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        for stage in &self.stages {
            cache.register(stage.clone());
        }
    }

    /// Whether its parts draw among the transparents: a blended method, but
    /// never a pre-lighting decal (it draws at [`DECAL`] alone).
    pub fn blended(&self) -> bool {
        self.gen3.blend != Gen3Blend::Opaque && !self.albedo_decal
    }

    /// Whether it is a decal drawn before the lights ([`DECAL`]).
    pub fn albedo_decal(&self) -> bool {
        self.albedo_decal
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn entries(&self) -> &[(EntryName, String)] {
        &self.entries
    }

    /// Every uniform its passes read, by name.
    pub fn uniform_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .passes
            .iter()
            .filter_map(|pass| pass.interface.block.as_ref())
            .flat_map(|block| block.members.iter().map(|member| member.name.as_str()))
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The node slots its passes' `Nodes` hold, if any reads them.
    pub fn node_slots(&self) -> Option<usize> {
        self.passes
            .iter()
            .filter_map(|pass| pass.interface.block.as_ref())
            .flat_map(|block| block.members.iter())
            .find(|member| member.name == "Nodes")
            .map(|member| member.count as usize / 3)
    }

    /// `name`'s value in `draw_pass`'s order: matrices, then the change
    /// colour, the engine's globals, the material's own value, and its
    /// animations over whichever won.
    fn value(&self, name: &str, values: &ReachObjectValues) -> Option<MemberValue> {
        match name {
            "View_Projection" => return Some(MemberValue::Matrix(values.view_projection)),
            "View" => return Some(MemberValue::Matrix(values.view)),
            "Camera_To_World" => return Some(MemberValue::Matrix(values.camera_to_world)),
            "bound_sphere" => return Some(MemberValue::Value(Gen3Value::Floats(values.bound_sphere))),
            _ => {}
        }
        // A texture's sampler LOD bias (`TranslateOptions::lod_bias`), at
        // the window's height.
        if let Some(texture) = name.strip_suffix(crate::app::model_preview::next::games::halo4::materials::LOD_BIAS_SUFFIX) {
            let _ = texture;
            let bias = blam_sim::render_methods::render_method_types::kept_lod_bias(&self.gen3.values, name).map_or(0.0, |bias| bias.at(values.view_height));
            return Some(MemberValue::Value(Gen3Value::Floats([bias, 0.0, 0.0, 0.0])));
        }
        let change_color = self.gen3.change_colors.iter().find(|(uniform, _)| uniform == name).map(|(_, channel)| {
            let [r, g, b] = values.change_colors.get(*channel).copied().unwrap_or([1.0; 3]);
            Gen3Value::Floats([r, g, b, 1.0])
        });
        // The `tree animation timer` extern, from the draw's time.
        let tree = (name == TREE_ANIMATION_COEFF).then(|| Gen3Value::Floats([reach_tree_animation_timer(values.time), 0.0, 0.0, 0.0]));
        let mut value = change_color
            .or(tree)
            .or_else(|| values.globals.get(name).cloned())
            .or_else(|| self.gen3.values.get(name).cloned())
            .or_else(|| crate::app::model_preview::gen3::materials::unbound_xform(name));
        for animation in self.gen3.animations.iter().filter(|animation| animation.uniform == name) {
            let mut slot = match value {
                Some(Gen3Value::Floats(slot)) => slot,
                _ => [0.0; 4],
            };
            animation.apply(&mut slot, values.time, values.owner, values.functions.as_ref());
            value = Some(Gen3Value::Floats(slot));
        }
        value.map(MemberValue::Value)
    }

    fn block_bytes(&self, block: &UniformBlock, values: &ReachObjectValues, map: Option<&[usize]>) -> Vec<u8> {
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if member.name == "Nodes" {
                let local;
                let pose = match map {
                    Some(map) => {
                        local = mapped_pose(&values.pose, map);
                        &local
                    }
                    None => &values.pose,
                };
                let rows = node_rows(member.count as usize, pose, values.transform.as_ref());
                write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(rows)));
                continue;
            }
            // A matrix the globals carry as its four columns (`Shadow_Projection`).
            if member.ty == ValueType::Mat4
                && let Some(Gen3Value::FloatArray(columns)) = values.globals.get(&member.name)
                && columns.len() == 4
            {
                write_member(&mut bytes, member, &MemberValue::Matrix(std::array::from_fn(|i| columns[i / 4][i % 4])));
                continue;
            }
            if let Some(value) = self.value(&member.name, values) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    /// The parts' node maps (`object_frame::split_by_node_maps`); `None`
    /// where every part names the model's nodes directly.
    pub fn set_node_maps(&self, maps: Option<Arc<NodeMaps>>) {
        *self.node_maps.lock().unwrap_or_else(PoisonError::into_inner) = maps;
    }

    /// The object view's values for this frame.
    pub fn set_object(&self, values: ReachObjectValues) {
        *self.object.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(values));
    }

    /// The texture uniforms a level draw binds its instance's cubemap to.
    #[must_use]
    pub fn with_dynamic_cubemaps(mut self, uniforms: Vec<String>) -> Self {
        self.dynamic = uniforms;
        self
    }

    /// Whether any of its passes samples a dynamic environment map.
    pub fn reads_dynamic_cubemaps(&self) -> bool {
        self.passes.iter().any(|pass| pass.interface.textures.iter().any(|t| self.is_dynamic(&t.name)))
    }

    /// Whether texture binding `name` is a dynamic environment map: a method
    /// parameter on that extern (Halo 3's form) or the globals Reach's
    /// templated sources sample (`dynamic_environment_map_0` / `_1`, slots 20 / 21).
    fn is_dynamic(&self, name: &str) -> bool {
        self.dynamic.iter().any(|d| d.as_str() == name) || matches!(engine_name(name), "dynamic_environment_map_0" | "dynamic_environment_map_1")
    }

    /// The level's cubemaps (`None`: the material's own default cube).
    pub fn set_cubemaps(&self, table: Option<Arc<ReachCubemapTable>>) {
        *self.cubemaps.lock().unwrap_or_else(PoisonError::into_inner) = table;
    }

    /// The cube `draw`'s instance binds at a dynamic environment map, when
    /// the level's cubemaps are set.
    fn draw_cubemap(&self, draw: &DrawContext<'_>) -> Option<MaterialTexture> {
        // Reach's cubemaps are globals (`is_dynamic`), so a material with no
        // dynamic parameter still samples them.
        let table = self.cubemaps.lock().unwrap_or_else(PoisonError::into_inner).clone()?;
        let instance = draw.scene.instances.get(draw.instance as usize)?;
        Some(table.texture(instance.cluster, instance.cubemap))
    }

    /// A level draw's exposure: `g_exposure` and `g_alt_exposure` at `stops`
    /// (`setup_render_target_globals_with_exposure`, as the GL preview's
    /// `stops_exposure`).
    pub fn set_exposure_stops(&self, stops: f32) {
        self.stops.store(stops.to_bits(), Ordering::Relaxed);
    }

    /// FALLS-3: the view's atmosphere fog (the screen fog's values;
    /// `None` with no fog), which a pass drawn among the transparents takes
    /// in its vertex stage ([`reach_transparent_fog`]).
    pub fn set_fog(&self, fog: Option<super::screen_fog::FogValues>) {
        *self.fog.lock().unwrap_or_else(PoisonError::into_inner) = fog;
    }

    /// A level's object lighting: a draw lit by `InstanceLighting::Probe(i)`
    /// reads light `i`.
    pub(in crate::app::model_preview) fn set_lights(&self, lights: Arc<[ReachObjectLighting]>) {
        *self.lights.lock().unwrap_or_else(PoisonError::into_inner) = Some(lights);
    }

    /// The level's cloud gels: a draw whose light reads a sky's gel binds
    /// its texture and `p_analytical_gel_xform` (`super::gel`).
    pub(in crate::app::model_preview) fn set_gel(&self, gel: Arc<super::gel::ReachGel>) {
        *self.gel.lock().unwrap_or_else(PoisonError::into_inner) = Some(gel);
    }

    /// Each level instance's analytical light (`set_lightmap_analytical_light_constants`'s
    /// light: [`level_analytical_light`]), by scene instance; a draw of an
    /// instance not in the map reads the sky's light as before.
    pub(in crate::app::model_preview) fn set_instance_lights(&self, lights: Arc<InstanceLights>) {
        *self.instance_lights.lock().unwrap_or_else(PoisonError::into_inner) = Some(lights);
    }

    /// The level's turning devices (by object index).
    pub(in crate::app::model_preview) fn set_device_animations(&self, devices: crate::app::model_preview::next::games::halo3::device_animation::DeviceAnimations) {
        *self.devices.lock().unwrap_or_else(PoisonError::into_inner) = Some(devices);
    }

    /// The level's objects by object index: a draw reads its object's
    /// function values ([`Halo3LevelObjectState::functions_at`]: its
    /// definition's functions with Reach's exporters, a device's `position`
    /// and `power` (MCC Reach Sapien `device_compute_function_value`
    /// `0x1411414B0`, Halo 3's names), a turning gear's at its position
    /// then), as Halo 3's level draws do.
    pub(in crate::app::model_preview) fn set_level_objects(&self, objects: Arc<[Halo3LevelObjectState]>) {
        *self.level_objects.lock().unwrap_or_else(PoisonError::into_inner) = Some(objects);
    }

    /// The level's camera-attached sky instances ([`SkyFollow`]).
    pub(in crate::app::model_preview) fn set_sky_follow(&self, follow: Arc<SkyFollow>) {
        *self.sky_follow.lock().unwrap_or_else(PoisonError::into_inner) = Some(follow);
    }

    /// What one draw reads: the object view's values if set, else the
    /// level's, its globals looked up for `names` alone, the members the
    /// caller reads (FRAME-PERF: every pass's names were looked up and
    /// sorted per draw, twice, for the one block read).
    fn draw_values(&self, draw: &DrawContext<'_>, entry: EntryName, names: &[&str]) -> Arc<ReachObjectValues> {
        if let Some(object) = self.object.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return object;
        }
        let lights = self.lights.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let instance = draw.scene.instances.get(draw.instance as usize);
        let lighting = instance.map_or(InstanceLighting::None, |instance| instance.lighting);
        let instance_lights = self.instance_lights.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let own = instance_lights.as_ref().and_then(|map| map.by_instance.get(&draw.instance).copied());
        let omni = matches!(lighting, InstanceLighting::PerVertex { .. } | InstanceLighting::PerPixel { .. })
            && own.is_some_and(|index| instance_lights.as_ref().is_some_and(|map| map.omni.contains(&index)));
        let index = match lighting {
            InstanceLighting::Probe(index) => Some(index),
            _ => own.or_else(|| self.level.as_ref().and_then(|level| level.sky_light)),
        };
        let light = index.and_then(|index| lights.as_deref().and_then(|lights| lights.get(index as usize)));
        let view = draw.view;
        let stops = f32::from_bits(self.stops.load(Ordering::Relaxed));
        // A level object's light as its draw sets it: the chocolate
        // mountain at the view's render exposure and the object's LOD
        // distance (its fade's; 0 without one, as the game's other callers
        // pass), then the bounce constants.
        let drawn = light.filter(|l| l.mountain.is_some()).map(|l| {
            let distance = match instance.and_then(|i| i.fade.distance) {
                Some(crate::app::model_preview::next::scene::instance::DistanceFade::ObjectLod { center, radius, .. }) => {
                    let d = [0, 1, 2].map(|k| center[k] - view.position[k]);
                    ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - radius).max(0.0) * crate::app::model_preview::next::scene::instance::collection_lod_scale(view)
                }
                _ => 0.0,
            };
            blam_sim::render::render_objects_static_lighting_reach::reach_object_draw_light(l, distance, stops_exposure(stops)[2])
        });
        let light = drawn.as_ref().or(light);
        // The sky light's cloud gel: its texture and transform, only where
        // the sky has one (MCC sets the transform only with a gel bound).
        let level_gel = self.gel.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let gel = light.and_then(|l| Some((l, l.gel_sky?))).and_then(|(l, sky)| {
            let g = level_gel.as_deref()?;
            let texture = g.texture(sky)?.clone();
            Some((texture, blam_sim::render::lighting_interface_reach::gel_xform(g.scale, g.speed, g.direction, l.direction, draw.scene.constants.view.time)))
        });
        let vp = view.view_projection();
        let view_projection: [f32; 16] = std::array::from_fn(|i| vp[i / 4][i % 4]);
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (view_matrix, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        let level = self.level.as_deref();
        // The transparents' vertex fog, for their stage alone (the fog table
        // is made at stage 12, before it).
        // Every class alike (structure, objects, the sky): MCC Reach's
        // `render_method_submit_volatile_per_shader` (reach_tag_test
        // `0x140819610`) sets the vertex fog bool for a method whose
        // postprocess blends, at its lit and single-pass entries, to "no
        // `don't fog me` flag" (`atmosphere_set_vs_fog_enable`
        // `0x140803230`, ANDed with the view's fog being on); the
        // constants and table are set once before the transparents, the
        // sky's included (`c_player_view__render_transparents`
        // `0x1408376E0`: `set_constants_internal(…, 0)` then
        // `submit_and_render_sky`). `use custom setting` and the method's
        // `Custom fog setting index` are read by nothing here, as in MCC
        // Reach: that function tests the flags' bit 0 alone, where Halo 3's
        // (Ares `render_method_submit.cpp`) sets the custom setting's
        // constants (`set_atmosphere_constants_by_index`).
        let fog = if draw.stage == REACH_DEPTH_READ_STAGE && self.fogged { *self.fog.lock().unwrap_or_else(PoisonError::into_inner) } else { None };
        // `BABOON_REACH_DIAG=nofog` (tests only): the transparents' fog off,
        // for an A/B of a frame with and without it.
        #[cfg(test)]
        let fog = fog.filter(|_| !std::env::var("BABOON_REACH_DIAG").is_ok_and(|modes| modes.split(',').any(|m| m == "nofog")));
        let shadow_mask = *self.shadow_mask.lock().unwrap_or_else(PoisonError::into_inner);
        let simple_lights = self.simple_lights.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let every;
        let names = if crate::app::model_preview::next::stages::executor::frame_caches_off("globals") {
            every = self.uniform_names();
            &every[..]
        } else {
            names
        };
        let globals = names
            .iter()
            .copied()
            .filter_map(|name| {
                let value = match name {
                    _ if is_transparent_fog_constant(name) => reach_transparent_fog(name, fog.as_ref()),
                    "g_exposure" => Some(Gen3Value::Floats(stops_exposure(stops))),
                    "p_analytical_gel_xform" if gel.is_some() => gel.as_ref().map(|(_, rows)| Gen3Value::FloatArray(rows.to_vec())),
                    "g_alt_exposure" => Some(Gen3Value::Floats(stops_alt_exposure(stops))),
                    // The single-pass stage (4) draws before the mask is made
                    // (stage 7); stage 8 multiplies the mask onto its output
                    // instead (explicit 144). A single-pass draw reading the
                    // mask would read the one the last frame left in the
                    // target (the executor keeps targets between frames) and
                    // then take stage 8's on top: off for it.
                    // An omni uber light (`set_lightmap_analytical_light_constants`
                    // binds its position; the shader's omni branch).
                    "k_ps_bool_is_uber_light_directional" if omni => Some(Gen3Value::Integer(0)),
                    "shadow_mask_enabled" if shadow_mask.is_some() && canonical(entry) != super::level_frame::SINGLE_PASS && canonical(entry) != super::level_frame::SINGLE_PASS_FAR => Some(Gen3Value::Integer(1)),
                    // Ahead of `reach_level_global`, which answers
                    // `simple_light_count` 0.
                    _ => simple_light_global(name, entry, &simple_lights)
                        .or_else(|| level.and_then(|level| level_uniform(name, level, lighting)))
                        .or_else(|| reach_level_global(name, view, light)),
                };
                #[cfg(test)]
                let value = diagnostic_value(name, lighting, value);
                value.map(|value| (name.to_owned(), value))
            })
            .collect();
        // A turning device's pose at the view's time; else the default.
        let devices = self.devices.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let pose = crate::app::model_preview::next::games::halo3::device_animation::device_pose_for(devices.as_deref(), instance.map(|i| i.pick), draw.scene.constants.view.time);
        let objects = self.level_objects.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let functions = Halo3LevelObjectState::functions_for(objects.as_deref(), instance.map(|i| i.pick), draw.scene.constants.view.time);
        Arc::new(ReachObjectValues {
            view_projection,
            view: view_matrix,
            camera_to_world,
            pose,
            transform: instance.map(|instance| {
                let follow = self.sky_follow.lock().unwrap_or_else(PoisonError::into_inner).clone();
                match follow.as_ref().and_then(|follow| follow.get(&draw.instance)) {
                    Some(&(root, parallax)) => sky_follow_transform(instance.transform, root, parallax, view.position),
                    None => draw.scene.placed(draw.instance).unwrap_or(instance.transform),
                }
            }),
            change_colors: [[1.0; 3]; 4],
            globals,
            bound_sphere: [0.0, 0.0, 0.0, 1.0],
            time: draw.scene.constants.view.time,
            owner: instance_lights.as_ref().and_then(|map| map.unique_ids.get(&draw.instance)).map_or(0, |index| index & 0xFFF),
            functions,
            shadow_view_projection: None,
            camo_factor: None,
            view_height: view.size[1],
            gel: gel.map(|(texture, _)| texture),
        })
    }

    /// `interface`'s textures in binding order, each with the sampler of the
    /// slot its position names (B-5's rule).
    fn pass_textures(&self, interface: &WgpuInterface, values: &ReachObjectValues, cubemap: Option<&MaterialTexture>, dynamic_light: bool) -> Vec<MaterialTexture> {
        let rerender_map = if dynamic_light { self.simple_lights.lock().unwrap_or_else(PoisonError::into_inner).map } else { None };
        let mut bindings: Vec<_> = interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let resolved: Vec<_> = bindings
            .iter()
            .map(|binding| {
                let dynamic = cubemap.filter(|_| self.is_dynamic(&binding.name)).cloned();
                let mask = (engine_name(&binding.name) == "shadow_mask_texture")
                    .then(|| *self.shadow_mask.lock().unwrap_or_else(PoisonError::into_inner))
                    .flatten()
                    .map(|target| MaterialTexture::frame(target, crate::app::model_preview::next::gpu::SamplerState::point_clamp()));
                // The camo's view of what the object hides (`draw_pass`:
                // `SCENE_LDR_TEXTURE` reads `behind`), clamped and bilinear as
                // the game binds that extern (`submit_extern_texture`).
                let mask = mask.or_else(|| {
                    (engine_name(&binding.name) == "scene_ldr_texture")
                        .then(|| *self.scene_behind.lock().unwrap_or_else(PoisonError::into_inner))
                        .flatten()
                        .map(|target| MaterialTexture::frame(target, crate::app::model_preview::next::gpu::SamplerState::bilinear_clamp()))
                });
                // A re-render light's draw: its map (point, clamped) and a
                // white gel.
                let light = if !dynamic_light {
                    None
                } else if engine_name(&binding.name).ends_with("shadow_depth_map_1") {
                    rerender_map.map(|target| MaterialTexture::frame(target, crate::app::model_preview::next::gpu::SamplerState::point_clamp()))
                } else if binding.name.ends_with("dynamic_light_gel_texture") {
                    Some(crate::app::model_preview::next::games::halo3::level_frame::constant_texture(binding.kind, [255; 4]))
                } else {
                    None
                };
                let gel = (engine_name(&binding.name) == "analytical_gel").then(|| values.gel.clone()).flatten();
                let lightmap = dynamic.or(mask).or(light).or(gel).or_else(|| self.level.as_deref().and_then(|level| level_texture(&binding.name, level)));
                let bound = match lightmap {
                    Some(texture) => (texture.key, texture.source, texture.sampler),
                    None => match (self.array_parameters.iter().find(|(name, _)| *name == binding.name), self.parameter_textures.iter().find(|texture| texture.uniform == binding.name)) {
                        (Some((_, array)), _) => (array.key.clone(), array.source.clone(), array.sampler),
                        (None, Some(texture)) if parameter_kind_fits(texture, binding.kind) => {
                            crate::app::model_preview::next::games::halo3::materials::gen3_texture(texture, self.animated_frame(&binding.name, values))
                        }
                        _ => bound_texture(&self.gen3, &binding.name, binding.kind, self.animated_frame(&binding.name, values)),
                    },
                };
                (bound, binding.sampler_slot)
            })
            .collect();
        resolved
            .iter()
            
            .map(|((key, source, own), _)| {
                // Each texture its own state: the executor binds a slot with
                // its first member's, and a slot groups only equal states.
                MaterialTexture { key: key.clone(), sampler: *own, source: source.clone() }
            })
            .collect()
    }

    fn animated_frame(&self, uniform: &str, values: &ReachObjectValues) -> Option<usize> {
        let count = self.gen3.textures.iter().find(|texture| texture.uniform == uniform).map_or(0, |texture| texture.frames.len());
        if count == 0 {
            return None;
        }
        self.gen3
            .animations
            .iter()
            .find(|animation| animation.writes == Gen3Animated::Frame && animation.uniform == uniform)
            .map(|animation| animation.frame(count, values.time, values.owner, values.functions.as_ref()))
    }

    fn entry_pass(&self, entry: EntryName) -> Option<&EntryPass> {
        self.passes.iter().find(|pass| pass.entry == entry)
    }

    /// Tests: `entry`'s texture bindings by name with the key each binds
    /// (no cubemap, the default values).
    #[cfg(test)]
    pub(crate) fn bound_texture_keys(&self, entry: EntryName) -> Vec<(String, crate::app::model_preview::next::cache::textures::TextureKey)> {
        let Some(pass) = self.entry_pass(entry) else { return Vec::new() };
        let mut names: Vec<_> = pass.interface.textures.iter().map(|b| (b.binding, b.name.clone())).collect();
        names.sort_by_key(|(binding, _)| *binding);
        let textures = self.pass_textures(&pass.interface, &ReachObjectValues::default(), None, false);
        names.into_iter().map(|(_, name)| name).zip(textures.into_iter().map(|t| t.key)).collect()
    }

    /// Tests: the parameter texture bound for `uniform` beyond the GL
    /// preview's material's own.
    #[cfg(test)]
    pub(crate) fn parameter_texture(&self, uniform: &str) -> Option<&blam_sim::render_methods::render_method_types::Gen3Texture> {
        self.parameter_textures.iter().find(|texture| texture.uniform == uniform)
    }

    /// Tests: the key a binding `name` of `kind` takes outside any pass's
    /// interface (as [`Self::pass_textures`] resolves it, default values).
    #[cfg(test)]
    pub(crate) fn key_for_binding(&self, name: &str, kind: InterfaceTextureKind) -> crate::app::model_preview::next::cache::textures::TextureKey {
        let binding = blam_shade::interface::TextureBinding { name: name.to_owned(), kind, binding: 0, sampler_slot: 0 };
        let interface = WgpuInterface { textures: vec![binding], ..Default::default() };
        self.pass_textures(&interface, &ReachObjectValues::default(), None, false).remove(0).key
    }

    /// Tests: whether a binding is filled at draw time rather than from the
    /// method (a dynamic environment map takes the instance's cubemap).
    #[cfg(test)]
    pub(crate) fn binds_at_draw(&self, name: &str) -> bool {
        self.is_dynamic(name)
    }

    /// Tests: every pass's entry with its bound texture keys.
    #[cfg(test)]
    pub(crate) fn all_bound_texture_keys(&self) -> Vec<(EntryName, Vec<(String, crate::app::model_preview::next::cache::textures::TextureKey)>)> {
        self.passes.iter().map(|pass| (pass.entry, self.bound_texture_keys(pass.entry))).collect()
    }
}

impl MaterialPasses for ReachMaterial {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        blam_sim::render_methods::render_method_types::kept_lod_biases(&self.gen3.values)
    }


    /// The entry's pass on the skinned vertex, whatever `vertex` the executor
    /// names: an object's mesh is the skinned vertex.
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        self.entry_pass(canonical(entry)).map(|pass| pass.pass.clone())
    }

    /// Never: every draw's block holds its own instance's nodes and light.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let Some(pass) = self.entry_pass(canonical(entry)) else { return Vec::new() };
        // The textures read no global (`pass_textures`): none looked up.
        let mut textures = self.pass_textures(&pass.interface, &self.draw_values(draw, entry, &[]), self.draw_cubemap(draw).as_ref(), canonical(entry) == DYNAMIC_LIGHT);
        let level = self.object.lock().unwrap_or_else(PoisonError::into_inner).is_none();
        if level && draw.stage == REACH_DEPTH_READ_STAGE && reach_depth_constants(draw.view).is_some() {
            bind_depth_buffer(&pass.interface, &mut textures);
        }
        if draw.stage == REACH_DEPTH_READ_STAGE && self.fogged && self.fog.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
            bind_fog_table(&pass.interface, &mut textures);
        }
        textures
    }

    /// A structure pass reading `per_vertex_lightprobe_buffer` binds its
    /// BSP's per-vertex block; nothing else reads storage.
    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let _ = draw;
        let Some(pass) = self.entry_pass(canonical(entry)) else { return Vec::new() };
        match (&self.level, pass.interface.buffers.is_empty()) {
            (Some(level), false) => level.per_vertex.iter().map(|(data, _)| data.clone()).collect(),
            _ => Vec::new(),
        }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let Some(block) = self.entry_pass(canonical(entry)).and_then(|pass| pass.interface.block.as_ref()) else { return Vec::new() };
        let maps = self.node_maps.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let map = maps.as_deref().and_then(|maps| maps.get(&(draw.mesh.0, draw.part)));
        let names: Vec<&str> = block.members.iter().map(|member| member.name.as_str()).collect();
        let mut values = self.draw_values(draw, entry, &names);
        // The shadow map is drawn from the light (`generate_shadow_depth`
        // sets `shadow_view_projection` over the camera's for its draws).
        if canonical(entry) == OBJECT_SHADOW_GENERATE
            && let Some(view_projection) = values.shadow_view_projection
        {
            values = Arc::new(ReachObjectValues { view_projection, ..(*values).clone() });
        }
        // `ReachGame::camo`'s pass values, for the camo's own draw alone.
        if canonical(entry) == CAMO
            && let Some(factor) = values.camo_factor
        {
            let mut globals = values.globals.clone();
            for name in ["k_vs_active_camo_factor", "p_lighting_constant_9"] {
                globals.insert(name.to_owned(), Gen3Value::Floats(factor));
            }
            values = Arc::new(ReachObjectValues { globals, ..(*values).clone() });
        }
        self.block_bytes(block, &values, map.map(|map| &map[..]))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        SortLayer(self.gen3.sort_layer as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A binormal on `N × T`'s side keeps scale +1 (w = 1); a mirrored one
    /// gets −1 (w = 0), and the shader's `w * 2 - 1` gives the GL patch's
    /// sign back either way.
    #[test]
    fn handedness_rides_the_position_w_as_the_game_stores_it() {
        let (n, t) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        // N × T = +y.
        assert_eq!(handedness_w(n, t, [0.0, 1.0, 0.0]), 1.0);
        assert_eq!(handedness_w(n, t, [0.0, -1.0, 0.0]), 0.0, "mirrored");
        for binormal in [[0.0, 1.0, 0.0], [0.0, -1.0, 0.0]] {
            let gl_sign = if handedness_w(n, t, binormal) == 0.0 { -1.0 } else { 1.0 };
            let side: f32 = binormal[1];
            assert_eq!(handedness_w(n, t, binormal) * 2.0 - 1.0, gl_sign);
            assert_eq!(gl_sign, side.signum());
        }
    }

    /// Six attributes, 80 bytes, position four floats at location 0; a pass
    /// reading the binormal or integer indices is refused.
    #[test]
    fn the_reach_skinned_layout_carries_a_four_float_position() {
        let layout = reach_skinned_layout();
        let sum: u32 = layout.attributes.iter().map(|a| a.format.size()).sum();
        assert_eq!(sum, layout.stride);
        assert_eq!((layout.attributes[0].location, layout.attributes[0].format), (0, VertexFormat::Float32x4));
        let attribute = |semantic: &str, ty| blam_shade::interface::Attribute { semantic: semantic.to_owned(), location: 0, ty };
        let fed = WgpuInterface { attributes: vec![attribute("POSITION0", ValueType::Vec4), attribute("BLENDWEIGHT0", ValueType::Vec4)], ..Default::default() };
        assert!(attributes_fed(&fed).is_ok());
        let binormal = WgpuInterface { attributes: vec![attribute("BINORMAL0", ValueType::Vec3)], ..Default::default() };
        assert!(attributes_fed(&binormal).is_err());
        let uint_indices = WgpuInterface { attributes: vec![attribute("BLENDINDICES0", ValueType::UVec4)], ..Default::default() };
        assert!(attributes_fed(&uint_indices).is_err());
    }

    fn definition(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|entry| (*entry).to_owned()).collect()
    }

    /// The GL preview's entries: opaque draws albedo then `static_sh`; a
    /// blended method lights with `single_pass_single_probe` where it has
    /// one (the control: Halo 3's rule would keep `static_sh`), and with its
    /// static entry where it has none; no lit entry, no material.
    #[test]
    fn entries_follow_the_gl_preview_for_reach() {
        let full = definition(&["albedo", "static_sh", "static_per_vertex", "single_pass_single_probe"]);
        assert_eq!(reach_entries(&full, Gen3Blend::Opaque), Some(vec![(ALBEDO, "albedo"), (LIT, "static_sh")]));
        assert_eq!(reach_entries(&full, Gen3Blend::AlphaBlend), Some(vec![(LIT, "single_pass_single_probe")]));
        // Halo 3's rule (`halo3::materials::lit_entry`) keeps the first static
        // entry for a blended method too: Reach's single-pass swap is the
        // difference this case catches.
        assert_ne!(reach_entries(&full, Gen3Blend::AlphaBlend), Some(vec![(LIT, "static_sh")]));
        let static_only = definition(&["albedo", "static_per_vertex"]);
        assert_eq!(reach_entries(&static_only, Gen3Blend::Additive), Some(vec![(LIT, "static_per_vertex")]));
        assert_eq!(reach_entries(&definition(&["shadow_generate"]), Gen3Blend::Opaque), None);
    }

    /// `compile_passes`' `prt[0]` for Reach: an opaque method's
    /// `static_prt_ambient`; a blended one's `single_pass_single_probe_ambient`
    /// only when it lights by `single_pass_single_probe`
    /// (`single_pass_entries`); else none. The PRT layout differs from the
    /// bare skinned vertex's (the control: a mesh without the stream must not
    /// take the PRT passes), and the PRT semantics feed `BLENDWEIGHT1` as a
    /// float where the skinned ones refuse it.
    #[test]
    fn prt_entries_follow_compile_passes() {
        let both = definition(&["static_sh", "static_prt_ambient", "single_pass_single_probe", "single_pass_single_probe_ambient"]);
        assert_eq!(reach_prt_entry(&both, Gen3Blend::Opaque), Some("static_prt_ambient"));
        assert_eq!(reach_prt_entry(&both, Gen3Blend::AlphaBlend), Some("single_pass_single_probe_ambient"));
        let no_single = definition(&["static_sh", "static_prt_ambient", "single_pass_single_probe_ambient"]);
        assert_eq!(reach_prt_entry(&no_single, Gen3Blend::AlphaBlend), None, "the ambient twin goes with the single-pass entry");
        assert_eq!(reach_prt_entry(&definition(&["static_sh"]), Gen3Blend::Opaque), None);
        assert_ne!(reach_prt_layout_id(), reach_skinned_layout().id());
        let prt = WgpuInterface {
            attributes: vec![blam_shade::interface::Attribute { semantic: "BLENDWEIGHT1".to_owned(), location: 0, ty: ValueType::Float }],
            ..WgpuInterface::default()
        };
        assert!(attributes_fed_by(&prt, &PRT_SKINNED_SEMANTICS).is_ok());
        assert!(attributes_fed(&prt).is_err(), "the bare skinned vertex has no BLENDWEIGHT1");
    }

    /// A part's slots take its map's nodes' rows; an empty pose stays bound;
    /// a node past the pose stays identity.
    #[test]
    fn a_node_map_picks_the_parts_rows() {
        let pose: Vec<[f32; 4]> = (0..9).map(|i| [i as f32; 4]).collect();
        let local = mapped_pose(&pose, &[2, 0, 5]);
        assert_eq!(local.len(), 9);
        assert_eq!(local[0], [6.0; 4], "slot 0 is node 2's first row");
        assert_eq!(local[3], [0.0; 4], "slot 1 is node 0");
        assert_eq!(local[6], [1.0, 0.0, 0.0, 0.0], "node 5 is past the pose: identity");
        assert_eq!(mapped_pose(&[], &[3])[1], [0.0, 1.0, 0.0, 0.0]);
    }

    /// A level draw's globals: the probe's vMF and analytical light, the
    /// default sample's without one (never Halo 3's SH constants), Reach's
    /// exposure, and Halo 3's frame constants for the rest.
    #[test]
    fn level_globals_take_the_reach_probe() {
        let view = View { size: [800, 600], position: [1.0, 2.0, 3.0], ..View::default() };
        let mut light = reach_default_object_lighting(0.0);
        light.dual_vmf[1] = [9.0, 8.0, 7.0, 1.0];
        light.direction = [0.0, 0.0, 1.0];
        assert_eq!(reach_level_global("p_lighting_constant_1", &view, Some(&light)), Some(Gen3Value::Floats([9.0, 8.0, 7.0, 1.0])));
        assert_eq!(reach_level_global("v_lighting_constant_1", &view, Some(&light)), Some(Gen3Value::Floats([9.0, 8.0, 7.0, 1.0])));
        let default = reach_default_object_lighting(0.0);
        assert_eq!(reach_level_global("p_lighting_constant_1", &view, None), Some(Gen3Value::Floats(default.dual_vmf[1])));
        assert_eq!(reach_level_global("p_lighting_constant_7", &view, Some(&light)), None, "past the four vMF");
        assert_eq!(reach_level_global("k_ps_analytical_light_direction", &view, Some(&light)), Some(Gen3Value::Floats([0.0, 0.0, 1.0, 0.0])));
        assert_eq!(reach_level_global("g_exposure", &view, None), Some(Gen3Value::Floats(stops_exposure(0.0))));
        assert_eq!(reach_level_global("Camera_Position_PS", &view, None), Some(Gen3Value::Floats([1.0, 2.0, 3.0, 0.0])));
        assert_eq!(reach_level_global("dynamic_environment_blend", &view, None), Some(Gen3Value::Floats([0.0, 0.0, 0.0, 1.0])), "Reach's, not Halo 3's");
    }

    /// A pre-lighting decal writes the albedo's RGB alone (alpha too only
    /// when its specular modulates), never the normal, depth tested but not
    /// written, pulled toward the eye; the control: the plain blended lit
    /// pass has no bias and writes every target.
    #[test]
    fn decals_draw_into_the_albedo_as_the_gl_preview_does() {
        let leave = decal_state(Gen3Blend::AlphaBlend, false, false);
        assert!(!leave.depth_write);
        assert_eq!(leave.write_mask, [wgpu::ColorWrites::COLOR.bits() as u8, 0, 0, 0]);
        let bias = leave.bias.state();
        assert_eq!((bias.constant, bias.slope_scale), (crate::app::model_preview::next::games::halo3::decals::DECAL_FLOAT_BIAS, 0.5), "Halo 3's float bias and GL's -0.5, reversed");
        let gl_steps = (0.000_005 * crate::app::model_preview::common::camera::DEPTH_UNITS).round() as i32;
        assert_ne!(bias.constant, gl_steps, "GL's 24-bit constant in float steps (84) is the control: too small on float depth");
        let modulate = decal_state(Gen3Blend::Multiply, false, true);
        assert_eq!(modulate.write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        let lit = pass_state(LIT, Gen3Blend::AlphaBlend, false);
        assert_eq!(lit.bias, DepthBiasKey::NONE);
        assert_ne!(lit.write_mask, leave.write_mask);
        let post = post_lighting_decal_state(Gen3Blend::AlphaBlend, false);
        assert_eq!((post.bias, post.blend), (decal_bias(), lit.blend));
    }

    /// A decal draws its `default`: at [`DECAL`] before the lights, at
    /// [`LIT`] after them; without `default`, nothing.
    #[test]
    fn decal_entries_follow_the_render_pass() {
        let entries = definition(&["default", "albedo"]);
        assert_eq!(decal_entries(&entries, false), Some(vec![(DECAL, "default")]));
        assert_eq!(decal_entries(&entries, true), Some(vec![(LIT, "default")]));
        assert_eq!(decal_entries(&definition(&["albedo"]), false), None);
    }

    /// The level frame's lit entries reach the material's own lit pass; its
    /// albedo, single-pass and decal entries stay themselves.
    #[test]
    fn level_entries_map_to_the_lit_pass() {
        use super::super::level_frame::{SINGLE_PASS, STATIC_LIGHTING, TRANSPARENT};
        assert_eq!((canonical(STATIC_LIGHTING), canonical(TRANSPARENT)), (LIT, LIT));
        for kept in [ALBEDO, SINGLE_PASS, DECAL, LIT] {
            assert_eq!(canonical(kept), kept);
        }
    }

    /// A cluster's draw passes its record's offset as stored (x = +offset,
    /// so `SV_VertexID − x` is the vertex less it, as MCC
    /// `render_cluster_mesh_part` sets it); an instance's is 0 (the control:
    /// unchanged), both at the block's hdr scale; the compression scalar is
    /// the BSP's; other names are not the lightmap's.
    #[test]
    fn lightmap_constants_follow_the_draw() {
        let level = ReachLevelBindings { compress: [3.5, 0.0, 0.0, 0.0], per_vertex: Some((StorageData::new(Arc::from(vec![0u8; 8])), 2.0)), ..Default::default() };
        let cluster = InstanceLighting::PerVertex { bsp: 0, offset: 120 };
        assert_eq!(level_uniform("per_vertex_lighting_offset", &level, cluster), Some(Gen3Value::Floats([120.0, 2.0, 0.0, 0.0])));
        let instance = InstanceLighting::PerVertex { bsp: 0, offset: 0 };
        assert_eq!(level_uniform("per_vertex_lighting_offset", &level, instance), Some(Gen3Value::Floats([0.0, 2.0, 0.0, 0.0])));
        assert_eq!(level_uniform("p_lightmap_compress_constant_0", &level, instance), Some(Gen3Value::Floats([3.5, 0.0, 0.0, 0.0])));
        assert_eq!(level_uniform("g_exposure", &level, instance), None);
        assert!(level_texture("GlobalTexture_lightprobe_hdr_color_ps", &level).is_none(), "no map given");
        assert!(level_texture("base_map", &level).is_none());
    }

    /// The lightmap's engine maps bind under their `GlobalTexture_` names;
    /// a method parameter of the same bare name is not one of them (the
    /// shared normalizer keeps the origin), nor is the direction LUT, a
    /// parameter bound with the material's others.
    #[test]
    fn level_textures_are_engine_textures_only() {
        let map = crate::app::model_preview::next::games::halo3::level_frame::constant_texture(InterfaceTextureKind::D2, [1, 2, 3, 4]);
        let level = ReachLevelBindings { direction: Some(map.clone()), ..Default::default() };
        assert_eq!(level_texture("GlobalTexture_lightprobe_dir_and_bandwidth_ps", &level).map(|t| t.key), Some(map.key));
        assert!(level_texture("UserParameterTexture_lightprobe_dir_and_bandwidth_ps", &level).is_none(), "a parameter, not the engine's");
        assert!(level_texture("UserParameterTexture_g_direction_lut", &level).is_none());
        assert_eq!(engine_name("GlobalTexture_scene_ldr_texture"), "scene_ldr_texture");
        assert_eq!(engine_name("shadow_mask_texture"), "shadow_mask_texture");
        assert_eq!(engine_name("UserParameterTexture_scene_ldr_texture"), "UserParameterTexture_scene_ldr_texture");
    }

    fn simple_light(position: [f32; 3]) -> super::super::lights::ReachSimpleLight {
        super::super::lights::ReachSimpleLight {
            bsp: 0,
            instance: 0,
            position,
            forward: [0.0, 0.0, -1.0],
            up: [1.0, 0.0, 0.0],
            color: [2.0, 1.0, 0.5],
            cone: super::super::lights::inline_cone(Some((0.5f32.cos(), 4.0)), 2.0),
            far: [1.0, 5.0],
            fade_out: 100.0,
            fade_start: 50.0,
            spot: true,
        }
    }

    /// The static passes read the view's inline lights (count and the 40
    /// rows) ahead of `reach_level_global`'s 0; a re-render light's entry
    /// reads its own light as light 0 with its shadow constants; the
    /// controls: with no lights set nothing answers (the fallback's 0
    /// stands), and a static draw never reads `Shadow_Projection`.
    #[test]
    fn simple_light_globals_follow_the_draw() {
        use super::super::lights::{DYNAMIC_LIGHT_ENTRIES, ReachInlineLights, ReachRerenderLights};
        use super::super::level_frame::STATIC_LIGHTING;
        let view = View { size: [800, 600], position: [0.0, 0.0, 0.0], ..View::default() };
        assert_eq!(simple_light_global("simple_light_count", STATIC_LIGHTING, &SimpleLightBindings::default()), None, "control: no lights set");
        let inline = Arc::new(ReachInlineLights::new(vec![simple_light([0.0, 0.0, 3.0]), simple_light([0.0, 1.0, 3.0])], 8));
        inline.set_view(&view);
        let rerender = Arc::new(ReachRerenderLights::new(vec![simple_light([5.0, 0.0, 3.0])], 8, false));
        let _ = rerender.stages(&view, crate::app::model_preview::next::stages::desc::TargetRef::Frame(30));
        let bindings = SimpleLightBindings { inline: Some(inline), rerender: Some(rerender), map: None };
        assert_eq!(simple_light_global("simple_light_count", STATIC_LIGHTING, &bindings), Some(Gen3Value::Integer(2)));
        let Some(Gen3Value::FloatArray(rows)) = simple_light_global("simple_lights", STATIC_LIGHTING, &bindings) else { panic!("rows") };
        assert_eq!(rows.len(), 40);
        assert_eq!(simple_light_global("Shadow_Projection", STATIC_LIGHTING, &bindings), None, "control: a static draw");
        let entry = DYNAMIC_LIGHT_ENTRIES[0];
        assert_eq!(simple_light_global("simple_light_count", entry, &bindings), Some(Gen3Value::Integer(1)), "the re-render light alone, as light 0");
        let Some(Gen3Value::FloatArray(columns)) = simple_light_global("Shadow_Projection", entry, &bindings) else { panic!("a projection") };
        assert_eq!(columns.len(), 4);
        assert_eq!(simple_light_global("dynamic_light_shadowing", entry, &bindings), Some(Gen3Value::Integer(1)), "a spot casts");
        assert_eq!(simple_light_global("simple_light_count", DYNAMIC_LIGHT_ENTRIES[1], &bindings), Some(Gen3Value::Integer(2)), "an unused slot reads the inline lights");
        assert_eq!(reach_level_global("simple_light_count", &view, None), Some(Gen3Value::Integer(0)), "the fallback these come ahead of");
    }

    /// Every re-render light slot reaches the material's `dynamic_light`
    /// pass; the definition's `dynamic_light_hq_shadows` wins over
    /// `dynamic_light`; neither, none.
    #[test]
    fn dynamic_light_entries_reach_the_pass() {
        for entry in super::super::lights::DYNAMIC_LIGHT_ENTRIES {
            assert_eq!(canonical(entry), DYNAMIC_LIGHT);
        }
        assert_eq!(dynamic_light_entry(&definition(&["dynamic_light", "dynamic_light_hq_shadows"])), Some("dynamic_light_hq_shadows"));
        assert_eq!(dynamic_light_entry(&definition(&["albedo", "dynamic_light"])), Some("dynamic_light"));
        assert_eq!(dynamic_light_entry(&definition(&["albedo"])), None);
        assert!(is_simple_lights("simple_lights") && !is_simple_lights("simple_light_count"));
    }

    /// A draw takes its instance's own image, else its cluster's; another
    /// BSP, a cluster with no list, or a BSP with no bitmap take the default
    /// cube (the control: the cluster fallback is not the instance's image).
    #[test]
    fn cubemaps_follow_the_instance_then_the_cluster() {
        let table = ReachCubemapTable { source: None, bsps: vec![(0, Some("c".to_owned()), vec![Some(4), None]), (1, None, vec![Some(2)])] };
        assert_eq!(table.choice(Some((0, 0)), Some(7)), Some(("c", 7)));
        assert_eq!(table.choice(Some((0, 0)), None), Some(("c", 4)));
        assert_ne!(table.choice(Some((0, 0)), None), table.choice(Some((0, 0)), Some(7)));
        assert_eq!(table.choice(Some((0, 1)), None), None, "no list");
        assert_eq!(table.choice(Some((1, 0)), Some(1)), None, "no bitmap");
        assert_eq!(table.choice(Some((5, 0)), Some(1)), None, "unknown BSP");
        assert_eq!(table.choice(None, Some(1)), None, "no cluster");
    }

    /// The halogram's depth fade reads this frame's depth back as the
    /// distance along the view (`1 / (z − d·y)`), from the free camera's
    /// view; controls: the constants as they were (all zero) read an
    /// infinite distance, and an orbit view (GL form) gets none.
    #[test]
    fn the_depth_constants_decode_the_levels_depth() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera { yaw: 0.4, pitch: 0.2, ..FlyingCamera::default() }.view([64, 32]);
        let k = reach_depth_constants(&view).expect("the free camera's depth decodes");
        let forward = match reach_level_global(REACH_CAMERA_FORWARD, &view, None) {
            Some(Gen3Value::Floats(f)) => [f[0], f[1], f[2]],
            other => panic!("{other:?}"),
        };
        for distance in [0.5f32, 30.0, 900.0] {
            let p = std::array::from_fn(|i| view.position[i] + forward[i] * distance);
            let clip = view.clip(p);
            let d = clip[2] / clip[3];
            let decoded = 1.0 / (k[2] - d * k[1]);
            assert!((decoded - distance).abs() <= distance * 1e-3, "{distance}: {decoded}");
            assert!((1.0 / (0.0 - d * 0.0)).is_infinite(), "control: unset constants");
        }
        assert!(matches!(reach_level_global(REACH_DEPTH_CONSTANTS, &view, None), Some(Gen3Value::Floats(v)) if v == k));
        let orbit = View { depth: DepthConvention::GlFixup, ..view };
        assert!(reach_depth_constants(&orbit).is_none() && reach_level_global(REACH_DEPTH_CONSTANTS, &orbit, None).is_none());
    }

    /// Only the engine's `depth_buffer` moves onto the frame's depth, in the
    /// stage that holds it read-only; controls: a method parameter of that
    /// name and another engine map keep theirs.
    #[test]
    fn only_the_engine_depth_buffer_binds_the_depth() {
        use crate::app::model_preview::next::stages::desc::TargetRef;
        use blam_shade::interface::TextureBinding;
        let frame = super::super::level_frame::reach_level_frame(ShaderId(3), Vec::new());
        assert!(frame.stages.iter().any(|s| s.name == REACH_DEPTH_READ_STAGE && s.depth_read_only));
        let binding = |name: &str, binding: u32| TextureBinding { name: name.to_owned(), kind: InterfaceTextureKind::D2, binding, sampler_slot: binding };
        let interface = WgpuInterface {
            textures: vec![binding("GlobalTexture_depth_buffer", 2), binding("UserParameterTexture_depth_buffer", 0), binding("GlobalTexture_scene_ldr_texture", 1)],
            ..Default::default()
        };
        let solid = || crate::app::model_preview::next::games::halo3::level_frame::constant_texture(InterfaceTextureKind::D2, [255; 4]);
        let mut textures = vec![solid(), solid(), solid()];
        bind_depth_buffer(&interface, &mut textures);
        assert_eq!(textures.iter().map(|t| t.frame_target()).collect::<Vec<_>>(), [None, None, Some(TargetRef::Depth)]);
    }

    /// The kit binds the two names to the externs they are answered as
    /// (`illum_palettized_depth_fade`); control: its `depth_buffer` is the
    /// `z target` extern, not a value.
    #[test]
    fn the_kit_binds_the_depth_fade_externs() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("skipping: no Reach kit");
            return;
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let option = reader.render_method_option("shaders\\screen_options\\illum_palettized_depth_fade").expect("the option");
        let extern_of = |name: &str| {
            let parameter = option.parameters.iter().find(|p| p.parameter_name == name).unwrap_or_else(|| panic!("{name}"));
            let source: &'static str = parameter.source_extern.expect("an extern").get().into();
            source
        };
        assert_eq!(extern_of(REACH_DEPTH_CONSTANTS.trim_start_matches("UserParameter_")), "depth constants");
        assert_eq!(extern_of(REACH_CAMERA_FORWARD.trim_start_matches("UserParameter_")), "camera forward");
        assert_eq!(extern_of("depth_buffer"), "z target");
    }

    /// REACH-WIND: the `tree animation timer` is MCC Reach's
    /// `((N mod 0x19999) / 2¹⁶) · 0.625` of the 16.16 render clock, a saw
    /// that wraps every 104857/65536 s; Halo 3's is `frac(ticks/60 · 0.6)`.
    /// Control: the two games' saws differ.
    #[test]
    fn the_tree_animation_timer_is_the_games_saw() {
        let expect = |time: f32| {
            let n = (f64::from(time) * 65536.0).floor() as u64;
            (n % 104_857) as f32 / 65536.0 * 0.625
        };
        for time in [0.0f32, 0.25, 0.8, 1.3, 1.599, 1.6, 2.4, 37.75, 1000.0] {
            let got = reach_tree_animation_timer(time);
            assert!((got - expect(time)).abs() < 1e-6, "{time}: {got} against {}", expect(time));
            assert!((0.0..1.0).contains(&got), "{time}: {got}");
        }
        assert_eq!(reach_tree_animation_timer(0.0), 0.0);
        assert!((reach_tree_animation_timer(0.8) - 0.5).abs() < 1e-4, "half way at 0.8 s");
        // One period on: 104857 / 65536 s.
        let period = 104_857.0 / 65536.0;
        assert!((reach_tree_animation_timer(0.3 + period) - reach_tree_animation_timer(0.3)).abs() < 1e-4);
        // Control: Halo 3's timer is another saw (0.6 a second, per tick).
        let h3 = crate::app::model_preview::next::games::halo3::materials::halo3_tree_animation_timer;
        assert!((h3(0.5) - 0.3).abs() < 1e-5 && (h3(1.0) - 0.6).abs() < 1e-5 && (h3(2.0) - 0.2).abs() < 1e-4);
        assert!((reach_tree_animation_timer(1.0) - h3(1.0)).abs() > 0.01, "the games' timers differ");
    }

    /// The kit's foliage options bind `g_tree_animation_coeff` to the
    /// `tree animation timer` extern (what [`TREE_ANIMATION_COEFF`]
    /// answers); control: `animation_amplitude_horizontal` is the method's
    /// own value, no extern.
    #[test]
    fn the_kit_binds_the_tree_animation_timer() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("skipping: no Reach kit");
            return;
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        for option in ["material_flat", "material_specular", "material_translucent"] {
            let option = reader.render_method_option(&format!("shaders\\foliage_options\\{option}")).expect("the option");
            let parameter = option.parameters.iter().find(|p| p.parameter_name == TREE_ANIMATION_COEFF.trim_start_matches("UserParameter_")).expect("g_tree_animation_coeff");
            let source: &'static str = parameter.source_extern.expect("an extern").get().into();
            assert_eq!(source, "tree animation timer");
        }
        let method = reader.render_method_option("shaders\\foliage_options\\material_translucent").expect("the option");
        let amplitude = method.parameters.iter().find(|p| p.parameter_name == "animation_amplitude_horizontal").expect("the option declares the amplitude");
        let source: Option<&'static str> = amplitude.source_extern.map(|e| e.get().into());
        assert!(matches!(source, None | Some("none")), "the amplitude is the method's own value, no extern: {source:?}");
    }

    /// REACH-MISSING (forge_halo's far sea, the user's 463/465 against
    /// Sapien 464): Reach's load postprocess (`sub_140B32C00` →
    /// `sub_140B33B60(method, 1)`, MCC Reach Sapien) splits
    /// `specular_color_by_angle` into `specular_tint` (its color 0),
    /// `fresnel_color` (its color 1) and `fresnel_curve_steepness` (its
    /// exponent). `forge_halo_terrain_water` holds only the by-angle
    /// function (black, then (5, 6, 8)/255; exponent 5); read as the level
    /// reads it, its pixel shader takes those, not the option defaults
    /// (white, mid grey), which tinted its cubemap reflection about 25×
    /// brighter at grazing angles. The control: the tag read without the
    /// split resolves to the defaults.
    #[test]
    fn forge_halo_far_sea_takes_its_specular_color_by_angle() {
        use crate::app::model_preview::load::TagReader;
        use blam_tags::render_method::{ParameterSource, RenderMethod, ResolvedRenderMethod, ResolvedValue};
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloReach) else {
            eprintln!("no Reach kit, skipped");
            return;
        };
        let reader = TagReader::new(&source);
        let path = "levels\\multi\\forge_halo\\shaders\\forge_halo_terrain_water";
        let color = |method: &RenderMethod, name: &str| -> [f32; 3] {
            let definition = reader.render_method_definition(&method.definition_path).expect("the definition");
            let resolved = ResolvedRenderMethod::resolve(method, &definition, |path| reader.render_method_option(path).map(|option| (*option).clone()));
            match resolved.find(name).map(|p| &p.source) {
                Some(ParameterSource::Inline(ResolvedValue::Color(c))) => [c[0], c[1], c[2]],
                other => panic!("{name}: {other:?}"),
            }
        };
        let read = reach_read_method(&reader, path, "shader", u32::from_be_bytes(*b"rmsh")).expect("the far sea's shader");
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
        assert!(near(color(&read, "specular_tint"), [0.0, 0.0, 0.0]), "{:?}", color(&read, "specular_tint"));
        assert!(near(color(&read, "fresnel_color"), [5.0 / 255.0, 6.0 / 255.0, 8.0 / 255.0]), "{:?}", color(&read, "fresnel_color"));
        let tag = reader.load(path, "shader", *b"rmsh").expect("the tag");
        let raw = RenderMethod::from_tag(&tag).expect("a render method");
        let default = color(&raw, "fresnel_color");
        assert!(default.iter().all(|c| (c - 0.5).abs() < 0.01), "control: unsplit, the option default (128/255) {default:?}");
    }
}

//! Halo 4's object imposters on the wgpu renderer (G-H4g; 2-h4-placed §12):
//! the low `imposter_model` an object's `.model` names, drawn in its
//! model's place past the imposter render distance, the hand-over between
//! the two a 16-level stencil stipple.
//!
//! # The rules (engine `blam_sim::objects::object_lod_halo4`)
//!
//! `model_postprocess_lod` (M `0x1401E0A80`) fills the `.model`'s unset
//! distances from the runtime radius (half the diagonal of the render
//! model's `compression info[0]` position bounds) and clears the `imposter
//! model` unless the `impo` has a mesh with vertices and indices and its
//! regions, permutations and mesh indices equal the render model's
//! ([`impo_matches`]). `compute_lod_and_alpha` (M `0x140657DB0`) gives each
//! object per view a model and an imposter alpha from its LOD distance
//! `max(0, |centre − camera| − radius) × S`.
//!
//! # The draw (`c_imposter_renderer::render` M `0x1408A2900`, read this round)
//!
//! Pass 7 (stage 5, after the instance imposters, "object imposters"): cull
//! mode 2 (back), colour write 15, z mode 0 (tested and written), stencil
//! mode 9, explicit 116 (`explicit_shaders\imposters\render_imposter`)
//! vertex type 27 (`s_object_imposter_vertex`) entry 0 (`_default`'s
//! `object_imposter` pass; entry 1, `albedo`, only for pass 2). Per object
//! (`s_render_type_imposter::render_object` M `0x1408F54E0`, drawn when the
//! imposter byte ≠ 0; `sub_1408F5620`):
//! `setup_per_object_render_state(.., imposter 1, value 160)` (the object's
//! lighting, and `rasterizer_stipple_set_fade_byte`: mode 20 at `0xA0 | (255
//! − imposter byte) >> 4`, [`imposter_reference`]), `0x5E0000` = `1 −
//! byte/255` (`k_ps_imposter_blend_alpha`, read only by `albedo`),
//! `0x5E0001` = (`impo.brightness adjustment` + 1, 0, 0, 0)
//! (`k_ps_imposter_adjustment_constants`: `sub_1408A3560`); then per region
//! with a mesh count, the `impo` mesh at the region's mesh index, part 0,
//! rigid when the `impo` has at most one node map. The pixel stage writes
//! `PackRGBk` of the lit colour into the albedo and the normal into the
//! normal target, and mode 9's 0xA0 sets bit 7, so stage 12's composite
//! moves it into the light (as the instance imposters, `super::imposters`).
//!
//! # The vertex
//!
//! Position (model space, decompressed here: the compression constants are
//! the identity; `w` the node index ÷ 255), normal, and the `raw imposter
//! data` BRDF: diffuse (TEXCOORD1), ambient (2), specular and shininess (3),
//! the change colour tints of the diffuse and the specular (4, 5). The
//! game packs the BRDF into five UNORM byte dwords
//! ([`ObjectImposterPacking`]: M `0x1404E1450`, H2AMP A `0x1404DDF10`):
//! every colour as its square root (the vertex stage squares it back), the
//! shininess as `clamp(s / 100, 0.01, 1)` (the pixel stage multiplies it by
//! 100), the tints in the tag's `(a, r, g, b)` order. Here the bytes go up
//! as the floats UNORM reads them. H2AMP's packing is byte-reversed and its
//! DX11 shader reads every member as `float4` and swizzles it back.
//!
//! # Here
//!
//! - The model's alpha becomes each model instance's [`FadeRange`]
//!   ([`model_fade`]), the culled set's weight: 0 is not drawn. The model is
//!   drawn whole where it shows `[deviation, named]`: its stipple (mode 16
//!   at the object's own reference) needs a reference per object on
//!   materials its objects share. The imposter takes its own reference per
//!   view (one material each), so its half of the dissolve is the game's.
//! - Policy `never` is drawn as no imposter (the model through the band it
//!   would stipple out alone); LOD scale `S` and the throttle are 1 (as the
//!   instance imposters'); the distance is to the model instance's sphere
//!   (mesh bounds), not the object's. The frustum stands in for the
//!   visibility of the object.
//! - The object's pose is its bind pose (as the model's): every node is the
//!   object's transform, so skinned and rigid imposters draw alike.
//!
//! A still view holds one moment: nothing here reads time.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use blam_sim::geometry::geometry_sampling::object_struct;
use blam_sim::objects::object_lod_halo4::{EPSILON, Halo4ImposterPolicy, Halo4ModelLod, Halo4ModelLodFields, halo4_lod_distance, halo4_model_bounding_radius};
use blam_tags::{TagFieldData, TagFile};

use super::decorators::{h4_stencil_mode, share_slot_samplers, translated_pass};
use super::level_frame::{ALBEDO_TARGET, NORMAL_TARGET};
use super::materials::H4LevelGlobals;
use super::shaders::H4Shaders;
use blam_sim::tag_files::tag_fields::elements;
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::h4::lighting::h4_frame_value;
use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
use crate::app::model_preview::h4::materials::shaders::h4_explicit_path;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::node_rows;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_SELECT;
use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_STENCIL_REFERENCE;
use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_TAGS;
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::BoundingSphere;
use blam_sim::math::bounds::SphereTest;
use blam_sim::math::bounds::sphere_test;
use blam_sim::visibility::visibility_collection::DistanceFade;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetSet;
use blam_shade::interface::WgpuInterface;
use crate::core::source::TagSource;

/// The object imposter stage's entry.
pub const H4_OBJECT_IMPOSTER: EntryName = EntryName("halo4_object_imposter");

/// `render_imposter`'s place in `rasterizer_globals.explicit shaders`.
pub const OBJECT_IMPOSTER_EXPLICIT: usize = 116;

/// The pass every `render_imposter` technique draws on.
pub const OBJECT_IMPOSTER_PASS: &str = "object_imposter";

/// The stage's name in the frame.
pub const OBJECT_IMPOSTER_STAGE: &str = "object imposters";

/// `s_object_imposter_vertex` as uploaded for Halo 4: semantic, format,
/// offset. Its DX11 shader reads diffuse and ambient as `float3`.
pub const OBJECT_IMPOSTER_ATTRIBUTES: [(&str, VertexFormat, u32); 7] = [
    ("POSITION0", VertexFormat::Float32x4, 0),
    ("NORMAL0", VertexFormat::Float32x3, 16),
    ("TEXCOORD1", VertexFormat::Float32x3, 28),
    ("TEXCOORD2", VertexFormat::Float32x3, 40),
    ("TEXCOORD3", VertexFormat::Float32x4, 52),
    ("TEXCOORD4", VertexFormat::Float32x4, 68),
    ("TEXCOORD5", VertexFormat::Float32x4, 84),
];

/// Bytes of one Halo 4 [`ObjectImposterVertex`] record.
pub const OBJECT_IMPOSTER_STRIDE: u32 = 100;

/// `s_object_imposter_vertex` as uploaded for Halo 2 Anniversary
/// Multiplayer: its DX11 shader declares all five BRDF members `float4`
/// (and swizzles them, [`ObjectImposterPacking::Halo2Amp`]).
pub const H2AMP_OBJECT_IMPOSTER_ATTRIBUTES: [(&str, VertexFormat, u32); 7] = [
    ("POSITION0", VertexFormat::Float32x4, 0),
    ("NORMAL0", VertexFormat::Float32x3, 16),
    ("TEXCOORD1", VertexFormat::Float32x4, 28),
    ("TEXCOORD2", VertexFormat::Float32x4, 44),
    ("TEXCOORD3", VertexFormat::Float32x4, 60),
    ("TEXCOORD4", VertexFormat::Float32x4, 76),
    ("TEXCOORD5", VertexFormat::Float32x4, 92),
];

/// Bytes of one Halo 2 Anniversary Multiplayer record.
pub const H2AMP_OBJECT_IMPOSTER_STRIDE: u32 = 108;

/// How a game packs the `raw imposter data` BRDF into the vertex's five
/// `byte_vector4d_normalized` dwords (`R8G8B8A8_UNORM`, read as `float4`
/// of the bytes 0..3 ÷ 255). Each colour channel is `√max(0, c)` and every
/// byte `(int)(clamp(x, 0, 1) · 255 + 0.5)`; the shininess byte is
/// `clamp(shininess / 100, 0.01, 1)`, which the pixel stage multiplies by
/// 100 again.
/// - Halo 4 (`halo4_tag_test` M `0x1404E1450`; a flag picks byte 0 or byte
///   3 for the first value, and byte 0 is taken as the PC's `[inferred]`:
///   Halo 4's DX11 shader reads `.rgb` with no swizzle): diffuse and ambient
///   `(r, g, b, 0)`, specular `(r, g, b, shininess)`, the change colour
///   tints in the tag's `(a, r, g, b)` order.
/// - Halo 2 Anniversary Multiplayer (`halo2a_tag_test` A `0x1404DDF10`, one
///   order only: the first value in byte 3): diffuse and ambient `(0, b, g,
///   r)`, specular `(shininess, b, g, r)`, the tints `(b, g, r, a)`. Its
///   shader undoes it (`.abgr`; the specular `.agb`, so its green and blue
///   cross, as in the game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectImposterPacking {
    Halo4,
    Halo2Amp,
}

impl ObjectImposterPacking {
    /// The packing of `game`'s kit (Halo 4's for any but H2AMP).
    pub fn of(game: Option<crate::core::game::GameId>) -> Self {
        if game == Some(crate::core::game::GameId::Halo2Amp) { Self::Halo2Amp } else { Self::Halo4 }
    }

    fn attributes(self) -> &'static [(&'static str, VertexFormat, u32); 7] {
        match self {
            Self::Halo4 => &OBJECT_IMPOSTER_ATTRIBUTES,
            Self::Halo2Amp => &H2AMP_OBJECT_IMPOSTER_ATTRIBUTES,
        }
    }

    /// Bytes of one record.
    pub fn stride(self) -> u32 {
        match self {
            Self::Halo4 => OBJECT_IMPOSTER_STRIDE,
            Self::Halo2Amp => H2AMP_OBJECT_IMPOSTER_STRIDE,
        }
    }

    /// The five BRDF dwords of `v` as the shader reads them (bytes 0..3 ÷
    /// 255).
    pub fn brdf(self, v: &ObjectImposterVertex) -> [[f32; 4]; 5] {
        let rgb = |c: [f32; 3]| c.map(|x| unorm(root(x)));
        let shininess = unorm((v.shininess / 100.0).clamp(0.01, 1.0));
        let [d, a, s] = [rgb(v.diffuse), rgb(v.ambient), rgb(v.specular)];
        // The tints as the tag holds them: alpha first.
        let argb = |[r, g, b, alpha]: [f32; 4]| [alpha, r, g, b].map(|x| unorm(root(x)));
        let [cd, cs] = [argb(v.change_diffuse), argb(v.change_specular)];
        match self {
            Self::Halo4 => [[d[0], d[1], d[2], 0.0], [a[0], a[1], a[2], 0.0], [s[0], s[1], s[2], shininess], cd, cs],
            Self::Halo2Amp => {
                let reversed = |x: [f32; 4]| [x[3], x[2], x[1], x[0]];
                [[0.0, d[2], d[1], d[0]], [0.0, a[2], a[1], a[0]], [shininess, s[2], s[1], s[0]], reversed(cd), reversed(cs)]
            }
        }
    }
}

/// A `[0, 1]` value as the byte the game writes, read back as UNORM.
fn unorm(x: f32) -> f32 {
    (x.clamp(0.0, 1.0) * 255.0 + 0.5).floor() / 255.0
}

/// The object imposter vertex layout for Halo 4, at the translator's
/// locations; why not when a semantic has none.
#[cfg(test)]
pub fn object_imposter_layout() -> Result<VertexLayout, String> {
    object_imposter_layout_for(ObjectImposterPacking::Halo4)
}

/// The object imposter vertex layout for `packing`'s game.
pub fn object_imposter_layout_for(packing: ObjectImposterPacking) -> Result<VertexLayout, String> {
    let mut attributes = Vec::with_capacity(7);
    for &(semantic, format, offset) in packing.attributes() {
        let location = blam_shade::hlsl::wgpu_layout::attribute_location(semantic).ok_or_else(|| format!("the object imposter vertex's {semantic} is not in the translator's attribute table"))?;
        attributes.push(VertexAttribute { location, format, offset });
    }
    Ok(VertexLayout { stride: packing.stride(), attributes })
}

/// One object imposter vertex as the tag holds it (module doc).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ObjectImposterVertex {
    pub position: [f32; 3],
    pub node: u8,
    pub normal: [f32; 3],
    pub diffuse: [f32; 3],
    pub ambient: [f32; 3],
    pub specular: [f32; 3],
    pub shininess: f32,
    /// `(red, green, blue, alpha)` of `change color tint of diffuse`.
    pub change_diffuse: [f32; 4],
    pub change_specular: [f32; 4],
}

/// The square root the vertex stage squares back (module doc).
fn root(v: f32) -> f32 {
    v.max(0.0).sqrt()
}

/// `vertices` in `packing`'s records: position (`w` the node ÷ 255),
/// normal, then the BRDF ([`ObjectImposterPacking::brdf`]); Halo 4's
/// diffuse and ambient keep their first three.
pub fn object_imposter_vertices_for(vertices: &[ObjectImposterVertex], packing: ObjectImposterPacking) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vertices.len() * packing.stride() as usize);
    for v in vertices {
        let mut put = |x: f32| bytes.extend_from_slice(&x.to_le_bytes());
        let [x, y, z] = v.position;
        for value in [x, y, z, f32::from(v.node) / 255.0] {
            put(value);
        }
        v.normal.iter().for_each(|&c| put(c));
        for (slot, values) in packing.brdf(v).iter().enumerate() {
            let three = packing == ObjectImposterPacking::Halo4 && slot < 2;
            values[..if three { 3 } else { 4 }].iter().for_each(|&c| put(c));
        }
    }
    bytes
}

/// The mode 20 reference an imposter draws at for its alpha
/// (`rasterizer_stipple_set_fade_byte(255 − byte, 160, 1)`: `0xA0 | α >>
/// 4`, the byte `α × 255` truncated). A pixel is kept where the reference's
/// low nibble is at most its stipple value: a whole imposter (byte 255)
/// passes everywhere.
pub fn imposter_reference(alpha: f32) -> u32 {
    let byte = (alpha.clamp(0.0, 1.0) * 255.0) as u32;
    IMPOSTER_STENCIL_REFERENCE | ((255 - byte) >> 4)
}

/// The state the object imposters draw in: back faces culled, depth
/// tested and written, stencil mode 20 (the stipple; its write mask still
/// stamps bits 4–7 with 0xA, so bit 7 marks the composite as mode 9's
/// does), both targets written.
pub fn object_imposter_state() -> PassState {
    PassState {
        depth_write: true,
        cull: CullKey::BACK,
        stencil: h4_stencil_mode(20),
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8, wgpu::ColorWrites::ALL.bits() as u8, 0, 0],
        ..PassState::default()
    }
}

/// A model instance's fade (its alpha the model's of `compute_lod_and_alpha`
/// at the throttle's `object fade modifier` `s`, over the LOD distance of
/// the instance's sphere: `max(0, d − radius)` times the view's collection
/// LOD, [`DistanceFade::SphereLod`]): past the imposter render distance when
/// `imposter` (the imposter is drawn), else from begin to disappear; never
/// for policy `always` with an imposter.
pub fn model_fade(lod: &Halo4ModelLod, imposter: bool, s: f32) -> FadeRange {
    let swaps = imposter && lod.has_imposter && lod.policy != Halo4ImposterPolicy::Never;
    let linear = |begin: f32, disappear: f32| FadeRange { distance: Some(DistanceFade::SphereLod { begin, disappear }), ..FadeRange::default() };
    if swaps && lod.policy == Halo4ImposterPolicy::Always {
        // `d ≥ disappear` everywhere: the model is never drawn.
        return FadeRange { distance: Some(DistanceFade::Linear { begin: -1.0, disappear: 0.0 }), ..FadeRange::default() };
    }
    if swaps {
        // fade(dd, imposter render, 1, 2, s): end = D·s, w = min(end, 2) + ε,
        // 0 from end; past begin·s the model is 0 whatever the fade.
        let end = lod.imposter_render * s;
        let w = end.min(2.0) + EPSILON;
        let begin = lod.begin_fade * s;
        if begin < end {
            let cut = begin.max(0.0);
            return linear(cut.min(end - w).min(cut - 1e-3), cut);
        }
        return linear(end - w, end);
    }
    // fade(dd, disappear, (D − B)/D, D − B, s): end = D·s, w = min((D − B)·s, D − B) + ε.
    let end = lod.disappear * s;
    let band = lod.disappear - lod.begin_fade;
    let w = (band * s).min(band) + EPSILON;
    linear(end - w, end)
}

/// Whether the `impo`'s regions and permutations lie as the render
/// model's, with equal mesh indices (`model_postprocess_lod`): each list
/// holds per region its permutations' `(mesh index, mesh count)`.
pub fn impo_matches(render: &[Vec<(i64, i64)>], impo: &[Vec<(i64, i64)>]) -> bool {
    render.len() == impo.len() && render.iter().zip(impo).all(|(r, i)| r.len() == i.len() && r.iter().zip(i).all(|(a, b)| a.0 == b.0))
}

/// Each region's permutations' `(mesh index, mesh count)` of a geometry's
/// owner (`regions` of a `render_model` or an `impo`).
pub fn region_meshes(tag: &TagFile) -> Vec<Vec<(i64, i64)>> {
    elements(tag.root(), "regions")
        .into_iter()
        .map(|region| {
            elements(region, "permutations")
                .into_iter()
                .map(|p| (p.read_int_any("mesh index").map_or(-1, |v| v as i64), p.read_int_any("mesh count").map_or(0, |v| v as i64)))
                .collect()
        })
        .collect()
}

/// A `.model`'s LOD inputs: the distances, the radius from its render
/// model, the policy, its `imposter model` path.
#[derive(Debug, Clone, Default)]
pub struct H4ModelLodRead {
    pub fields: Halo4ModelLodFields,
    pub radius: f32,
    pub policy: Halo4ImposterPolicy,
    pub imposter: Option<String>,
}

/// `model`'s LOD inputs (`render` its render model, for the radius).
pub fn read_model_lod(model: &TagFile, render: Option<&TagFile>) -> H4ModelLodRead {
    let m = model.root();
    let real = |name: &str| m.read_real(name).unwrap_or(0.0);
    let fields = Halo4ModelLodFields {
        begin_fade: real("begin fade distance"),
        disappear: real("disappear distance"),
        shadow_fade: real("shadow fade distance"),
        imposter_render: real("imposter render distance"),
        instance_disappear: real("instance disappear distance"),
        midrange_detail: real("midrange detail disappear distance"),
        close_detail: real("close detail disappear distance"),
        tessellation_max: real("tessellation max draw distance"),
    };
    // By the option's name (the policy enum's `default` / `never` / `always`).
    let policy = match m.read_enum_option("imposter policy").as_deref() {
        Some("never") => Halo4ImposterPolicy::Never,
        Some("always") => Halo4ImposterPolicy::Always,
        _ => Halo4ImposterPolicy::Default,
    };
    let radius = render.map_or(0.0, |render| {
        let b = blam_tags::geometry::read_compression_bounds_at_path(&render.root(), "render geometry", 0);
        halo4_model_bounding_radius([b.px_min, b.px_max, b.py_min, b.py_max, b.pz_min, b.pz_max])
    });
    let imposter = m.read_tag_ref_with_group("imposter model").map(|(_, path)| path.trim().to_owned()).filter(|path| !path.is_empty());
    H4ModelLodRead { fields, radius, policy, imposter }
}

/// An `impo`'s geometry as the imposter draws it: one record list, and per
/// region per permutation the index span of its mesh's part 0 (`None`
/// where the permutation has no mesh).
#[derive(Debug, Clone)]
pub struct ImposterGeometry {
    pub vertices: Arc<[u8]>,
    pub indices: Arc<[u32]>,
    pub spans: Vec<Vec<Option<(u32, u32)>>>,
    pub bounds: Aabb,
    /// At most one node map: `vs_render_rigid_imposter`.
    pub rigid: bool,
    /// `brightness adjustment` + 1.
    pub brightness: f32,
}

fn color(element: &blam_tags::TagStruct<'_>, name: &str) -> [f32; 3] {
    match element.field(name).and_then(|f| f.value()) {
        Some(TagFieldData::RealRgbColor(c)) => [c.red, c.green, c.blue],
        _ => [0.0; 3],
    }
}

fn argb(element: &blam_tags::TagStruct<'_>, name: &str) -> [f32; 4] {
    match element.field(name).and_then(|f| f.value()) {
        Some(TagFieldData::RealArgbColor(c)) => [c.red, c.green, c.blue, c.alpha],
        _ => [0.0; 4],
    }
}

/// `impo`'s geometry (module doc): each mesh's vertices with its `raw
/// imposter data`, each permutation's mesh's part 0. Why not when no
/// permutation has a mesh with vertices and indices (the postprocess's
/// "all vertex or index buffers … are empty").
#[cfg(test)]
pub fn read_imposter_geometry(impo: &TagFile) -> Result<ImposterGeometry, String> {
    read_imposter_geometry_for(impo, ObjectImposterPacking::Halo4)
}

/// [`read_imposter_geometry`] in `packing`'s records.
pub fn read_imposter_geometry_for(impo: &TagFile, packing: ObjectImposterPacking) -> Result<ImposterGeometry, String> {
    let root = impo.root();
    let meshes = blam_tags::render_model::extract_render_geometry_meshes_at(&root, "geometry").map_err(|error| error.to_string())?;
    let raw = blam_sim::tag_files::tag_fields::elements_at(root, "geometry/per mesh temporary");
    let mut records: Vec<ObjectImposterVertex> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    // Per mesh: its part 0's span in `indices`.
    let mut mesh_spans: Vec<Option<(u32, u32)>> = Vec::with_capacity(meshes.len());
    let mut bounds = Aabb::EMPTY;
    for (index, mesh) in meshes.iter().enumerate() {
        let part = mesh.parts.first();
        let brdf = raw.get(index).map(|m| elements(*m, "raw imposter data")).unwrap_or_default();
        let (Some(part), false) = (part, mesh.vertices.is_empty()) else {
            mesh_spans.push(None);
            continue;
        };
        let base = records.len() as u32;
        for (v, vertex) in mesh.vertices.iter().enumerate() {
            let position = [vertex.position.x, vertex.position.y, vertex.position.z];
            bounds = bounds.union(Aabb { min: position, max: position });
            let mut record = ObjectImposterVertex { position, node: vertex.node_indices[0], normal: [vertex.normal.i, vertex.normal.j, vertex.normal.k], ..ObjectImposterVertex::default() };
            if let Some(b) = brdf.get(v) {
                record.diffuse = color(b, "diffuse");
                record.ambient = color(b, "ambient");
                record.specular = color(b, "specular");
                record.shininess = b.read_real("shininess").unwrap_or(0.0);
                record.change_diffuse = argb(b, "change color tint of diffuse");
                record.change_specular = argb(b, "change color tint of specular");
            }
            records.push(record);
        }
        let start = indices.len() as u32;
        let range = (part.index_start as usize).min(mesh.indices.len())..((part.index_start + part.index_count) as usize).min(mesh.indices.len());
        let count = mesh.vertices.len() as u32;
        for triangle in mesh.indices[range].as_chunks::<3>().0 {
            if triangle.iter().all(|&i| i < count) && triangle[0] != triangle[1] && triangle[1] != triangle[2] && triangle[0] != triangle[2] {
                indices.extend(triangle.iter().map(|&i| base + i));
            }
        }
        let added = indices.len() as u32 - start;
        mesh_spans.push((added > 0).then_some((start, added)));
    }
    let spans: Vec<Vec<Option<(u32, u32)>>> = region_meshes(impo)
        .into_iter()
        .map(|permutations| {
            permutations
                .into_iter()
                .map(|(mesh, count)| if count > 0 { usize::try_from(mesh).ok().and_then(|m| mesh_spans.get(m).copied().flatten()) } else { None })
                .collect()
        })
        .collect();
    if !spans.iter().flatten().any(Option::is_some) {
        return Err("all vertex or index buffers are empty".to_owned());
    }
    Ok(ImposterGeometry {
        vertices: Arc::from(object_imposter_vertices_for(&records, packing)),
        indices: Arc::from(indices),
        spans,
        bounds,
        rigid: elements(root, "node maps").len() <= 1,
        brightness: root.read_real("brightness adjustment").unwrap_or(0.0) + 1.0,
    })
}

/// One object's imposter material: the pass, its brightness, change
/// colours and node rule, the lighting of its object's draws, and its
/// stipple reference (set per view).
pub struct H4ObjectImposterMaterial {
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    brightness: f32,
    rigid: bool,
    change_colors: [[f32; 3]; 4],
    lighting: Arc<dyn H4LevelGlobals>,
    reference: Arc<AtomicU32>,
}

impl H4ObjectImposterMaterial {
    fn value(&self, name: &str, view: &View, instance: Option<&Instance>, count: usize) -> Option<MemberValue> {
        let floats = |v: [f32; 4]| Some(MemberValue::Value(Gen3Value::Floats(v)));
        match name {
            "vs_view_view_projection_matrix" => {
                let vp = view.view_projection();
                return Some(MemberValue::Matrix(std::array::from_fn(|i| vp[i / 4][i % 4])));
            }
            "vs_view_camera_position" | "ps_camera_position" => {
                let [x, y, z] = view.position;
                return floats([x, y, z, 0.0]);
            }
            "vs_view_camera_backward" => {
                let [x, y, z] = view.forward;
                return floats([-x, -y, -z, 0.0]);
            }
            "vs_mesh_position_compression_scale" => return floats([1.0, 1.0, 1.0, 0.0]),
            "vs_mesh_position_compression_offset" => return floats([0.0; 4]),
            "vs_model_skinning_matrices" => return Some(MemberValue::Value(Gen3Value::FloatArray(node_rows(count, &[], instance.map(|i| &i.transform))))),
            "vs_render_rigid_imposter" => return Some(MemberValue::Value(Gen3Value::Integer(i32::from(self.rigid)))),
            "ps_material_object_parameters" => return Some(MemberValue::Value(Gen3Value::FloatArray(self.change_colors.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect()))),
            name if name.contains("imposter_adjustment_constants") => return floats([self.brightness, 0.0, 0.0, 0.0]),
            _ => {}
        }
        self.lighting.global(name, view, instance).or_else(|| h4_frame_value(name)).map(MemberValue::Value)
    }
}

impl MaterialPasses for H4ObjectImposterMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == H4_OBJECT_IMPOSTER).then(|| self.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The level's textures where it has them (the shadow mask), white for
    /// the rest (`k_ps_texture_vmf_diffuse`, `k_ps_texture_cloud`).
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = entry;
        let instance = draw.scene.instances.get(draw.instance as usize);
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings.iter().map(|binding| self.lighting.texture(&binding.name, instance).unwrap_or_else(|| constant_texture(binding.kind, [255; 4]))).collect();
        share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let instance = draw.scene.instance_now(draw.instance);
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(value) = self.value(&member.name, draw.view, instance.as_deref(), member.count as usize) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        (entry == H4_OBJECT_IMPOSTER).then(|| self.reference.load(Ordering::Relaxed))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// Explicit 116's `technique` on its `object_imposter` pass, translated and
/// patched, on the object imposter layout in the imposter state; the
/// vertex stage's path (so a gate can name the file).
pub fn h4_object_imposter_pass(shaders: &mut H4Shaders, source: &TagSource, technique: &str) -> Result<(PassRef, Arc<WgpuInterface>, Vec<ShaderStage>, String), String> {
    let layout = object_imposter_layout_for(ObjectImposterPacking::of(source.game()))?;
    let reader = TagReader::new(source);
    let vertex_path = h4_explicit_path(&reader, OBJECT_IMPOSTER_EXPLICIT, ExplicitStage::Vertex)?;
    let pixel_path = h4_explicit_path(&reader, OBJECT_IMPOSTER_EXPLICIT, ExplicitStage::Pixel)?;
    let (stages, vertex, fragment, interface) =
        translated_pass(shaders, &vertex_path, &pixel_path, technique, (OBJECT_IMPOSTER_PASS, OBJECT_IMPOSTER_PASS), &[], &|_| 0, "halo4 object imposter")?;
    let pass = PassRef { vertex, fragment: Some(fragment), layout: layout.id(), interface: Some(interface.clone()), state: object_imposter_state() };
    Ok((pass, interface, stages, vertex_path))
}

/// One object with an imposter drawn.
#[derive(Debug, Clone)]
pub struct H4ObjectImposterEntry {
    /// `Halo3LevelObjects::objects` index.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub object: u32,
    /// The imposter's scene instance.
    pub scene: u32,
    /// The model's scene instances.
    #[allow(dead_code)]
    pub model_instances: Vec<u32>,
    /// The model's first instance's sphere (the LOD distance's).
    pub sphere: BoundingSphere,
    pub lod: Halo4ModelLod,
    /// The throttle's `object fade modifier` (`compute_lod_and_alpha`'s `s`).
    pub object_fade: f32,
    reference: Arc<AtomicU32>,
}

impl H4ObjectImposterEntry {
    /// The model's and the imposter's alpha from `view`: the LOD distance
    /// at the view's collection LOD (`collection_lod_scale`), the
    /// throttle's object fade modifier.
    pub fn alphas(&self, view: &View) -> (f32, f32) {
        let scale = blam_sim::visibility::visibility_collection::collection_lod_scale(view);
        self.lod.alphas(halo4_lod_distance(self.sphere.center, self.sphere.radius, view.position, scale), self.object_fade)
    }

    /// Its stipple reference now.
    #[cfg(test)]
    pub fn reference(&self) -> u32 {
        self.reference.load(Ordering::Relaxed)
    }
}

/// The level's object imposters, chosen per view.
#[derive(Debug, Clone, Default)]
pub struct H4ObjectImposters {
    pub entries: Vec<H4ObjectImposterEntry>,
}

impl H4ObjectImposters {
    /// The imposters `view` draws (imposter alpha above 0, in the frustum),
    /// each with its alpha; their references set for the frame.
    pub fn visible(&self, view: &View) -> Vec<(u32, f32)> {
        let frustum = view.frustum();
        let mut out = Vec::new();
        for entry in &self.entries {
            let (_, imposter) = entry.alphas(view);
            entry.reference.store(imposter_reference(imposter), Ordering::Relaxed);
            if imposter > 0.0 && sphere_test(&frustum, &entry.sphere) != SphereTest::Outside {
                out.push((entry.scene, imposter));
            }
        }
        out
    }

    /// `view`'s stage (into the albedo and the normal, depth tested), none
    /// when no imposter shows.
    pub fn stage(&self, view: &View) -> Option<StageDesc> {
        let visible = self.visible(view);
        (!visible.is_empty()).then(|| object_imposter_stage(view, visible.into_iter().map(|(i, _)| (i, 1.0)).collect()))
    }
}

/// The object imposter stage from `view` over `visible`.
pub fn object_imposter_stage(view: &View, visible: Vec<(u32, f32)>) -> StageDesc {
    StageDesc {
        name: OBJECT_IMPOSTER_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![ALBEDO_TARGET, NORMAL_TARGET], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: IMPOSTER_SELECT, pass: PassFilter::All },
        entry: H4_OBJECT_IMPOSTER,
        stencil_reference: IMPOSTER_STENCIL_REFERENCE,
        view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: visible, objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

/// What [`h4_object_imposters_layer`] made.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct H4ObjectImpostersBuilt {
    /// Objects whose model names an imposter, those drawn with one, and
    /// those whose imposter the postprocess cleared or did not load.
    pub named: usize,
    pub drawn: usize,
    pub cleared: usize,
    /// Model instances given the Halo 4 fade.
    pub faded: usize,
}

/// One object of the level as the layer reads it.
#[derive(Debug, Clone)]
pub struct H4ObjectToImpose {
    /// `Halo3LevelObjects::objects` index.
    pub object: u32,
    /// Its object definition (group name, path) and render model path.
    pub definition: Option<(String, String)>,
    pub render_model: String,
    /// Each render-model region's chosen permutation index (`None`: not
    /// drawn).
    pub permutations: Vec<Option<usize>>,
    pub change_colors: [[f32; 3]; 4],
    pub pick: PickId,
    /// Its probe (`InstanceLighting::Probe`).
    pub light: u32,
}

/// The four-character group of an object definition's group name.
pub fn object_group_tag(group: &str) -> Option<[u8; 4]> {
    Some(*match group {
        "scenery" => b"scen",
        "biped" => b"bipd",
        "vehicle" => b"vehi",
        "weapon" => b"weap",
        "equipment" => b"eqip",
        "crate" => b"bloc",
        "device_machine" => b"mach",
        "device_control" => b"ctrl",
        "device_terminal" => b"term",
        "device_dispenser" => b"dspn",
        "sound_scenery" => b"ssce",
        "effect_scenery" => b"efsc",
        "creature" => b"crea",
        "giant" => b"gint",
        "projectile" => b"proj",
        "spawner" => b"spnr",
        _ => return None,
    })
}

type MadePass = Result<(PassRef, Arc<WgpuInterface>, Arc<[ShaderStage]>), String>;

/// Every object of `objects` whose `.model` keeps its imposter after the
/// postprocess: an imposter instance (its own mesh and material, tagged as
/// the instance imposters, a RIG bit, so only its stage draws it), and the
/// Halo 4 fade on its model's instances (`model_instances` by pick). An
/// object whose imposter does not draw takes the no-imposter fade.
#[allow(clippy::too_many_arguments, reason = "the call takes each of these as the engine does")]
pub fn h4_object_imposters_layer(
    scene: &mut Scene,
    objects: &[H4ObjectToImpose],
    model_instances: &HashMap<PickId, Vec<u32>>,
    source: &TagSource,
    shaders: &mut H4Shaders,
    lighting: &Arc<dyn H4LevelGlobals>,
    object_fade: f32,
    notes: &mut Vec<String>,
) -> (H4ObjectImposters, H4ObjectImpostersBuilt) {
    let mut built = H4ObjectImpostersBuilt::default();
    let mut out = H4ObjectImposters::default();
    let reader = TagReader::new(source);
    let packing = ObjectImposterPacking::of(source.game());
    let layout = match object_imposter_layout_for(packing) {
        Ok(layout) => Some(layout),
        Err(why) => {
            notes.push(format!("object imposters left out: {why}"));
            None
        }
    };
    let mut pass: Option<MadePass> = None;
    // Per `.model`: its LOD and its imposter's geometry (or why none).
    let mut models: HashMap<String, (Halo4ModelLod, Option<Arc<ImposterGeometry>>)> = HashMap::new();
    for object in objects {
        let Some(instances) = model_instances.get(&object.pick).filter(|i| !i.is_empty()) else { continue };
        let Some((group, path)) = &object.definition else { continue };
        let Some(group_tag) = object_group_tag(group) else { continue };
        // `model` is the embedded object struct's (`scenery` → `object`), not
        // the root's: Halo 4's definitions nest it (`object_struct`, as
        // `halo3_level_objects` reads it).
        let Some(model_path) = reader
            .load(path, group, group_tag)
            .ok()
            .and_then(|tag| object_struct(tag.root(), 0).and_then(|object| object.read_tag_ref_with_group("model")).map(|(_, p)| p.trim().to_owned()))
            .filter(|p| !p.is_empty())
        else {
            continue;
        };
        let (lod, geometry) = models
            .entry(model_path.clone())
            .or_insert_with(|| {
                let Ok(model) = reader.load(&model_path, "model", *b"hlmt") else { return (Halo4ModelLod::postprocess(&Halo4ModelLodFields::default(), 0.0, false, Halo4ImposterPolicy::Default), None) };
                let render = reader.load(&object.render_model, "render_model", *b"mode").ok();
                let read = read_model_lod(&model, render.as_deref());
                let geometry = read.imposter.as_ref().and_then(|impo_path| {
                    let impo = reader.load(impo_path, "imposter_model", *b"impo").map_err(|e| notes.push(format!("{model_path}: imposter {impo_path}: {e}"))).ok()?;
                    let matches = render.as_ref().is_some_and(|render| impo_matches(&region_meshes(render), &region_meshes(&impo)));
                    if !matches {
                        notes.push(format!("{model_path}: imposter {impo_path} is out of step with its render model (cleared)"));
                        return None;
                    }
                    read_imposter_geometry_for(&impo, packing).map_err(|e| notes.push(format!("{model_path}: imposter {impo_path}: {e} (cleared)"))).ok().map(Arc::new)
                });
                (Halo4ModelLod::postprocess(&read.fields, read.radius, geometry.is_some(), read.policy), geometry)
            })
            .clone();
        let names_one = reader.load(&model_path, "model", *b"hlmt").ok().is_some_and(|m| m.root().read_tag_ref_with_group("imposter model").is_some_and(|(_, p)| !p.trim().is_empty()));
        built.named += usize::from(names_one);
        built.cleared += usize::from(names_one && geometry.is_none());
        // The imposter, when its geometry and pass are there.
        let mut drawn = false;
        if let (Some(geometry), Some(layout)) = (&geometry, &layout) {
            let made = pass.get_or_insert_with(|| h4_object_imposter_pass(shaders, source, "_default").map(|(pass, interface, stages, _)| (pass, interface, Arc::from(stages))));
            match made {
                Ok((pass, interface, stages)) => {
                    let parts: Vec<(u32, u32)> = geometry.spans.iter().zip(&object.permutations).filter_map(|(spans, chosen)| chosen.and_then(|c| spans.get(c).copied().flatten())).collect();
                    let first = scene.instances[instances[0] as usize].clone();
                    if !parts.is_empty() {
                        let reference = Arc::new(AtomicU32::new(IMPOSTER_STENCIL_REFERENCE));
                        let material = MaterialId(scene.materials.len() as u32);
                        scene.materials.push(MaterialEntry {
                            passes: Arc::new(H4ObjectImposterMaterial {
                                pass: pass.clone(),
                                interface: Arc::clone(interface),
                                stages: Arc::clone(stages),
                                brightness: geometry.brightness,
                                rigid: geometry.rigid,
                                change_colors: object.change_colors,
                                lighting: Arc::clone(lighting),
                                reference: reference.clone(),
                            }),
                        });
                        let mesh = MeshId(scene.meshes.len() as u32);
                        scene.meshes.push(MeshEntry {
                            desc: MeshDesc {
                                layout: layout.clone(),
                                vertices: Arc::clone(&geometry.vertices),
                                indices: Arc::clone(&geometry.indices),
                                parts: parts.into_iter().map(|(index_start, index_count)| MeshPart { index_start, index_count, material, kind: PartKind::Opaque, sort: None }).collect(),
                                streams: Vec::new(),
                                bounds: geometry.bounds,
                            },
                        });
                        let at = scene.instances.len() as u32;
                        scene.instances.push(Instance {
                            mesh,
                            transform: first.transform,
                            lighting: InstanceLighting::Probe(object.light),
                            cubemap: None,
                            fade: FadeRange::default(),
                            cluster: first.cluster,
                            tags: IMPOSTER_TAGS,
                            pick: object.pick,
                        });
                        let sphere = blam_render::render::render_visibility::instance_sphere(scene, instances[0]).unwrap_or(BoundingSphere { center: [0.0; 3], radius: 0.0 });
                        out.entries.push(H4ObjectImposterEntry { object: object.object, scene: at, model_instances: instances.clone(), sphere, lod, object_fade, reference });
                        drawn = true;
                        built.drawn += 1;
                    }
                }
                Err(why) => {
                    if !why.is_empty() {
                        notes.push(format!("object imposters (explicit {OBJECT_IMPOSTER_EXPLICIT}): {why}"));
                        why.clear();
                    }
                }
            }
        }
        for &i in instances {
            if blam_render::render::render_visibility::instance_sphere(scene, i).is_none() {
                continue;
            }
            if let Some(instance) = scene.instances.get_mut(i as usize) {
                instance.fade = model_fade(&lod, drawn, object_fade);
                built.faded += 1;
            }
        }
    }
    (out, built)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use blam_shade::hlsl::naga_check::naga_check;

    fn lod(imposter: bool, policy: Halo4ImposterPolicy) -> Halo4ModelLod {
        // R 0.5: begin 40, disappear 50, imposter render 12.5.
        Halo4ModelLod::postprocess(&Halo4ModelLodFields::default(), 0.5, imposter, policy)
    }

    /// A view at `eye` looking down +x.
    fn view_at(eye: [f32; 3]) -> View {
        blam_sim::camera::flying_camera::FlyingCamera { position: blam_tags::math::RealPoint3d { x: eye[0], y: eye[1], z: eye[2] }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 }.view([640, 360])
    }

    /// The records lie as the attributes say (position, node in `w`, then
    /// the BRDF bytes as UNORM reads them: square roots the vertex stage
    /// squares back, the shininess ÷ 100, the tints alpha first); the
    /// control: the tag's colour and shininess themselves are not what is
    /// stored.
    #[test]
    fn imposter_records_follow_the_vertex() {
        let v = ObjectImposterVertex {
            position: [1.0, 2.0, 3.0],
            node: 51,
            normal: [0.0, 0.0, 1.0],
            diffuse: [0.25, 0.04, 0.0],
            ambient: [0.01, 0.0, 0.0],
            specular: [0.09, 0.0, 0.0],
            shininess: 50.0,
            change_diffuse: [0.16, 0.0, 0.0, 1.0],
            change_specular: [0.0; 4],
        };
        let near = |a: f32, b: f32| (a - b).abs() < 1.0 / 255.0;
        for packing in [ObjectImposterPacking::Halo4, ObjectImposterPacking::Halo2Amp] {
            let bytes = object_imposter_vertices_for(&[v], packing);
            assert_eq!(bytes.len(), packing.stride() as usize);
            let f = |at: u32| f32::from_le_bytes(bytes[at as usize..at as usize + 4].try_into().unwrap());
            let at = |semantic: &str| packing.attributes().iter().find(|a| a.0 == semantic).unwrap().2;
            assert_eq!((f(0), f(4), f(8)), (1.0, 2.0, 3.0));
            assert!((f(12) * 255.0 - 51.0).abs() < 1e-3, "the node in w");
            assert_eq!(f(at("NORMAL0") + 8), 1.0);
            // Every value is a byte ÷ 255.
            for k in (at("TEXCOORD1")..packing.stride()).step_by(4) {
                assert!((f(k) * 255.0 - (f(k) * 255.0).round()).abs() < 1e-3, "{packing:?} +{k}: {}", f(k));
            }
            let d = at("TEXCOORD1");
            let s = at("TEXCOORD3");
            let c = at("TEXCOORD4");
            match packing {
                ObjectImposterPacking::Halo4 => {
                    assert!(near(f(d), 0.5) && near(f(d + 4), 0.2) && f(d + 8) == 0.0, "√diffuse (r, g, b)");
                    assert!(near(f(s), 0.3) && near(f(s + 12), 0.5), "√specular, shininess ÷ 100");
                    assert!(near(f(c), 1.0) && near(f(c + 4), 0.4), "tints alpha first");
                }
                ObjectImposterPacking::Halo2Amp => {
                    assert!(f(d) == 0.0 && near(f(d + 8), 0.2) && near(f(d + 12), 0.5), "√diffuse (0, b, g, r)");
                    assert!(near(f(s), 0.5) && near(f(s + 12), 0.3), "shininess ÷ 100, √specular reversed");
                    assert!(near(f(c + 12), 1.0) && near(f(c + 8), 0.4), "tints reversed: (b, g, r, a)");
                }
            }
            assert_ne!(f(d), 0.25, "the control: not stored as is");
            assert!(object_imposter_layout_for(packing).is_ok(), "every semantic has a location");
            for &(_, format, offset) in packing.attributes() {
                let size = if matches!(format, VertexFormat::Float32x3) { 12 } else { 16 };
                assert!(offset + size <= packing.stride(), "every attribute ends inside the record");
            }
        }
    }

    /// What each game's vertex stage makes of its own packing is the same
    /// lit material: Halo 4 squares `.rgb`, H2AMP squares `.abgr` (and
    /// `.agb` for the specular, whose green and blue cross as in the game)
    /// and reads the shininess from `.r`. The control: H2AMP's swizzle over
    /// Halo 4's records (the bug: the plasma grenade's imposter drew red)
    /// is not the material.
    #[test]
    fn h2amp_swizzle_undoes_its_packing() {
        let v = ObjectImposterVertex {
            diffuse: [0.36, 0.09, 0.01],
            ambient: [0.04, 0.16, 0.25],
            specular: [0.49, 0.0, 0.81],
            shininess: 64.0,
            change_diffuse: [0.25, 0.5, 0.0, 1.0],
            ..ObjectImposterVertex::default()
        };
        let sq = |x: f32| x * x;
        // Halo 4's DX11 stage over its record.
        let h4 = ObjectImposterPacking::Halo4.brdf(&v);
        let h4_diffuse = [sq(h4[0][0]), sq(h4[0][1]), sq(h4[0][2])];
        let h4_specular = [sq(h4[2][0]), sq(h4[2][1]), sq(h4[2][2])];
        let h4_change = h4[3].map(sq);
        // H2AMP's: `.abgr` (`.agb`, `.r`).
        let h2a_stage = |r: [[f32; 4]; 5]| {
            let abgr = |x: [f32; 4]| [x[3], x[2], x[1], x[0]].map(sq);
            let diffuse = abgr(r[0]);
            ([diffuse[0], diffuse[1], diffuse[2]], [sq(r[2][3]), sq(r[2][1]), sq(r[2][2])], r[2][0], abgr(r[3]))
        };
        let (diffuse, specular, shininess, change) = h2a_stage(ObjectImposterPacking::Halo2Amp.brdf(&v));
        let close = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
        assert!(close(&diffuse, &h4_diffuse), "{diffuse:?} vs {h4_diffuse:?}");
        assert!(close(&change, &h4_change), "{change:?} vs {h4_change:?}");
        assert!((shininess - h4[2][3]).abs() < 1e-6 && (shininess * 100.0 - 64.0).abs() < 0.5);
        // The specular's green and blue cross in H2AMP's stage.
        assert!(close(&specular, &[h4_specular[0], h4_specular[2], h4_specular[1]]), "{specular:?} vs {h4_specular:?}");
        assert!(h4_diffuse[0] > 0.35 && h4_diffuse[2] < 0.02, "the diffuse is the tag's (squared back)");
        // The control: H2AMP's stage over Halo 4's records (its old upload).
        let (wrong, ..) = h2a_stage(h4);
        assert!(!close(&wrong, &h4_diffuse), "{wrong:?}");
    }

    /// The reference keeps the complement of the model's stipple: whole at
    /// alpha 1 (nibble 0: passes over any pattern value), nothing kept but
    /// the top value at alpha 0's edge (nibble 15), bit 7 always stamped.
    #[test]
    fn imposter_references_complement_the_model() {
        assert_eq!(imposter_reference(1.0), 0xA0);
        assert_eq!(imposter_reference(0.0), 0xAF);
        assert_eq!(imposter_reference(0.5), 0xA0 | ((255 - 127) >> 4));
        let mode = h4_stencil_mode(20).state();
        assert_eq!((mode.read_mask, mode.write_mask), (0x0F, 0xF0));
        assert_eq!(object_imposter_state().stencil, h4_stencil_mode(20));
        assert_ne!(object_imposter_state().stencil, h4_stencil_mode(9), "the control: not the instance imposters' whole stamp");
    }

    /// The model instance's fade is the model alpha of `compute_lod_and_alpha`
    /// at every LOD distance (with an imposter drawn: gone past the imposter
    /// render distance; without: begin to disappear), under the throttle's
    /// object fade modifier (1 and the DLC throttle's 1.1), the LOD distance
    /// being the distance less the radius times the view's collection LOD
    /// (1.2/0.86 at this 1.2-radian view). The controls: the Halo 3 rule
    /// from the same distances disagrees with the imposter case, and the
    /// world distance alone (no LOD scale) puts the hand-over elsewhere.
    #[test]
    fn model_fades_follow_the_alphas() {
        let radius = 0.7;
        let view = view_at([10.0, 0.0, 0.0]);
        let scale = blam_sim::visibility::visibility_collection::collection_lod_scale(&view);
        assert!((scale - 1.2 / 0.86).abs() < 1e-4);
        let sphere_at = |dd: f32| BoundingSphere { center: [dd / scale + radius + 10.0, 0.0, 0.0], radius };
        for object_fade in [1.0, 1.1] {
            for (imposter, policy) in [(true, Halo4ImposterPolicy::Default), (false, Halo4ImposterPolicy::Default), (true, Halo4ImposterPolicy::Always)] {
                let l = lod(imposter, policy);
                let fade = model_fade(&l, true, object_fade);
                for k in 0..120 {
                    let dd = k as f32 * 0.5;
                    let want = l.alphas(dd, object_fade).0;
                    let got = fade.alpha(&view, &sphere_at(dd));
                    assert!((want - got).abs() < 2e-3, "{imposter} {policy:?} ×{object_fade} at {dd}: {want} vs {got}");
                }
            }
        }
        // An imposter that does not draw leaves the model to its far fade.
        let l = lod(true, Halo4ImposterPolicy::Default);
        assert_eq!(model_fade(&l, false, 1.0).alpha(&view, &sphere_at(20.0)), 1.0);
        let h3 = FadeRange::halo3_object(l.begin_fade, l.disappear);
        assert_ne!(h3.alpha(&view, &sphere_at(20.0)), model_fade(&l, true, 1.0).alpha(&view, &sphere_at(20.0)), "the control: the Halo 3 rule keeps the model");
        // The control: just short of the imposter distance in world units
        // the LOD distance is past it, so the model is gone.
        let world = BoundingSphere { center: [l.imposter_render - 0.1 + radius + 10.0, 0.0, 0.0], radius };
        assert_eq!(model_fade(&l, true, 1.0).alpha(&view, &world), 0.0, "the control: world distance alone would keep the model");
    }

    /// The selection draws an imposter past the imposter render distance,
    /// whole, none close (the model's) or past disappear, and a stippled one
    /// in the band; out of the frustum none (the control).
    #[test]
    fn the_selection_hands_over_in_the_band() {
        let l = lod(true, Halo4ImposterPolicy::Default);
        let sphere = BoundingSphere { center: [0.0; 3], radius: 0.5 };
        let entry = H4ObjectImposterEntry { object: 0, scene: 7, model_instances: vec![3], sphere, lod: l, object_fade: 1.0, reference: Arc::new(AtomicU32::new(0)) };
        let imposters = H4ObjectImposters { entries: vec![entry] };
        // `dd` is the LOD distance: the world distance less the radius times
        // the collection LOD of the 1.2-radian view.
        let scale = 1.2 / blam_sim::visibility::visibility_collection::COLLECTION_FOV_DIVISOR;
        let at = |dd: f32| view_at([-(dd / scale + 0.5), 0.0, 0.0]);
        assert!(imposters.visible(&at(5.0)).is_empty(), "near: the model");
        assert_eq!(imposters.visible(&at(20.0)), vec![(7, 1.0)]);
        assert_eq!(imposters.entries[0].reference(), 0xA0);
        let band = imposters.visible(&at(11.6));
        assert!(band.len() == 1 && band[0].1 > 0.0 && band[0].1 < 1.0, "{band:?}");
        assert!(imposters.entries[0].reference() > 0xA0 && imposters.entries[0].reference() < 0xAF);
        assert!(imposters.visible(&at(55.0)).is_empty(), "past disappear");
        let behind = view_at([20.0 / scale + 0.5, 0.0, 0.0]);
        assert!(imposters.visible(&behind).is_empty(), "the control: out of the frustum");
        assert!(imposters.stage(&at(20.0)).is_some_and(|s| s.name == OBJECT_IMPOSTER_STAGE && s.targets.color == vec![ALBEDO_TARGET, NORMAL_TARGET]));
    }

    /// The postprocess's layout check: equal regions, permutations and mesh
    /// indices; the controls: a permutation more, a mesh index apart.
    #[test]
    fn impo_layouts_match_by_mesh_index() {
        let render = vec![vec![(0, 1), (1, 1)], vec![(2, 1)]];
        assert!(impo_matches(&render, &[vec![(0, 1), (1, 1)], vec![(2, 1)]]));
        assert!(!impo_matches(&render, &[vec![(0, 1)], vec![(2, 1)]]));
        assert!(!impo_matches(&render, &[vec![(0, 1), (3, 1)], vec![(2, 1)]]));
        assert_eq!(object_group_tag("crate"), Some(*b"bloc"));
        assert_eq!(object_group_tag("scenario"), None);
    }

    /// With the Halo 4 kit: explicit 116 is `render_imposter`, its
    /// `_default` technique translates and validates on the
    /// `object_imposter` pass, reading the brightness constant; a technique
    /// it lacks is refused (the control). A kit imposter reads (vertices,
    /// a span per permutation, its own layout as its render model's).
    #[test]
    fn halo4_object_imposter_pass_and_geometry() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_object_imposter_pass_and_geometry: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        let (pass, interface, stages, path) = h4_object_imposter_pass(&mut shaders, &source, "_default").unwrap_or_else(|e| panic!("_default: {e}"));
        let members: Vec<&str> = interface.block.as_ref().map(|b| b.members.iter().map(|m| m.name.as_str()).collect()).unwrap_or_default();
        eprintln!("NOTE explicit {OBJECT_IMPOSTER_EXPLICIT}: {path}; members {members:?}; textures {:?}", interface.textures.iter().map(|t| t.name.as_str()).collect::<Vec<_>>());
        assert!(path.contains("render_imposter"), "explicit {OBJECT_IMPOSTER_EXPLICIT} is {path}");
        assert_eq!(pass.layout, object_imposter_layout().unwrap().id());
        assert!(members.iter().any(|m| m.contains("imposter_adjustment_constants")), "the brightness is read: {members:?}");
        for stage in &stages {
            let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Glsl { source, fragment } = &stage.source else { continue };
            let kind = if *fragment { blam_shade::hlsl::emit::Stage::Pixel } else { blam_shade::hlsl::emit::Stage::Vertex };
            if let Err(e) = naga_check(source, kind) {
                panic!("_default: {e}");
            }
        }
        assert!(h4_object_imposter_pass(&mut shaders, &source, "no_such_technique").is_err());
        let reader = TagReader::new(&source);
        let path = r"environments\shared\crates\cov\cov_antennae2\cov_antennae2";
        let Ok(impo) = reader.load(path, "imposter_model", *b"impo") else {
            eprintln!("halo4_object_imposter_pass_and_geometry: {path} not in this kit");
            return;
        };
        let geometry = read_imposter_geometry(&impo).expect("the antenna's imposter reads");
        let records = geometry.vertices.len() / OBJECT_IMPOSTER_STRIDE as usize;
        println!("{path}: {records} vertices, {} indices, spans {:?}, bounds {:?}", geometry.indices.len(), geometry.spans, geometry.bounds);
        assert!(records > 100 && geometry.indices.len() >= 3 && geometry.indices.len().is_multiple_of(3));
        assert!(geometry.indices.iter().all(|&i| (i as usize) < records));
        assert!(geometry.spans.iter().flatten().any(Option::is_some));
        // Decompressed: the bounds are the compression box's, not 0..1.
        assert!(geometry.bounds.max[2] - geometry.bounds.min[2] > 1.2, "{:?}", geometry.bounds);
    }
}

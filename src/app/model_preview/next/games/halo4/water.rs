//! Halo 4's water on the wgpu renderer (stage 14, [`H4Slot::PostLighting`];
//! package W1c, 1-h4-level.md §8): the still-surface minimum of §8.3.
//!
//! # What MCC does (`c_water_renderer::render_water` M `0x1408A0010`)
//!
//! The part list (`update_water_structure_part_list` M `0x1408A18B0`): per
//! visible cluster, its mesh's parts whose material is water
//! (`blam_sim::geometry::water_halo4`). The pre-water accumulation is
//! copied (`tex_ldr_buffer`, s12) and the depth bound (`tex_depth_buffer`,
//! s13); a compute pass (explicit 239) writes each visible triangle as 1–64
//! `s_water_render_vertex_out`s; the material's entry 2 (`MAKE_WATER_TECHNIQUE
//! (false, false)`: refractive, non-interactive, `water_dx11.fxh`) draws them
//! with `DrawInstancedIndirect`, its vertex stage reading the record by
//! `SV_VertexID` from a structured buffer (`vertexInputTriangles`), depth
//! tested read-only, RGB written, no blend (the refractive pixel returns
//! alpha 1); then the same draw with no pixel shader writes the depth, so
//! fog and transparents see the surface.
//!
//! # Here
//!
//! - **The buffer**: each part's triangles as the compute's untessellated
//!   output (`water_halo4::untessellated_vertices`: edge factor 0, the
//!   corners unchanged), a storage buffer the translated vertex stage reads
//!   by `gl_VertexIndex`, as MCC's by `SV_VertexID`. The mesh is a
//!   placeholder: indices `0..3T` (an indexed draw's vertex index is the
//!   index) over a one-float vertex the stage never reads.
//! - **Entry 2** of the material's `material_shader` by place, pass `water`
//!   (positional entries: 0 the stub, 1 the compute, 2/3 non-interactive,
//!   4/5 interactive; [`WATER_TECHNIQUE`]). `ripple` stays off.
//! - **Stages** ([`H4Water::stages`]): the HDR target copied to a frame
//!   target of its own ([`water_scene_copy_target`]); the colour draw over
//!   the read-only depth; the depth-only draw.
//! - **Constants** (§8.3): `k_ps_water_view_xform_inverse` takes `(2u − 1,
//!   2v − 1, stored depth, 1)` (the source's window position: its pixel row) to the
//!   world: on this renderer's turned picture the plain clip inverse (the
//!   screen fog's [`view_inverse`]; [`water_view_xform_inverse`]), laid out for the source's `mul(p, M)`
//!   (the fog's source transposes, this one does not); `k_ps_water_player_
//!   view_constant` (0, 0, 1, 1) (one view); `k_ripple_buffer_radius` 10;
//!   `ps_pixel_size`; the view's camera and matrix; the material's own values
//!   and per-draw functions (`H4Draw::Lit`); the level's exposure, lightmap
//!   constants and textures for the part's BSP ([`H4LevelGlobals`]).
//!
//! Deviations, named:
//! - **No tessellation**: every triangle at edge factor 0. Exact where the
//!   material's displacement is 0; otherwise the waves are coarser within
//!   `TESS_LEVEL_DISTANCE_DAMP` (40 wu), where MCC splits up to 64 ways.
//! - The compute's `FaceVisibilityTest` is not run: it only drops triangles
//!   outside the view, which clipping drops too.
//! - Cull: none. MCC culls with mode 2 above water and 3 below (the face
//!   toward the camera either way); a still surface shows the same.
//! - The `D2Array` bindings (`DECLARE_SAMPLER_2D_ARRAY`: `displacement_array`
//!   in the vertex stage, `wave_slope_array` in the pixel stage) read the
//!   material's bitmaps of type `array` as stored ([`water_array_bitmap`],
//!   [`BitmapSource`]: `rasterizer\water\wave_test7\*`, 16 layers). A
//!   binding the material names no bitmap for binds the black array, as the
//!   GL preview's binding rule does. Black is not flat: `restore_slope` is
//!   `slope − 0.5`, so a black slope array tilts every normal by (−0.5, −0.5)
//!   per layer (z11_valhalla's river: `slope_scalar` 2 made the shading
//!   normal's z 0, the reflection and fresnel off the horizon, and shifted the
//!   refraction a constant 6% of the screen, streaking the bottom edge).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use blam_sim::geometry::water_halo4::{Halo4BspWater, Halo4WaterPart, WATER_VERTEX_FLOATS};

use super::fog::view_inverse;
use super::level_frame::{BILINEAR_CLAMP, H4Slot};
use super::materials::{H4LevelGlobals, engine_sampler_groups, slot_states};
use super::shaders::H4Shaders;
use crate::app::model_preview::gen3::shaders::{Gen3Material};
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::h4::materials::resolve_h4_water_material;
use crate::app::model_preview::h4::materials::submit::{DrawnObject, H4Draw};
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::render::views::render_player_view::BitmapSource;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::camera_matrices;
use blam_render::render_methods::render_method_submit::material_texture;
use blam_render::render_methods::render_method_submit::sampler_groups;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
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
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_shade::hlsl::parse::TextureKind as ParseTextureKind;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
use crate::core::source::TagSource;

/// The colour draw's entry and the depth draw's.
pub const WATER_ENTRY: EntryName = EntryName("halo4_water");
pub const WATER_DEPTH_ENTRY: EntryName = EntryName("halo4_water_depth");

/// Entry 2: refractive, non-interactive (`render_water`'s `2 + 2·ripple`).
pub const WATER_TECHNIQUE: usize = 2;

/// The technique pass every water entry draws on.
pub const WATER_PASS: &str = "water";

/// `k_ripple_buffer_radius` (M id 0x860000: 10).
pub const RIPPLE_BUFFER_RADIUS: f32 = 10.0;

/// The pick kind of a water part (B-8's 3–6, the rig's 10–12, Halo 4's
/// light cones 13, sky 14, decorators 15).
pub const H4_WATER_PICK_KIND: u8 = 9;

/// The frame target the pre-water accumulation is copied into (`tex_ldr_
/// buffer`): the HDR target's format and size.
pub fn water_scene_copy_target() -> TargetDesc {
    TargetDesc { name: "water_scene_copy", format: wgpu::TextureFormat::Rgba16Float, size: None }
}

/// The placeholder vertex: one float the water stage never reads (it reads
/// the storage buffer by vertex index).
pub fn water_layout() -> VertexLayout {
    let location = blam_shade::hlsl::wgpu_layout::attribute_location("POSITION0").expect("a semantic of the fixed table");
    VertexLayout { stride: 4, attributes: vec![VertexAttribute { location, format: VertexFormat::Float32, offset: 0 }] }
}

/// `part`'s mesh on `material`: indices `0..3T`, the placeholder vertices,
/// the triangles' bounds.
pub fn water_mesh(part: &Halo4WaterPart, material: MaterialId) -> MeshDesc {
    let count = (part.triangles.len() * 3) as u32;
    let bounds = part.bounds().map_or(Aabb { min: [0.0; 3], max: [0.0; 3] }, |(min, max)| Aabb { min, max });
    MeshDesc {
        layout: water_layout(),
        vertices: Arc::from(vec![0u8; count.max(1) as usize * 4]),
        indices: Arc::from((0..count).collect::<Vec<u32>>()),
        parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Opaque, sort: None }],
        streams: Vec::new(),
        bounds,
    }
}

/// `part`'s storage buffer: the untessellated vertices, 64 bytes each.
pub fn water_vertex_bytes(part: &Halo4WaterPart) -> Vec<u8> {
    let records = part.vertex_records();
    let mut bytes = Vec::with_capacity(records.len() * WATER_VERTEX_FLOATS * 4);
    for value in records.iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// The colour draw's state: depth tested, not written; RGB written; opaque.
pub fn water_state() -> PassState {
    PassState { depth_write: false, cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4], ..PassState::default() }
}

/// The depth draw's state: depth tested and written, no colour.
pub fn water_depth_state() -> PassState {
    PassState { depth_write: true, cull: CullKey::NONE, write_mask: [0; 4], ..PassState::default() }
}

/// `k_ps_water_view_xform_inverse` for `view` (module doc): the screen
/// fog's matrix ([`view_inverse`], its rows in order) transposed, since the
/// water source reads it as `mul(p, M)` where the fog's reads `mul(p,
/// transpose(M))`. The DX11 shading (`water_dx11_shading.fxh`) builds
/// `position_ss = SV_Position.xy / size · 2 − 1` (and the refraction's from
/// its texcoord the same way), the window's pixel with no turn. Every stage
/// turns its clip y, so pixel row y holds clip `2y/h − 1` (B-2's convention,
/// `lights::wgpu_pixel_to_relative_world`): the plain inverse. The turned
/// one rebuilt each pixel's under-water point at its mirrored row.
pub fn water_view_xform_inverse(view: &View) -> Option<[f32; 16]> {
    let rows = view_inverse(&view.view_projection())?;
    Some(std::array::from_fn(|i| rows[(i % 4) * 4 + i / 4]))
}

/// The sampler groups of a water pass: the material's own by state
/// (`sampler_groups` of its resolve), the lightmaps' two, then the depth,
/// the scene copy, and one for the rest (the id past the lightmaps').
pub fn water_groups(mut groups: Vec<(String, u32)>) -> (Vec<(String, u32)>, u32) {
    let base = groups.iter().map(|(_, id)| id + 1).max().unwrap_or(0);
    groups.extend(engine_sampler_groups(base));
    (groups, base + 2)
}

fn group_of(groups: &[(String, u32)], extra: u32, name: &str) -> u32 {
    if let Some((_, id)) = groups.iter().find(|(known, _)| name.starts_with(known.as_str())) {
        return *id;
    }
    if name.contains("tex_depth_buffer") {
        extra
    } else if name.contains("tex_ldr_buffer") {
        extra + 1
    } else {
        extra + 2
    }
}

/// Entry [`WATER_TECHNIQUE`] of `shader` (a water `material_shader`) on
/// pass `water`, translated and linked: the colour pass, the depth pass
/// (its vertex stage alone), the interface and the stages.
pub fn h4_water_passes(shaders: &mut H4Shaders, shader: &str, material_groups: Vec<(String, u32)>) -> Result<(PassRef, PassRef, Arc<WgpuInterface>, Vec<ShaderStage>), String> {
    let (groups, extra) = water_groups(material_groups);
    let group = |name: &str| group_of(&groups, extra, name);
    let (stages, vertex, fragment, interface) = super::decorators::translated_material_pass_by(
        shaders,
        shader,
        shader,
        super::decorators::TechniqueRef::Place(WATER_TECHNIQUE),
        (WATER_PASS, WATER_PASS),
        &[],
        &group,
        "halo4 water",
    )?;
    if interface.buffers.is_empty() {
        return Err(format!("{shader}: the water vertex stage reads no structured buffer"));
    }
    let layout = water_layout().id();
    let colour = PassRef { vertex, fragment: Some(fragment), layout, interface: Some(interface.clone()), state: water_state() };
    let depth = PassRef { vertex, fragment: None, layout, interface: Some(interface.clone()), state: water_depth_state() };
    Ok((colour, depth, interface, stages))
}

/// One water part's material: the passes, its triangles, the resolved
/// material, the level's globals, the scene copy's place.
pub struct H4WaterMaterial {
    colour: PassRef,
    depth: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    gen3: Arc<Gen3Material>,
    vertices: StorageData,
    level: Option<Arc<dyn H4LevelGlobals>>,
    copy: Arc<AtomicU32>,
    /// The `D2Array` bindings' bitmaps by binding name ([`water_arrays`]).
    arrays: Arc<[(String, MaterialTexture)]>,
}

/// The bitmap the material binds at the texture-array sampler `binding`:
/// the baked texture whose parameter the binding names (`texture_uniform`'s
/// rule: `<parameter>Texture`, case aside).
pub fn water_array_bitmap<'a>(textures: &'a [blam_tags::material::BakedTexture], binding: &str) -> Option<&'a str> {
    textures
        .iter()
        .find(|texture| binding.eq_ignore_ascii_case(&format!("{}Texture", texture.parameter)))
        .map(|texture| texture.bitmap.as_str())
        .filter(|path| !path.is_empty())
}

/// Each `D2Array` binding of `interface` the material has a bitmap for, as
/// that bitmap's stored array ([`BitmapSource`]) with the material's sampler
/// for the binding.
fn water_arrays(gen3: &Gen3Material, interface: &WgpuInterface, source: &TagSource) -> Vec<(String, MaterialTexture)> {
    let Some(submit) = gen3.h4() else { return Vec::new() };
    interface
        .textures
        .iter()
        .filter(|binding| binding.kind == InterfaceTextureKind::D2Array)
        .filter_map(|binding| {
            let path = water_array_bitmap(submit.textures(), &binding.name)?;
            let sampler = gen3.textures.iter().any(|texture| texture.uniform == binding.name).then(|| material_texture(gen3, &binding.name, binding.kind, None).2);
            let bitmap = BitmapSource { source: source.clone(), path: path.to_owned(), image: 0, kind: InterfaceTextureKind::D2Array };
            Some((binding.name.clone(), bitmap.texture(sampler.unwrap_or_else(SamplerState::wrap))))
        })
        .collect()
}

impl H4WaterMaterial {
    fn value(&self, name: &str, draw: &DrawContext<'_>, drawn: &blam_sim::render_methods::render_method_types::Gen3Values) -> Option<MemberValue> {
        let view = draw.view;
        let floats = |v: [f32; 4]| Some(MemberValue::Value(Gen3Value::Floats(v)));
        match name {
            "vs_view_view_projection_matrix" => {
                let vp = view.view_projection();
                return Some(MemberValue::Matrix(std::array::from_fn(|i| vp[i / 4][i % 4])));
            }
            "vs_view_camera_to_world_matrix" | "ps_camera_to_world_matrix" => {
                let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
                let (_, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
                return Some(MemberValue::Matrix(camera_to_world));
            }
            "vs_view_camera_position" | "ps_camera_position" => {
                let [x, y, z] = view.position;
                return floats([x, y, z, 0.0]);
            }
            "k_ps_water_view_xform_inverse" => return water_view_xform_inverse(view).map(MemberValue::Matrix),
            "k_ps_water_player_view_constant" => return floats([0.0, 0.0, 1.0, 1.0]),
            "k_ripple_buffer_radius" => return floats([RIPPLE_BUFFER_RADIUS, 0.0, 0.0, 0.0]),
            "k_view_dependent_buffer_center_shifting" => return floats([0.0; 4]),
            "ps_pixel_size" => {
                let [w, h] = view.size.map(|side| side.max(1) as f32);
                return floats([1.0 / w, 1.0 / h, 0.0, 0.0]);
            }
            _ => {}
        }
        let instance = draw.scene.instances.get(draw.instance as usize);
        let global = self.level.as_ref().and_then(|level| level.global(name, view, instance));
        global.or_else(|| drawn.get(name).cloned()).or_else(|| self.gen3.values.get(name).cloned()).map(MemberValue::Value)
    }

    fn passes_entry(entry: EntryName) -> bool {
        entry == WATER_ENTRY || entry == WATER_DEPTH_ENTRY
    }
}

impl MaterialPasses for H4WaterMaterial {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        self.gen3.textures.iter().map(|texture| (texture.uniform.clone(), texture.lod_bias)).collect()
    }


    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        if entry == WATER_ENTRY {
            Some(self.colour.clone())
        } else if entry == WATER_DEPTH_ENTRY {
            Some(self.depth.clone())
        } else {
            None
        }
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The level's maps (lightmaps, shadow mask) first, then the scene copy,
    /// the depth, the material's own (black for an array binding it has no
    /// array for), each slot one state ([`slot_states`]).
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if !Self::passes_entry(entry) {
            return Vec::new();
        }
        let instance = draw.scene.instances.get(draw.instance as usize);
        let object = DrawnObject { values: None, time: draw.scene.constants.view.time, owner: 0 };
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let copy = TargetRef::Frame(self.copy.load(Ordering::Relaxed));
        let resolved: Vec<(MaterialTexture, bool)> = bindings
            .iter()
            .map(|binding| {
                let name = binding.name.as_str();
                if let Some(texture) = self.level.as_ref().and_then(|level| level.texture(name, instance)) {
                    return (texture, true);
                }
                if name.contains("tex_ldr_buffer") {
                    return (MaterialTexture::frame(copy, BILINEAR_CLAMP), true);
                }
                if let Some((_, array)) = self.arrays.iter().find(|(known, _)| known == name) {
                    return (array.clone(), true);
                }
                if name.contains("tex_depth_buffer") {
                    // The depth pass writes the depth target and has no pixel
                    // stage: the shared layout's binding takes a constant
                    // there (the executor refuses a stage sampling the depth
                    // it writes, and drops the draw).
                    if entry == WATER_DEPTH_ENTRY {
                        return (MaterialTexture { sampler: SamplerState::point_clamp(), ..constant_texture(binding.kind, [0; 4]) }, true);
                    }
                    return (MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()), true);
                }
                let frame = self.gen3.h4().and_then(|submit| submit.frame(name, &object));
                let real = self.gen3.textures.iter().any(|texture| texture.uniform == name);
                let fallback = binding.kind == InterfaceTextureKind::D2Array;
                let (key, source, sampler) = material_texture(&self.gen3, if fallback { "" } else { name }, binding.kind, frame);
                (MaterialTexture { key, sampler, source }, real && !fallback)
            })
            .collect();
        let slots: Vec<u32> = bindings.iter().map(|binding| binding.sampler_slot).collect();
        let owned: Vec<(SamplerState, bool)> = resolved.iter().map(|(texture, real)| (texture.sampler, *real)).collect();
        let states = slot_states(&slots, &owned);
        resolved.into_iter().zip(states).map(|((texture, _), sampler)| MaterialTexture { sampler, ..texture }).collect()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if !Self::passes_entry(entry) {
            return Vec::new();
        }
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let object = DrawnObject { values: None, time: draw.scene.constants.view.time, owner: 0 };
        let node = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let drawn = self.gen3.h4().map(|submit| submit.draw_values(H4Draw::Lit, &object, node)).unwrap_or_default();
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(value) = self.value(&member.name, draw, &drawn) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let _ = draw;
        if Self::passes_entry(entry) { vec![self.vertices.clone()] } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The level's water: the scene copy's frame target, set once the frame's
/// targets are laid out ([`Self::set_scene_copy`]).
#[derive(Debug, Default)]
pub struct H4Water {
    copy: Arc<AtomicU32>,
    /// The scene instances of the water parts.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub instances: Vec<u32>,
}

impl H4Water {
    /// The scene copy is frame target `index`.
    pub fn set_scene_copy(&self, index: u32) {
        self.copy.store(index, Ordering::Relaxed);
    }

    pub fn scene_copy(&self) -> TargetRef {
        TargetRef::Frame(self.copy.load(Ordering::Relaxed))
    }

    /// Stage 14's water, in order: the copy, the colour draw (depth read
    /// only, sampled), the depth draw. Over the frame's visible set (the
    /// parts carry their clusters).
    pub fn stages(&self) -> Vec<(H4Slot, StageDesc)> {
        let select = Select { tags: DrawableTags::WATER, pass: PassFilter::All };
        let copy = StageDesc {
            name: "halo4 water scene copy",
            kind: StageKind::Copy { from: TargetRef::Hdr.index(), to: self.scene_copy().index() },
            ..StageDesc::default()
        };
        let colour = StageDesc {
            name: "halo4 water",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            select,
            entry: WATER_ENTRY,
            depth_read_only: true,
            ..StageDesc::default()
        };
        let depth = StageDesc {
            name: "halo4 water depth",
            kind: StageKind::Draw,
            targets: TargetSet { color: Vec::new(), depth: Some(TargetRef::Depth), inputs: Vec::new() },
            select,
            entry: WATER_DEPTH_ENTRY,
            ..StageDesc::default()
        };
        vec![(H4Slot::PostLighting, copy), (H4Slot::PostLighting, colour), (H4Slot::PostLighting, depth)]
    }
}

/// A water material resolved and its passes built.
type ResolvedWater = (Arc<Gen3Material>, PassRef, PassRef, Arc<WgpuInterface>, Arc<[ShaderStage]>, Arc<[(String, MaterialTexture)]>);

/// The sampler names `interface` binds, each with the shape the material
/// bake reads its bitmap in (`baked_texture`'s `wanted`).
pub(crate) fn water_wanted(interface: &WgpuInterface) -> Vec<(String, ParseTextureKind)> {
    interface
        .textures
        .iter()
        .map(|binding| {
            let kind = match binding.kind {
                InterfaceTextureKind::D2 => ParseTextureKind::Flat,
                InterfaceTextureKind::D2Array => ParseTextureKind::FlatArray,
                InterfaceTextureKind::Cube => ParseTextureKind::Cube,
                InterfaceTextureKind::D3 => ParseTextureKind::Volume,
            };
            (binding.name.clone(), kind)
        })
        .collect()
}

/// The water `material` at `path` baked, with its passes. Water's
/// techniques go unnamed with one pass `water`, so the GL preview's resolve
/// (`resolve_h4_material`) finds no pass it draws and leaves water out: the
/// water pass is translated first for the samplers it names, the material
/// baked for those (`resolve_h4_water_material`, entry 2's phases), then
/// the pass again in the material's sampler groups.
fn resolve_water(reader: &TagReader, source: &TagSource, caches: &mut crate::app::model_preview::materials::ResolveCaches, shaders: &mut H4Shaders, path: &str) -> Result<ResolvedWater, String> {
    let tag = reader.load(path, "material", *b"mat ").map_err(|e| format!("{path}: {e}"))?;
    let shader = blam_tags::material::Material::from_tag(&tag).shader;
    let (_, _, named, _) = h4_water_passes(shaders, &shader, Vec::new()).map_err(|e| format!("{path}: {e}"))?;
    let gen3 = Arc::new(resolve_h4_water_material(reader, &tag, caches, water_wanted(&named)).map_err(|e| format!("{path}: Halo 4 water material not baked: {e}"))?);
    let (colour, depth, interface, stages) = h4_water_passes(shaders, &shader, sampler_groups(&gen3)).map_err(|e| format!("{path}: {e}"))?;
    let arrays = Arc::from(water_arrays(&gen3, &interface, source));
    Ok((gen3, colour, depth, interface, Arc::from(stages), arrays))
}

/// What [`h4_water_layer`] made.
#[derive(Debug, Clone, Default)]
pub struct H4WaterBuilt {
    /// Parts placed, their triangles, parts left out (material unresolved,
    /// no triangles, or a pass that did not build).
    pub parts: usize,
    pub triangles: usize,
    pub left_out: usize,
    pub notes: Vec<String>,
}

/// Every BSP's water parts into `scene` (module doc): one material, mesh
/// and instance a part (`WATER`, its cluster, lit per pixel by its BSP so
/// the level's globals find its lightmap). `material_path` names a BSP's
/// material tag by index.
pub fn h4_water_layer(
    scene: &mut Scene,
    water: &[Halo4BspWater],
    material_path: &dyn Fn(u8, u16) -> Option<String>,
    source: &TagSource,
    shaders: &mut H4Shaders,
    level: Option<&Arc<dyn H4LevelGlobals>>,
) -> (H4Water, H4WaterBuilt) {
    let reader = TagReader::new(source);
    let mut caches = crate::app::model_preview::materials::resolve_caches(source);
    let made = H4Water::default();
    let mut built = H4WaterBuilt::default();
    let mut instances = Vec::new();
    let mut resolved: Vec<((u8, u16), Option<ResolvedWater>)> = Vec::new();
    for bsp in water {
        for part in &bsp.parts {
            if part.triangles.is_empty() {
                built.left_out += 1;
                continue;
            }
            let key = (bsp.bsp, part.material);
            let known = resolved.iter().find(|(k, _)| *k == key).map(|(_, r)| r.clone());
            let entry = match known {
                Some(entry) => entry,
                None => {
                    let entry = match material_path(bsp.bsp, part.material).ok_or_else(|| "no such BSP material".to_owned()).and_then(|path| resolve_water(&reader, source, &mut caches, shaders, &path)) {
                        Ok(found) => Some(found),
                        Err(why) => {
                            built.notes.push(format!("water: {why}"));
                            None
                        }
                    };
                    resolved.push((key, entry.clone()));
                    entry
                }
            };
            let Some((gen3, colour, depth, interface, stages, arrays)) = entry else {
                built.left_out += 1;
                continue;
            };
            let material = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry {
                passes: Arc::new(H4WaterMaterial {
                    colour,
                    depth,
                    interface,
                    stages,
                    gen3,
                    vertices: StorageData::new(Arc::from(water_vertex_bytes(part))),
                    level: level.cloned(),
                    copy: Arc::clone(&made.copy),
                    arrays,
                }),
            });
            let desc = water_mesh(part, material);
            scene.bounds = scene.bounds.union(desc.bounds);
            let mesh = MeshId(scene.meshes.len() as u32);
            scene.meshes.push(MeshEntry { desc });
            let index = scene.instances.len() as u32;
            scene.instances.push(Instance {
                mesh,
                transform: IDENTITY_TRANSFORM,
                lighting: InstanceLighting::PerPixel { bsp: bsp.bsp },
                cubemap: None,
                fade: FadeRange::default(),
                cluster: part.cluster.map(|c| (bsp.bsp, c)),
                tags: DrawableTags::WATER,
                pick: PickId::new(H4_WATER_PICK_KIND, built.parts as u32),
            });
            instances.push(index);
            built.parts += 1;
            built.triangles += part.triangles.len();
        }
    }
    (H4Water { instances, ..made }, built)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::geometry::water_halo4::Halo4WaterCorner;

    fn corner(p: [f32; 3]) -> Halo4WaterCorner {
        Halo4WaterCorner { position: p, ..Halo4WaterCorner::default() }
    }

    /// The colour draw tests depth without writing it and writes RGB alone;
    /// the depth draw writes depth and no colour (the control: the two
    /// differ in both).
    #[test]
    fn the_colour_and_depth_draws_keep_mccs_state() {
        let (colour, depth) = (water_state(), water_depth_state());
        assert!(!colour.depth_write && depth.depth_write);
        assert_eq!(colour.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_eq!(depth.write_mask, [0; 4]);
        assert_eq!(colour.cull, CullKey::NONE);
        assert_ne!(colour, depth);
    }

    /// A part becomes indices `0..3T` over placeholder vertices, its bounds
    /// the triangles', its storage 64 bytes a vertex; an empty part draws
    /// nothing (the control).
    #[test]
    fn a_part_draws_by_vertex_index() {
        let part = Halo4WaterPart { triangles: vec![[corner([0.0; 3]), corner([1.0, 0.0, 0.0]), corner([0.0, 2.0, -1.0])]; 2], ..Halo4WaterPart::default() };
        let mesh = water_mesh(&part, MaterialId(3));
        assert_eq!(&mesh.indices[..], &[0, 1, 2, 3, 4, 5]);
        assert_eq!(mesh.vertices.len(), 24);
        assert_eq!(mesh.parts[0].index_count, 6);
        assert_eq!((mesh.bounds.min, mesh.bounds.max), ([0.0, 0.0, -1.0], [1.0, 2.0, 0.0]));
        let bytes = water_vertex_bytes(&part);
        assert_eq!(bytes.len(), 6 * 64);
        assert_eq!(f32::from_le_bytes(bytes[64..68].try_into().unwrap()), 1.0, "vertex 1's x");
        let empty = water_mesh(&Halo4WaterPart::default(), MaterialId(0));
        assert_eq!(empty.parts[0].index_count, 0);
    }

    /// The stages: the copy into the scene copy's target, then the colour
    /// draw on the read-only depth, then the depth draw, all at stage 14;
    /// the copy follows `set_scene_copy` (the control: before it, target 0).
    #[test]
    fn the_stages_copy_then_draw_then_lay_depth() {
        let water = H4Water::default();
        let before = water.stages();
        assert!(matches!(before[0].1.kind, StageKind::Copy { to, .. } if to == TargetRef::Frame(0).index()));
        water.set_scene_copy(11);
        let stages = water.stages();
        assert!(stages.iter().all(|(slot, _)| *slot == H4Slot::PostLighting));
        assert!(matches!(stages[0].1.kind, StageKind::Copy { from: 0, to } if to == TargetRef::Frame(11).index()));
        assert!(stages[1].1.depth_read_only && stages[1].1.targets.color == [TargetRef::Hdr]);
        assert!(!stages[2].1.depth_read_only && stages[2].1.targets.color.is_empty() && stages[2].1.targets.depth == Some(TargetRef::Depth));
        assert_eq!((stages[1].1.entry, stages[2].1.entry), (WATER_ENTRY, WATER_DEPTH_ENTRY));
    }

    /// `k_ps_water_view_xform_inverse` is the fog's inverse transposed: read
    /// as the source reads it (`mul(p, M)`: column j of the array is output
    /// j), a point's `position_ss · 2 − 1` (its pixel row's, which holds
    /// clip `2y/h − 1`: the clip as it is) and depth come back to its world
    /// position. The controls: the fog's own layout read the same way does
    /// not, and the turned matrix rebuilds the point mirrored about the
    /// view's axis.
    #[test]
    fn the_water_inverse_rebuilds_the_world() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera { position: blam_tags::math::RealPoint3d { x: 1.0, y: -2.0, z: 3.0 }, yaw: 0.4, pitch: -0.2, fov_y: 1.1, speed: 1.0 }.view([640, 360]);
        let world = [1.0 + 10.0 * 0.4f32.cos(), -2.0 + 10.0 * 0.4f32.sin(), 1.5];
        let vp = view.view_projection();
        let clip: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| vp[c][r] * if c < 3 { world[c] } else { 1.0 }).sum());
        let ndc = [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]];
        // The source's position_ss·2 − 1 on the turned picture is (x, y).
        let p = [ndc[0], ndc[1], ndc[2], 1.0];
        let read = |m: &[f32; 16]| -> [f32; 3] {
            let out: [f32; 4] = std::array::from_fn(|j| (0..4).map(|i| p[i] * m[i * 4 + j]).sum());
            [out[0] / out[3], out[1] / out[3], out[2] / out[3]]
        };
        let water = water_view_xform_inverse(&view).expect("invertible");
        let back = read(&water);
        assert!((0..3).all(|k| (back[k] - world[k]).abs() < 1e-2), "{back:?} vs {world:?}");
        let fog = view_inverse(&vp).expect("invertible");
        let wrong = read(&fog);
        assert!((0..3).any(|k| (wrong[k] - world[k]).abs() > 1e-1), "the fog's layout read as mul(p, M) should not rebuild the point");
        let turned = super::super::fog::view_transform_inverse(&vp).expect("invertible");
        let turned: [f32; 16] = std::array::from_fn(|i| turned[(i % 4) * 4 + i / 4]);
        let mirrored = read(&turned);
        let ndc_y = |q: [f32; 3]| {
            let c = view.clip(q);
            c[1] / c[3]
        };
        assert!(ndc_y(world).abs() > 0.05 && ndc_y(mirrored).signum() != ndc_y(world).signum(), "the turned control rebuilds the point across the axis: {mirrored:?}");
    }

    /// With `BLAM_TEST_H4EK`: the kit's `materials\water\water` shader
    /// translates entry 2 on pass `water`: the vertex stage reads one storage
    /// buffer and no vertex attribute, both stages validate in naga. The
    /// control: entry 1 (the compute) has no vertex stage on that pass.
    #[test]
    fn halo4_water_entry_two_validates_in_naga() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_water_entry_two_validates_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        for path in ["shaders\\material_shaders\\materials\\water\\water", "shaders\\material_shaders\\materials\\water\\water_lighting"] {
            let program = shaders.program(path).unwrap_or_else(|e| panic!("{path}: {e}"));
            let names: Vec<Vec<&str>> = program.techniques.iter().map(|t| t.passes.iter().map(|(n, _)| &**n).collect()).collect();
            eprintln!("NOTE {path}: {} techniques, passes {names:?}", program.techniques.len());
            let (_, depth, interface, stages) = h4_water_passes(&mut shaders, path, Vec::new()).unwrap_or_else(|e| panic!("{path}: {e}"));
            eprintln!("NOTE {path}: {} buffers, {} attributes, {} textures, block {} bytes", interface.buffers.len(), interface.attributes.len(), interface.textures.len(), interface.block.as_ref().map_or(0, |b| b.size));
            assert_eq!(interface.buffers.len(), 1, "vertexInputTriangles");
            assert!(interface.attributes.is_empty(), "the stage reads no vertex: {:?}", interface.attributes);
            assert!(depth.fragment.is_none());
            for stage in &stages {
                let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Glsl { source, fragment } = &stage.source else { continue };
                let kind = if *fragment { blam_shade::hlsl::emit::Stage::Pixel } else { blam_shade::hlsl::emit::Stage::Vertex };
                naga_check(source, kind).unwrap_or_else(|e| panic!("{path}: {e}"));
            }
            let compute = super::super::decorators::translated_pass_by(&mut shaders, path, path, super::super::decorators::TechniqueRef::Place(1), (WATER_PASS, WATER_PASS), &[], &|_: &str| 0u32, "control");
            assert!(compute.is_err(), "entry 1 is the compute pass, no vertex stage");
        }
    }

    fn baked(parameter: &str, bitmap: &str) -> blam_tags::material::BakedTexture {
        blam_tags::material::BakedTexture {
            parameter: parameter.to_owned(),
            bitmap: bitmap.to_owned(),
            sampler: 0,
            vertex: false,
            extern_mode: 0,
            address_u: 0,
            address_v: 0,
            filter: 0,
            mip_bias_mode: 0,
            frame_index_function: None,
            min_mip: -1,
            max_mip: -1,
            phase_mask: 0,
        }
    }

    /// A texture-array binding finds the bitmap of the parameter it names
    /// (`<parameter>Texture`, case aside); the controls: the material's
    /// stale `slope_array` does not answer `wave_slope_arrayTexture`, and a
    /// binding no parameter names finds nothing (the black array).
    #[test]
    fn an_array_binding_finds_its_parameters_bitmap() {
        let textures = [baked("slope_array", "stale"), baked("wave_slope_array", "rasterizer\\water\\wave_test7\\wave_test7_slope_water"), baked("displacement_array", "rasterizer\\water\\wave_test7\\wave_test7_displ_water")];
        assert_eq!(water_array_bitmap(&textures, "wave_slope_arrayTexture"), Some("rasterizer\\water\\wave_test7\\wave_test7_slope_water"));
        assert_eq!(water_array_bitmap(&textures, "Displacement_ArrayTexture"), Some("rasterizer\\water\\wave_test7\\wave_test7_displ_water"));
        assert_eq!(water_array_bitmap(&textures, "foam_arrayTexture"), None);
        assert_eq!(water_array_bitmap(&[baked("wave_slope_array", "")], "wave_slope_arrayTexture"), None, "no bitmap set");
    }

    /// With `BLAM_TEST_H4EK`: z11_valhalla's river (`valhalla_water_river`,
    /// `materials\water\water`) binds its slope and displacement arrays as
    /// the bitmaps' stored 16-layer arrays, and every array binding of the
    /// pass is filled. The control: the black array the binding fell back to
    /// before is one layer of 0, which `restore_slope` (`slope − 0.5`) reads
    /// as a (−0.5, −0.5) tilt, not flat.
    #[test]
    fn valhallas_river_binds_its_wave_arrays() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_render::cache::texture_cache::OwnedTexture;
        use blam_render::rasterizer::TextureKind;
        let Some(source) = kit_source(crate::core::game::GameId::Halo4) else {
            eprintln!("valhallas_river_binds_its_wave_arrays: kit skipped (no Halo 4 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let mut caches = crate::app::model_preview::materials::resolve_caches(&source);
        let mut shaders = H4Shaders::new(&source);
        let (_, _, _, interface, _, arrays) = resolve_water(&reader, &source, &mut caches, &mut shaders, "levels\\multi\\z11_valhalla\\materials\\valhalla_water_river").expect("the river resolves");
        let wanted: Vec<&str> = interface.textures.iter().filter(|b| b.kind == InterfaceTextureKind::D2Array).map(|b| b.name.as_str()).collect();
        println!("array bindings {wanted:?}, bound {:?}", arrays.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>());
        assert!(wanted.iter().any(|n| n.starts_with("wave_slope_array")) && wanted.iter().any(|n| n.starts_with("displacement_array")));
        assert_eq!(arrays.len(), wanted.len(), "every array binding has its bitmap");
        for (name, texture) in arrays.iter() {
            let loaded = texture.source.load().unwrap_or_else(|e| panic!("{name}: {e}"));
            let OwnedTexture::Bitmap { kind, .. } = loaded else { panic!("{name}: not the stored bitmap") };
            assert_eq!(kind, TextureKind::D2Array(16), "{name}");
        }
        let black = constant_texture(InterfaceTextureKind::D2Array, [0, 0, 0, 255]).source.load().expect("the black array");
        let OwnedTexture::Raw { kind, bytes, .. } = black else { panic!("a raw constant") };
        assert_eq!(kind, TextureKind::D2Array(1));
        let restored = [bytes[0] as f32 / 255.0 - 0.5, bytes[1] as f32 / 255.0 - 0.5];
        assert_eq!(restored, [-0.5, -0.5], "the control: black restores to a tilt");
    }

    /// With `BLAM_TEST_H4EK`: `z11_valhalla` and `ca_gore_valley` place their
    /// water (parts and triangles counted, every material built, each part
    /// an instance tagged `WATER` with its cluster); `ca_warhouse`, which has
    /// none, places nothing (the control).
    #[test]
    fn kit_water_places_its_parts() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_sim::geometry::water_halo4::halo4_water_load;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let Some(source) = kit_source(crate::core::game::GameId::Halo4) else {
            eprintln!("kit_water_places_its_parts: kit skipped (no Halo 4 kit)");
            return;
        };
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut placed = Vec::new();
        for scenario in ["levels\\multi\\z11_valhalla\\z11_valhalla", "levels\\multi\\ca_gore_valley\\ca_gore_valley", "levels\\multi\\ca_warhouse\\ca_warhouse"] {
            let provider = crate::core::source::store::loose_tags(&tags, blam_tags::game::GameId::Halo4, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
            let mut warnings = Vec::new();
            let water = halo4_water_load(&provider, &level, &mut warnings);
            let path = |bsp: u8, material: u16| level.bsps.iter().find(|b| b.index == bsp).and_then(|b| b.structure.materials.get(usize::from(material))).map(|m| m.path.clone());
            let mut scene = Scene::default();
            let mut shaders = H4Shaders::new(&source);
            let (made, built) = h4_water_layer(&mut scene, &water, &path, &source, &mut shaders, None);
            let skipped: usize = water.iter().map(|b| b.skipped).sum();
            println!("{scenario}: {} BSPs with water, {built:?}, {skipped} skipped; warnings {:?}", water.len(), warnings.iter().take(6).collect::<Vec<_>>());
            assert_eq!(made.instances.len(), built.parts);
            for &i in &made.instances {
                let instance = &scene.instances[i as usize];
                assert!(instance.tags.intersects(DrawableTags::WATER) && instance.cluster.is_some());
            }
            placed.push(built);
        }
        assert!(placed[0].parts > 0 && placed[0].triangles > 0 && placed[0].left_out == 0, "z11_valhalla's river: {:?}", placed[0]);
        assert!(placed[1].parts > 0, "ca_gore_valley's water: {:?}", placed[1]);
        assert_eq!(placed[2].parts, 0, "the control: ca_warhouse has no water");
    }
}

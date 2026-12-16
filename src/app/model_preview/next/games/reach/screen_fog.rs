//! Reach's screen fog on the wgpu renderer (digest section 2, stage 12;
//! 1-reach-level.md section 5.3): explicit shader 128
//! (`shaders\explicit\screen_atm_fog`), translated from the kit's HLSL.
//!
//! - **The fog table** (`atmosphere_fog_table`, the `albedo` entry): a 256²
//!   quad into the fog table target, its own vertex stage (corners from
//!   `SV_VertexID`, `generate_quad_point_2d`'s DX11 order 0 (0,0), 1 (1,0),
//!   2 (0,1), 3 (1,1)), each texel `compute_scattering_core` at a view
//!   height and distance.
//! - **The strip** (`screen_atm_fog_strip`, the `default` entry; with the
//!   fog light, `static_sh`): per pixel the scene point from the depth
//!   buffer through `k_ps_view_xform_inverse`, the fog from the table, out
//!   `(inscatter · scale · exposure, extinction)`, blended `dst · src.a +
//!   src` (the only blend under which that output is the fogged colour:
//!   `pixel · extinction + inscatter`, as `sample_and_apply_fog_with_desaturation`
//!   writes it for the other entries). The game's vertex stage draws 8×8
//!   quads by instance at the depth where the fog starts to count (an early
//!   out for near pixels); here one full-screen quad at the eye's side of
//!   everything, depth tested so the sky (depth 0) keeps its own colour.
//!
//! Constants (`precalculate_runtime_constants`, `calculate_screen_fog_LUT_constants`,
//! R-E's `ReachAtmosphere::sample`) are taken per draw from the draw's view:
//! the camera's height and the dumplings follow it; the cluster's stored
//! atmosphere index and the exposure are the view's camera cluster's, set
//! per view by the level ([`ReachScreenFog::set_view`]; the starting
//! camera's until the level view names a cluster). Fog type 0 (no layer has thickness) fogs
//! nothing: every vector is zero, so the extinction is 1 and the inscatter 0.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere_fog_reach::{ReachAtmosphere, screen_fog_lut_constants};
use blam_tags::math::RealPoint3d;

use super::level_frame::FOG_TABLE_TARGET;
use super::shaders::{ReachExplicit, ReachShaders};
use blam_sim::render::render_exposure::stops_exposure;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::{DepthConvention, Mat4};
use crate::app::model_preview::next::games::halo3::level_frame::constant_texture;
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, patch_stage, write_member};
use blam_render::rasterizer::BlendKey;
use blam_render::rasterizer::CompareKey;
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_sim::math::bounds::Aabb;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetSet;
use blam_shade::hlsl::emit::Stage;
use blam_shade::interface::WgpuInterface;

/// The fog table stage's entry.
pub const FOG_TABLE: EntryName = EntryName("reach_fog_table");
/// The screen fog stage's entry.
pub const SCREEN_FOG: EntryName = EntryName("reach_screen_fog");

/// What the screen fog's quad is tagged: drawn only by the fog stages; `SKY`
/// with no cluster keeps it in every culled set (`scene::cull`).
pub const SCREEN_FOG_TAGS: DrawableTags = DrawableTags::SCREEN.union(DrawableTags::SKY);

/// The strip's depth: in front of everything the scene drew (reversed
/// depth: the sky is 0), so `Less` passes wherever geometry is.
const STRIP_DEPTH: f32 = 1e-7;

/// The quad's vertex: one unused float pair (the stages make their corners
/// from the vertex index).
pub fn screen_quad_layout() -> VertexLayout {
    VertexLayout { stride: 8, attributes: vec![VertexAttribute { location: 0, format: VertexFormat::Float32x2, offset: 0 }] }
}

/// The quad as a mesh of one part drawn by `material`: four vertices, two
/// triangles over corners 0-1-2 and 2-1-3.
pub fn screen_quad_mesh(material: MaterialId) -> MeshDesc {
    let vertices: Vec<u8> = [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]].iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    MeshDesc {
        layout: screen_quad_layout(),
        vertices: Arc::from(vertices),
        indices: Arc::from(vec![0u32, 1, 2, 2, 1, 3]),
        parts: vec![MeshPart { index_start: 0, index_count: 6, material, kind: PartKind::Opaque, sort: None }],
        streams: Vec::new(),
        bounds: Aabb { min: [-1.0; 3], max: [1.0; 3] },
    }
}

/// The fog table stage: the quad into the 256² table, no depth.
pub fn fog_table_stage() -> StageDesc {
    StageDesc {
        name: "fog table",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![FOG_TABLE_TARGET], depth: None, inputs: Vec::new() },
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: FOG_TABLE,
        ..StageDesc::default()
    }
}

/// The screen fog stage: onto the accumulation, the depth attached
/// read-only (the strip samples it and tests against it).
pub fn screen_fog_stage() -> StageDesc {
    StageDesc {
        name: "screen fog",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: SCREEN_FOG,
        depth_read_only: true,
        ..StageDesc::default()
    }
}

/// The strip's own vertex stage: a full-screen quad at [`STRIP_DEPTH`].
fn strip_vertex() -> ShaderStage {
    let source = format!(
        "@vertex\nfn vs_reach_screen_fog(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {{\n    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));\n    return vec4<f32>(corner * 2.0 - vec2<f32>(1.0), {STRIP_DEPTH:?}, 1.0);\n}}\n"
    );
    ShaderStage { label: "reach screen fog vertex", source: StageSource::Wgsl(Arc::from(source)), entry: "vs_reach_screen_fog".to_owned() }
}

/// `m`'s inverse (a 4×4 in `Mat4`'s column-major order), Gauss–Jordan in
/// `f64`; `None` when singular.
pub fn invert(m: &Mat4) -> Option<Mat4> {
    let mut a: [[f64; 8]; 4] = std::array::from_fn(|r| std::array::from_fn(|c| if c < 4 { f64::from(m[c][r]) } else if c - 4 == r { 1.0 } else { 0.0 }));
    for col in 0..4 {
        let pivot = (col..4).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs()))?;
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        let p = a[col][col];
        for v in &mut a[col] {
            *v /= p;
        }
        for r in 0..4 {
            if r != col {
                let f = a[r][col];
                let row = a[col];
                for (v, s) in a[r].iter_mut().zip(row) {
                    *v -= f * s;
                }
            }
        }
    }
    Some(std::array::from_fn(|c| std::array::from_fn(|r| a[r][c + 4] as f32)))
}

/// `k_ps_view_xform_inverse` for `view`, as the bytes of the HLSL matrix
/// `K` the shader multiplies by (`mul(p, transpose(K))` = `K · p`; the
/// translator stores HLSL rows as GLSL columns, so the bytes are `K` row
/// by row): `(pixel x, pixel y, depth, 1)` to the world point, homogeneous.
/// The pixel is wgpu's (origin top left, centres at .5); the view's clip y
/// is turned by the shaders (B-2's convention), so clip y / w = 2·py/h − 1;
/// the depth is the view's (reversed, `Direct`).
pub fn view_xform_inverse(view: &View) -> Option<[f32; 16]> {
    let inverse = invert(&view.view_projection())?;
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    // Pixel to clip / w, column major.
    let pixel: Mat4 = [[2.0 / w, 0.0, 0.0, 0.0], [0.0, 2.0 / h, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [-1.0, -1.0, 0.0, 1.0]];
    let k = blam_sim::render::render_view::mat_mul(&inverse, &pixel);
    Some(std::array::from_fn(|i| k[i % 4][i / 4]))
}

/// The values one draw's block reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogValues {
    /// `s_atmosphere_constants` (`atm_data0..3`) then `s_fog_light_constants`
    /// (`fog_data0..2`): R-E's seven vectors.
    pub vectors: [[f32; 4]; 7],
    /// `s_atmosphere_precomputed_LUT_constants::lut_data`.
    pub lut: [[f32; 4]; 4],
    pub inverse: [f32; 16],
    pub eye: [f32; 3],
    pub exposure: [f32; 4],
}

/// A block member's value, by the name the translator flattens it to
/// (`<constant>.<field>`; the fields name which vector).
pub fn fog_member(name: &str, values: &FogValues) -> Option<MemberValue> {
    let floats = |v: [f32; 4]| Some(MemberValue::Value(Gen3Value::Floats(v)));
    if name.contains("view_xform_inverse") {
        return Some(MemberValue::Matrix(values.inverse));
    }
    match name {
        "Camera_Position_PS" | "Camera_Position" => {
            let [x, y, z] = values.eye;
            return floats([x, y, z, 0.0]);
        }
        "g_exposure" => return floats(values.exposure),
        _ => {}
    }
    let field = name.rsplit('.').next().unwrap_or(name);
    match field {
        "lut_data" => Some(MemberValue::Value(Gen3Value::FloatArray(values.lut.to_vec()))),
        _ => {
            let index = if let Some(n) = field.strip_prefix("atm_data") {
                n.parse::<usize>().ok().filter(|n| *n < 4)
            } else if let Some(n) = field.strip_prefix("fog_data") {
                n.parse::<usize>().ok().filter(|n| *n < 3).map(|n| n + 4)
            } else {
                None
            };
            index.and_then(|i| floats(values.vectors[i]))
        }
    }
}

struct FogPass {
    pass: PassRef,
    interface: Arc<WgpuInterface>,
}

/// The screen fog's material: both passes, the level's atmosphere, and what
/// a draw reads beyond the view.
pub struct ReachScreenFog {
    table: FogPass,
    strip: FogPass,
    stages: Vec<ShaderStage>,
    atmosphere: ReachAtmosphere,
    /// The camera cluster's stored atmosphere index ([`Self::set_view`]).
    cluster_atmosphere: Mutex<Option<i16>>,
    /// The exposure in stops, as `f32` bits ([`Self::set_view`]).
    stops: AtomicU32,
}

impl ReachScreenFog {
    /// The two passes translated (the strip `with_lights` when the fog light
    /// shines), drawing from `atmosphere` with the cluster's stored index
    /// `cluster_atmosphere`, at exposure `stops`.
    pub fn new(shaders: &mut ReachShaders, atmosphere: ReachAtmosphere, cluster_atmosphere: Option<i16>, stops: f32, with_lights: bool) -> Result<Self, String> {
        let layout = screen_quad_layout().id();
        let mut stages = Vec::new();
        let mut keep = |shaders: &ReachShaders, id: ShaderId, kind: Stage| -> Result<ShaderId, String> {
            let kept = shaders.stage(id).ok_or("a fog stage the translator did not keep")?;
            // The header first in the block; no y turn: these stages write
            // D3D's clip space, which is wgpu's.
            let text = patch_stage(&kept.source, Stage::Pixel, DepthConvention::Direct)?;
            let stage = ShaderStage { label: "reach screen fog", source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel }, entry: "main".to_owned() };
            let id = stage.id();
            stages.push(stage);
            Ok(id)
        };
        let table = shaders.explicit(ReachExplicit::ScreenAtmFog("albedo"), &[])?;
        let table_vertex = keep(shaders, table.vertex, Stage::Vertex)?;
        let table_pixel = table.fragment.map(|id| keep(shaders, id, Stage::Pixel)).transpose()?;
        let strip = shaders.explicit(ReachExplicit::ScreenAtmFog(if with_lights { "static_sh" } else { "default" }), &[])?;
        let strip_pixel = strip.fragment.map(|id| keep(shaders, id, Stage::Pixel)).transpose()?;
        let vertex = strip_vertex();
        let strip_vertex = vertex.id();
        stages.push(vertex);
        let interface = |pass: &PassRef| pass.interface.clone().ok_or_else(|| "a fog pass without an interface".to_owned());
        let opaque = PassState { cull: CullKey::NONE, depth_compare: CompareKey::new(wgpu::CompareFunction::Always), write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() };
        let fog_blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let blended = PassState {
            blend: [BlendKey::new(Some(fog_blend)); 4],
            cull: CullKey::NONE,
            depth_compare: CompareKey::new(wgpu::CompareFunction::Less),
            write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
            ..PassState::default()
        };
        let table_interface = interface(&table)?;
        let strip_interface = interface(&strip)?;
        Ok(Self {
            table: FogPass { pass: PassRef { vertex: table_vertex, fragment: table_pixel, layout, interface: Some(table_interface.clone()), state: opaque }, interface: table_interface },
            strip: FogPass { pass: PassRef { vertex: strip_vertex, fragment: strip_pixel, layout, interface: Some(strip_interface.clone()), state: blended }, interface: strip_interface },
            stages,
            atmosphere,
            cluster_atmosphere: Mutex::new(cluster_atmosphere),
            stops: AtomicU32::new(stops.to_bits()),
        })
    }

    /// The view's camera cluster's stored atmosphere index and the view's
    /// exposure (`sample_atmosphere(cluster, camera)` once per view, with
    /// the camera's cluster; `setup_camera_fx_parameters`).
    pub fn set_view(&self, cluster_atmosphere: Option<i16>, stops: f32) {
        *self.cluster_atmosphere.lock().unwrap_or_else(PoisonError::into_inner) = cluster_atmosphere;
        self.stops.store(stops.to_bits(), Ordering::Relaxed);
    }

    /// The exposure the fog's inscatter takes, in stops.
    pub fn stops(&self) -> f32 {
        f32::from_bits(self.stops.load(Ordering::Relaxed))
    }

    fn fog_pass(&self, entry: EntryName) -> Option<&FogPass> {
        if entry == FOG_TABLE {
            Some(&self.table)
        } else if entry == SCREEN_FOG {
            Some(&self.strip)
        } else {
            None
        }
    }

    /// The values a draw from `view` reads.
    pub fn values(&self, view: &View) -> FogValues {
        let [x, y, z] = view.position;
        let cluster_atmosphere = *self.cluster_atmosphere.lock().unwrap_or_else(PoisonError::into_inner);
        let sampled = self.atmosphere.sample(cluster_atmosphere, RealPoint3d { x, y, z }).filter(|(_, _, constants)| constants.fog_type != 0);
        let (vectors, lut) = match sampled {
            Some((_, parameters, constants)) => (constants.vectors, screen_fog_lut_constants(&parameters, z)),
            None => ([[0.0; 4]; 7], [[0.0; 4]; 4]),
        };
        FogValues { vectors, lut, inverse: view_xform_inverse(view).unwrap_or([0.0; 16]), eye: view.position, exposure: stops_exposure(self.stops()) }
    }
}

impl MaterialPasses for ReachScreenFog {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        self.fog_pass(entry).map(|pass| pass.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The depth buffer and the fog table by name (the strip reads the
    /// colour buffer only in the desaturating entries, not drawn here: it
    /// takes black).
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        let Some(pass) = self.fog_pass(entry) else { return Vec::new() };
        let mut bindings: Vec<_> = pass.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let linear = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };
        bindings
            .iter()
            .map(|binding| {
                if binding.name.contains("depth_buffer") {
                    MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp())
                } else if binding.name.contains("fog_table") {
                    MaterialTexture::frame(FOG_TABLE_TARGET, linear)
                } else {
                    constant_texture(binding.kind, [0, 0, 0, 255])
                }
            })
            .collect()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let Some(block) = self.fog_pass(entry).and_then(|pass| pass.interface.block.as_ref()) else { return Vec::new() };
        let values = self.values(draw.view);
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(value) = fog_member(&member.name, &values) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_view::{look_along, reversed_infinite_projection};

    fn view() -> View {
        let size = [640, 360];
        View {
            position: [3.0, -2.0, 5.0],
            view: look_along([3.0, -2.0, 5.0], [0.6, 0.8, 0.0], [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.0, 640.0 / 360.0, 0.05),
            size,
            forward: [0.6, 0.8, 0.0],
            depth: DepthConvention::Direct,
        }
    }

    /// A world point projected to its wgpu pixel and depth comes back
    /// through the matrix the shader reads (`K · (px, py, d, 1)`, with `K`
    /// read back from its row-major bytes). The control: the pixel's y read
    /// the other way up lands elsewhere.
    #[test]
    fn the_inverse_view_transform_returns_the_scene_point() {
        let view = view();
        let bytes = view_xform_inverse(&view).unwrap();
        let k = |r: usize, c: usize| bytes[r * 4 + c];
        let apply = |p: [f32; 4]| -> [f32; 3] {
            let h: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| k(r, c) * p[c]).sum());
            [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
        };
        let point = [10.0, 9.0, 4.0];
        let clip = view.clip(point);
        let (x, y, d) = (clip[0] / clip[3], -clip[1] / clip[3], clip[2] / clip[3]);
        let [w, h] = view.size.map(|s| s as f32);
        let (px, py) = ((x + 1.0) * 0.5 * w, (1.0 - y) * 0.5 * h);
        let back = apply([px, py, d, 1.0]);
        for axis in 0..3 {
            assert!((back[axis] - point[axis]).abs() < 1e-2, "{back:?} vs {point:?}");
        }
        let flipped = apply([px, h - py, d, 1.0]);
        assert!((flipped[2] - point[2]).abs() > 0.1, "the other way up must miss: {flipped:?}");
        let identity = invert(&blam_sim::render::render_view::MAT4_IDENTITY).unwrap();
        assert_eq!(identity, blam_sim::render::render_view::MAT4_IDENTITY);
    }

    /// Members by their flattened names: the atmosphere's four vectors, the
    /// fog light's three after them, the LUT as one array, the matrix, the
    /// eye; an unknown name is nobody's.
    #[test]
    fn fog_members_take_their_vectors_by_field() {
        let values = FogValues {
            vectors: std::array::from_fn(|i| [i as f32; 4]),
            lut: std::array::from_fn(|i| [10.0 + i as f32; 4]),
            inverse: [7.0; 16],
            eye: [1.0, 2.0, 3.0],
            exposure: [0.5; 4],
        };
        let floats = |v: f32| Some(MemberValue::Value(Gen3Value::Floats([v; 4])));
        assert_eq!(fog_member("k_ps_atmosphere_constants.atm_data2", &values), floats(2.0));
        assert_eq!(fog_member("k_ps_screen_atm_fog_fog_constants.fog_data0", &values), floats(4.0));
        assert_eq!(fog_member("k_ps_atmosphere_fog_constants.fog_data2", &values), floats(6.0));
        assert_eq!(fog_member("k_ps_atmosphere_lut_constants.lut_data", &values), Some(MemberValue::Value(Gen3Value::FloatArray(values.lut.to_vec()))));
        assert_eq!(fog_member("k_ps_view_xform_inverse", &values), Some(MemberValue::Matrix([7.0; 16])));
        assert_eq!(fog_member("Camera_Position_PS", &values), Some(MemberValue::Value(Gen3Value::Floats([1.0, 2.0, 3.0, 0.0]))));
        assert_eq!(fog_member("x.atm_data4", &values), None);
        assert_eq!(fog_member("base_map", &values), None);
    }

    /// The quad's corners in the strip's and the table's order, and the
    /// stages: the table into its own target with no depth, the strip onto
    /// the accumulation with the depth read-only.
    #[test]
    fn the_quad_and_the_stages_follow_the_shader() {
        let mesh = screen_quad_mesh(MaterialId(3));
        assert_eq!(&*mesh.indices, &[0, 1, 2, 2, 1, 3]);
        assert_eq!(mesh.layout.id(), screen_quad_layout().id());
        let table = fog_table_stage();
        assert_eq!((table.targets.color.as_slice(), table.targets.depth), ([FOG_TABLE_TARGET].as_slice(), None));
        let strip = screen_fog_stage();
        assert!(strip.depth_read_only && strip.targets.depth == Some(TargetRef::Depth));
        assert_eq!(strip.entry, SCREEN_FOG);
    }
}

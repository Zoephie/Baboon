//! Reach's planar fog on the wgpu renderer (digest section 2, stage 12;
//! 1-reach-level.md section 5.4): explicit shader 142
//! (`shaders\explicit\planar_fog`), translated from the kit's HLSL, over the
//! structure designs' `planar fog set`.
//!
//! Read in the Xbox 360 tag build (`haloreach_tag_debug.xex`, symbolled):
//!
//! - **Which fogs** (`c_planar_fog_render::build_visible_fog_list` X
//!   `0x82789D80`, `planar_fog_build_zone_set_visibility` X `0x82788B88`):
//!   every fog of a structure design the zone set's `structure design zone
//!   flags` name whose test points fall in a cluster of a BSP the zone set
//!   loads; the list is the zone set's, not the camera's (every listed fog
//!   draws every frame). The loose tags carry no built `planar fog
//!   visibility`, so the test is made here: a fog is listed when one of its
//!   vertices or triangle centres lies in a cluster of an active BSP
//!   (`cluster_at`) [inferred: the tool's own test points are a grid over
//!   each triangle, `planar_fog_test_point_calculate`, not read].
//! - **The fog the camera is in** (`check_object_against_visible_fogs` X
//!   `0x8278A2D8` → `s_planer_fog_set_definition::check_position` X
//!   `0x82787AF0`, radius 0.1): drawn full screen (entry `albedo`, the
//!   plane's depth at each pixel's scene point); every other listed fog
//!   draws its triangles (entry `default`, the depth from the fog surface
//!   to the scene point along the plane). `check_position` finds candidate
//!   triangles by the set's MOPP and then tests plane 0 of each (the loop
//!   reads element 0 every time); without the MOPP the candidate test here
//!   is the triangle's whole prism (every plane within the radius)
//!   [inferred].
//! - **Constants** (`s_planar_fog_definition::submit_shader_constants` X
//!   `0x82788150`, not per vertex): `settings_0` = (fog colour × colour
//!   intensity, thickness); `settings_1` = (−normal, normal · vertex 0), the
//!   plane `depth = n · (v0 − p)`, positive under the surface;
//!   `settings_2` = (1 / full fog depth, or 10000 at 1e-4 and under, the
//!   camera's depth in the fog, −911, −911); with `enable color palette`
//!   and a palette bitmap, bool 11, bool 12 = `enable alpha palette`,
//!   `palette_settings` = (0, colour intensity, 0, 0), the palette clamped.
//!   PS 213–216 = `k_ps_view_xform_inverse` (`c_planar_fog_render::render`
//!   X `0x82789F50`).
//! - **State** (`render`): depth tested (the volume) and not written, no
//!   culling, RGB written, blend mode 15 (`dst · src.a + src`, as the
//!   screen fog's), the depth buffer bound point-sampled.
//!
//! Not here: the patchy effect on planar fog (`need_patchy_effect`: flag
//! `enable patchy effect` with a patchy texture; bool 10 stays 0, so such a
//! fog draws as plain planar fog), the per-vertex fog of transparents in a
//! fog (VS 250/251), and the full screen draw's sky: its quad is at the far
//! plane and tested `Less`, so the sky (depth 0, reversed) is left unfogged
//! where the game fogs everything (its depth reconstructs to the far plane;
//! ours, an infinite projection, to infinity) [deviation].

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::BackendTags;

use super::shaders::{ReachExplicit, ReachShaders};
use blam_sim::render::render_exposure::stops_exposure;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo3::level_frame::{BitmapSource, constant_texture};
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, patch_stage, write_member};
use blam_sim::cubemaps::cubemap::cluster_at;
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
use blam_shade::hlsl::emit::Stage;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
use crate::core::source::TagSource;
use blam_sim::math::real_math::dot;

/// A fog's triangles (entry `default`).
pub const PLANAR_FOG: EntryName = EntryName("reach_planar_fog");
/// The fog the camera is in, full screen (entry `albedo`).
pub const PLANAR_FOG_FULL: EntryName = EntryName("reach_planar_fog_full");

/// What a planar fog's drawables are tagged: drawn only by the planar fog
/// stages, which name their instances per view (no frame stage selects it).
pub const PLANAR_FOG_TAGS: DrawableTags = DrawableTags::PATCHY_FOG;

/// The pick kind of a planar fog's drawables. A kind is four bits
/// (`PickId::new` takes 1..=15): the old 18 kept only its low bits and
/// decoded as an object pick (kind 2). 7 is free in a Reach scene (1
/// instance, 2 object, 3 water, 4 decal, 6 patchy fog, 10 flares, 11 shadow
/// prisms, 12 `stli` lights, 13 sky, 14 screen fog, 15 decorators and the
/// SSAO quad).
pub const PLANAR_FOG_PICK_KIND: u8 = 7;
const _: () = assert!(PLANAR_FOG_PICK_KIND != 0 && PLANAR_FOG_PICK_KIND < 16);

/// `check_object_against_visible_fogs`' radius for the camera.
pub const CAMERA_RADIUS: f32 = 0.1;

/// A `planar_fog_parameters` (`pfpt`) tag, as `submit_shader_constants`
/// reads it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanarFogAppearance {
    pub path: String,
    pub thickness: f32,
    pub full_fog_depth: f32,
    pub color: [f32; 3],
    pub color_intensity: f32,
    pub palette: Option<String>,
    pub enable_patchy_effect: bool,
    pub enable_color_palette: bool,
    pub enable_alpha_palette: bool,
    pub patchy_texture: Option<String>,
}

/// One `planar fogs[]` element of a structure design.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanarFog {
    /// The design's index in the scenario's `structure designs`.
    pub design: u16,
    /// The fog's index in its design's `planar fogs`.
    pub index: u16,
    pub name: Option<String>,
    pub appearance: Option<PlanarFogAppearance>,
    /// The triangle list (`vertices*`, three a triangle).
    pub vertices: Vec<[f32; 3]>,
    /// Per triangle, its prism's planes `(i, j, k, d)`, the distance to a
    /// point `n · p − d`.
    pub triangles: Vec<Vec<[f32; 4]>>,
    pub normal: [f32; 3],
}

/// The constants one draw takes (module doc).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanarFogConstants {
    pub settings: [[f32; 4]; 3],
    pub palette_settings: [f32; 4],
    pub enable_color_palette: bool,
    pub enable_alpha_palette: bool,
}

impl PlanarFog {
    /// `submit_shader_constants(fog, ..., per vertex: false)` for a camera
    /// at `eye`; `None` without an appearance or a vertex (the game draws
    /// nothing then).
    pub fn constants(&self, eye: [f32; 3]) -> Option<PlanarFogConstants> {
        let a = self.appearance.as_ref()?;
        let v0 = *self.vertices.first()?;
        let surface = dot(self.normal, v0);
        let camera_depth = surface - dot(self.normal, eye);
        let inverse_depth = if a.full_fog_depth <= 0.0001 { 10000.0 } else { 1.0 / a.full_fog_depth };
        let palette = a.enable_color_palette && a.palette.is_some();
        Some(PlanarFogConstants {
            settings: [
                [a.color[0] * a.color_intensity, a.color[1] * a.color_intensity, a.color[2] * a.color_intensity, a.thickness],
                [-self.normal[0], -self.normal[1], -self.normal[2], surface],
                [inverse_depth, camera_depth, -911.0, -911.0],
            ],
            palette_settings: if palette { [0.0, a.color_intensity, 0.0, 0.0] } else { [0.0; 4] },
            enable_color_palette: palette,
            enable_alpha_palette: palette && a.enable_alpha_palette,
        })
    }

    /// `check_position` for `point` (module doc): inside some triangle's
    /// prism, every plane within `radius`.
    pub fn contains(&self, point: [f32; 3], radius: f32) -> bool {
        self.triangles.iter().any(|planes| !planes.is_empty() && planes.iter().all(|p| dot([p[0], p[1], p[2]], point) - p[3] <= radius))
    }

    /// The points the visibility test places: every vertex and every
    /// triangle's centre.
    fn test_points(&self) -> impl Iterator<Item = [f32; 3]> + '_ {
        let centres = self.vertices.as_chunks::<3>().0.iter().map(|t| std::array::from_fn(|i| (t[0][i] + t[1][i] + t[2][i]) / 3.0));
        self.vertices.iter().copied().chain(centres)
    }

    fn bounds(&self) -> Aabb {
        Aabb::from_points(self.vertices.iter().copied())
    }
}

/// The CPU twin of `calculate_planar_fog` without palette or patchy effect:
/// `(inscatter, extinction)` at a scene point `pixel`, the depth taken along
/// the plane from the fog surface point `surface` (the `default` entry), or
/// from the plane alone when `surface` is `None` (the full screen entry).
#[cfg(test)]
pub fn planar_fog_at(c: &PlanarFogConstants, pixel: [f32; 3], surface: Option<[f32; 3]>) -> ([f32; 3], f32) {
    let plane = c.settings[1];
    let n = [plane[0], plane[1], plane[2]];
    let depth = match surface {
        Some(s) => dot([pixel[0] - s[0], pixel[1] - s[1], pixel[2] - s[2]], n),
        None => dot(n, pixel) + plane[3],
    };
    let depth = depth.max(c.settings[2][1]);
    let thickness = c.settings[0][3] * (depth * c.settings[2][0]).clamp(0.0, 1.0);
    let extinction = (1.0 / (thickness * depth).exp()).clamp(0.0, 1.0);
    let colour = [c.settings[0][0], c.settings[0][1], c.settings[0][2]];
    (colour.map(|k| (1.0 - extinction) * k), extinction)
}

fn strip_extension(path: &str, extension: &str) -> String {
    let suffix = format!(".{extension}");
    path.strip_suffix(suffix.as_str()).unwrap_or(path).to_owned()
}

fn has_flag(flags: &[(u32, String)], name: &str) -> bool {
    flags.iter().any(|(_, n)| blam_tags::option_display_name(n) == name)
}

fn read_appearance(p: &BackendTags, path: &str, warnings: &mut Vec<String>) -> Option<PlanarFogAppearance> {
    let tag = match p.read_tag("planar_fog_parameters", path) {
        Ok(tag) => tag,
        Err(e) => {
            warnings.push(format!("planar fog: {path}: {e}"));
            return None;
        }
    };
    let root = tag.root();
    let flags = root.read_flag_names("flags").unwrap_or_default();
    let rgb = root.read_rgb("fog color");
    let reference = |name: &str, extension: &str| root.read_tag_ref_path(name).filter(|s| !s.is_empty()).map(|s| strip_extension(&s, extension));
    Some(PlanarFogAppearance {
        path: path.to_owned(),
        thickness: root.read_real("fog thickness [0.0 to 1.0]").unwrap_or(0.0),
        full_fog_depth: root.read_real("full fog depth").unwrap_or(0.0),
        color: [rgb.red, rgb.green, rgb.blue],
        color_intensity: root.read_real("fog color intensity").unwrap_or(0.0),
        palette: reference("palette texture", "bitmap"),
        enable_patchy_effect: has_flag(&flags, "enable patchy effect"),
        enable_color_palette: has_flag(&flags, "enable color palette"),
        enable_alpha_palette: has_flag(&flags, "enable alpha palette"),
        patchy_texture: reference("patchy texture", "bitmap"),
    })
}

/// The structure designs `level`'s zone set loads: `(index, path)` for every
/// bit of its `structure design zone flags` (a single-BSP load: every
/// design the scenario names).
fn active_designs(p: &BackendTags, level: &Level, warnings: &mut Vec<String>) -> Vec<(u16, String)> {
    let tag = match p.read_tag("scenario", &level.scenario.path) {
        Ok(tag) => tag,
        Err(e) => {
            warnings.push(format!("planar fog: scenario {}: {e}", level.scenario.path));
            return Vec::new();
        }
    };
    let root = tag.root();
    let designs: Vec<Option<String>> = root
        .field("structure designs")
        .and_then(|f| f.as_block())
        .map(|b| b.iter().map(|e| e.read_tag_ref_path("structure design").filter(|s| !s.is_empty()).map(|s| strip_extension(&s, "structure_design"))).collect())
        .unwrap_or_default();
    let mask = match level.selection {
        BspSelection::ZoneSet(index) => {
            let name = level.scenario.zone_sets.get(usize::from(index)).map(|z| z.name.clone());
            let sets = root.field("zone sets").and_then(|f| f.as_block());
            let found = sets.and_then(|b| b.iter().find(|e| e.read_string_id("name").or_else(|| e.read_string("name")) == name));
            found.and_then(|e| e.field("structure design zone flags")).and_then(|f| block_flag_bits(&f)).unwrap_or(0)
        }
        BspSelection::SingleBsp(_) => u64::MAX,
    };
    designs
        .into_iter()
        .enumerate()
        .filter(|(i, _)| *i < 64 && mask & (1u64 << i) != 0)
        .filter_map(|(i, path)| Some((i as u16, path?)))
        .collect()
}

/// A flags field's bits, block flags included: `structure design zone
/// flags` is a `long block flags` (one bit per `structure designs` element),
/// which `TagField::flag_bits` (plain flags only) reads as `None`.
fn block_flag_bits(field: &blam_tags::TagField<'_>) -> Option<u64> {
    use blam_tags::TagFieldData;
    field.flag_bits().or_else(|| match field.value()? {
        TagFieldData::ByteBlockFlags(v) => Some(u64::from(v)),
        TagFieldData::WordBlockFlags(v) => Some(u64::from(v)),
        TagFieldData::LongBlockFlags(v) => Some(u64::from(v)),
        _ => None,
    })
}

/// The planar fogs `level` lists (module doc: the zone set's designs, each
/// fog with a test point in a cluster of an active BSP), with their
/// appearances.
pub fn reach_planar_fogs_load(p: &BackendTags, level: &Level, warnings: &mut Vec<String>) -> Vec<PlanarFog> {
    let mut out = Vec::new();
    for (design, path) in active_designs(p, level, warnings) {
        let tag = match p.read_tag("structure_design", &path) {
            Ok(tag) => tag,
            Err(e) => {
                warnings.push(format!("planar fog: {path}: {e}"));
                continue;
            }
        };
        let root = tag.root();
        let Some(fogs) = root.field("planar fog set").and_then(|f| f.as_struct()).and_then(|s| s.field("planar fogs")).and_then(|f| f.as_block()) else { continue };
        for (index, e) in fogs.iter().enumerate() {
            let vertices: Vec<[f32; 3]> = e
                .field("vertices")
                .and_then(|f| f.as_block())
                .map(|b| b.iter().map(|v| v.read_point3d("position")).map(|p| [p.x, p.y, p.z]).collect())
                .unwrap_or_default();
            let triangles: Vec<Vec<[f32; 4]>> = e
                .field("triangles")
                .and_then(|f| f.as_block())
                .map(|b| {
                    b.iter()
                        .map(|t| t.field("planes").and_then(|f| f.as_block()).map(|planes| planes.iter().map(|q| q.read_plane3d("plane")).map(|q| [q.i, q.j, q.k, q.d]).collect()).unwrap_or_default())
                        .collect()
                })
                .unwrap_or_default();
            let normal = e.read_vec3("normal");
            let appearance_path = e.read_tag_ref_path("appearance settings").filter(|s| !s.is_empty()).map(|s| strip_extension(&s, "planar_fog_parameters"));
            let appearance = appearance_path.as_deref().and_then(|a| read_appearance(p, a, warnings));
            out.push(PlanarFog { design, index: index as u16, name: e.read_string_id("name"), appearance, vertices, triangles, normal: [normal.i, normal.j, normal.k] });
        }
    }
    out.retain(|fog| {
        // `render` refuses an appearance of NONE and a vertex count that is
        // not a whole number of triangles.
        let drawable = fog.appearance.is_some() && fog.vertices.len() >= 3 && fog.vertices.len() % 3 == 0;
        drawable && fog.test_points().any(|p| cluster_at(level, p).is_some())
    });
    out
}

/// A planar fog vertex: its position (`s_fog_vertex`'s `POSITION`; the
/// full screen entry makes its corners from `SV_VertexID`).
pub fn planar_fog_layout() -> VertexLayout {
    let location = blam_shade::hlsl::wgpu_layout::attribute_location("POSITION0").unwrap_or(0);
    VertexLayout { stride: 12, attributes: vec![VertexAttribute { location, format: VertexFormat::Float32x3, offset: 0 }] }
}

fn vertex_bytes(points: &[[f32; 3]]) -> Arc<[u8]> {
    Arc::from(points.iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())
}

/// Both passes, translated once for every fog.
pub struct PlanarFogPasses {
    volume: PassRef,
    full: PassRef,
    interface_volume: Arc<WgpuInterface>,
    interface_full: Arc<WgpuInterface>,
    stages: Vec<ShaderStage>,
}

impl PlanarFogPasses {
    pub fn new(shaders: &mut ReachShaders) -> Result<Self, String> {
        let layout = planar_fog_layout().id();
        let mut stages = Vec::new();
        let mut keep = |shaders: &ReachShaders, id: ShaderId, kind: Stage| -> Result<ShaderId, String> {
            let kept = shaders.stage(id).ok_or("a planar fog stage the translator did not keep")?;
            // Header first; the vertex stages turn y as every scene pass
            // (their positions come through `View_Projection`, or are the
            // screen's corners).
            let text = patch_stage(&kept.source, kind, DepthConvention::Direct)?;
            let stage = ShaderStage { label: "reach planar fog", source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel }, entry: "main".to_owned() };
            let id = stage.id();
            stages.push(stage);
            Ok(id)
        };
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let state = |compare: CompareKey| PassState {
            blend: [BlendKey::new(Some(blend)); 4],
            cull: CullKey::NONE,
            depth_compare: compare,
            write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
            ..PassState::default()
        };
        let mut pass = |entry: &'static str, compare: CompareKey| -> Result<(PassRef, Arc<WgpuInterface>), String> {
            let made = shaders.explicit(ReachExplicit::PlanarFog(entry), &[])?;
            let interface = made.interface.clone().ok_or("a planar fog pass without an interface")?;
            let vertex = keep(shaders, made.vertex, Stage::Vertex)?;
            let fragment = made.fragment.map(|id| keep(shaders, id, Stage::Pixel)).transpose()?;
            Ok((PassRef { vertex, fragment, layout, interface: Some(interface.clone()), state: state(compare) }, interface))
        };
        // The volume: depth tested (reversed, the default compare), not
        // written. The full screen quad lies at the far plane: `Less` passes
        // wherever the scene drew (module doc).
        let (volume, interface_volume) = pass("default", CompareKey::default())?;
        let (full, interface_full) = pass("albedo", CompareKey::new(wgpu::CompareFunction::Less))?;
        Ok(Self { volume, full, interface_volume, interface_full, stages })
    }
}

/// One fog's material: the shared passes, its constants made per draw from
/// the draw's eye, its palette, the level's exposure.
pub struct ReachPlanarFogMaterial {
    passes: Arc<PlanarFogPasses>,
    fog: PlanarFog,
    palette: Option<MaterialTexture>,
    stops: Arc<AtomicU32>,
}

impl ReachPlanarFogMaterial {
    fn value(&self, name: &str, view: &View) -> Option<MemberValue> {
        let floats = |v: [f32; 4]| Some(MemberValue::Value(Gen3Value::Floats(v)));
        let integer = |b: bool| Some(MemberValue::Value(Gen3Value::Integer(i32::from(b))));
        if name.contains("view_xform_inverse") {
            // `mul(p, transpose(K))` = `K · p`: the bytes are `K` row by row
            // (screen fog's convention); `p` = (clip x / w, clip y / w as the
            // view's projection gives it, depth, 1): the varying holds the
            // position before the y turn.
            let k = super::screen_fog::invert(&view.view_projection())?;
            return Some(MemberValue::Matrix(std::array::from_fn(|i| k[i % 4][i / 4])));
        }
        match name {
            "View_Projection" => {
                let vp = view.view_projection();
                return Some(MemberValue::Matrix(std::array::from_fn(|i| vp[i / 4][i % 4])));
            }
            "Camera_Position" | "Camera_Position_PS" => {
                let [x, y, z] = view.position;
                return floats([x, y, z, 0.0]);
            }
            "g_exposure" => return floats(stops_exposure(f32::from_bits(self.stops.load(Ordering::Relaxed)))),
            _ => {}
        }
        let c = self.fog.constants(view.position)?;
        let field = name.rsplit('.').next().unwrap_or(name);
        if field.ends_with("planar_fog_settings_0") {
            floats(c.settings[0])
        } else if field.ends_with("planar_fog_settings_1") {
            floats(c.settings[1])
        } else if field.ends_with("planar_fog_settings_2") {
            floats(c.settings[2])
        } else if field.ends_with("planar_fog_palette_settings") {
            floats(c.palette_settings)
        } else if field.ends_with("enable_color_palette") {
            integer(c.enable_color_palette)
        } else if field.ends_with("enable_alpha_palette") {
            integer(c.enable_alpha_palette)
        } else if field.ends_with("enable_patchy_effect") {
            integer(false)
        } else {
            None
        }
    }

    fn pass_of(&self, entry: EntryName) -> Option<(&PassRef, &Arc<WgpuInterface>)> {
        if entry == PLANAR_FOG {
            Some((&self.passes.volume, &self.passes.interface_volume))
        } else if entry == PLANAR_FOG_FULL {
            Some((&self.passes.full, &self.passes.interface_full))
        } else {
            None
        }
    }
}

impl MaterialPasses for ReachPlanarFogMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        self.pass_of(entry).map(|(pass, _)| pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The depth buffer (point, clamped), the palette (clamped, linear);
    /// the patchy texture black (the effect is off).
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        let Some((_, interface)) = self.pass_of(entry) else { return Vec::new() };
        let mut bindings: Vec<_> = interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        bindings
            .iter()
            .map(|binding| {
                if binding.name.contains("depth_buffer") {
                    MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp())
                } else if binding.name.contains("palette") {
                    self.palette.clone().unwrap_or_else(|| constant_texture(binding.kind, [0, 0, 0, 255]))
                } else {
                    constant_texture(binding.kind, [0, 0, 0, 255])
                }
            })
            .collect()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let Some(block) = self.pass_of(entry).and_then(|(_, interface)| interface.block.as_ref()) else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(value) = self.value(&member.name, draw.view) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.passes.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The level's planar fogs in the scene: per fog its triangles' instance
/// and its full screen instance, and the stages made per view.
#[derive(Default)]
pub struct ReachPlanarFogs {
    pub fogs: Vec<PlanarFog>,
    /// Per fog: its volume's instance and its full screen quad's.
    pub instances: Vec<(u32, u32)>,
    /// The exposure every fog's inscatter takes, in stops (`f32` bits).
    pub stops: Arc<AtomicU32>,
    pub stages: Vec<ShaderStage>,
}

impl ReachPlanarFogs {
    /// Add `fogs` to `scene`: one material a fog (its palette from
    /// `source`), a triangle mesh and a quad each, tagged
    /// [`PLANAR_FOG_TAGS`] (no cluster: the stages list them).
    pub fn build(scene: &mut Scene, shaders: &mut ReachShaders, source: &TagSource, fogs: Vec<PlanarFog>, stops: f32) -> Result<Self, String> {
        let passes = Arc::new(PlanarFogPasses::new(shaders)?);
        let stops = Arc::new(AtomicU32::new(stops.to_bits()));
        let layout = planar_fog_layout();
        let mut instances = Vec::with_capacity(fogs.len());
        for (k, fog) in fogs.iter().enumerate() {
            let palette = fog.appearance.as_ref().filter(|a| a.enable_color_palette).and_then(|a| a.palette.clone()).map(|path| {
                let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };
                BitmapSource { source: source.clone(), path, image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler)
            });
            let material = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: Arc::new(ReachPlanarFogMaterial { passes: Arc::clone(&passes), fog: fog.clone(), palette, stops: Arc::clone(&stops) }) });
            let count = fog.vertices.len() as u32;
            let part = |count: u32| MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Transparent, sort: None };
            scene.meshes.push(MeshEntry {
                desc: MeshDesc { layout: layout.clone(), vertices: vertex_bytes(&fog.vertices), indices: Arc::from((0..count).collect::<Vec<u32>>()), parts: vec![part(count)], streams: Vec::new(), bounds: fog.bounds() },
            });
            let volume_mesh = MeshId(scene.meshes.len() as u32 - 1);
            // The quad: corners 0 (−1, −1), 1 (1, −1), 2 (1, 1), 3 (−1, 1)
            // from the vertex index (`k_screen_corners`), as two triangles.
            scene.meshes.push(MeshEntry {
                desc: MeshDesc { layout: layout.clone(), vertices: vertex_bytes(&[[0.0; 3]; 4]), indices: Arc::from(vec![0u32, 1, 2, 0, 2, 3]), parts: vec![part(6)], streams: Vec::new(), bounds: fog.bounds() },
            });
            let full_mesh = MeshId(scene.meshes.len() as u32 - 1);
            let mut push = |mesh: MeshId, n: u32| {
                scene.instances.push(Instance {
                    mesh,
                    transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange::default(),
                    cluster: None,
                    tags: PLANAR_FOG_TAGS,
                    pick: PickId::new(PLANAR_FOG_PICK_KIND, n),
                });
                scene.instances.len() as u32 - 1
            };
            let volume = push(volume_mesh, 2 * k as u32);
            let full = push(full_mesh, 2 * k as u32 + 1);
            instances.push((volume, full));
        }
        let stages = passes.stages.clone();
        Ok(Self { fogs, instances, stops, stages })
    }

    /// The exposure the fogs' inscatter takes from the next draw on.
    pub fn set_exposure_stops(&self, stops: f32) {
        self.stops.store(stops.to_bits(), Ordering::Relaxed);
    }

    /// The fog `eye` is in (`check_object_against_visible_fogs`: the first
    /// listed, in design and fog order).
    pub fn camera_fog(&self, eye: [f32; 3]) -> Option<usize> {
        self.fogs.iter().position(|fog| fog.contains(eye, CAMERA_RADIUS))
    }

    /// `view`'s planar fog stages (stage 12, after the screen fog): every
    /// listed fog's triangles but the camera's, then the camera's fog full
    /// screen. Empty when the level lists none.
    pub fn stages(&self, view: &View) -> Vec<StageDesc> {
        if self.fogs.is_empty() {
            return Vec::new();
        }
        let inside = self.camera_fog(view.position);
        let stage = |name: &'static str, entry: EntryName, instances: Vec<(u32, f32)>| StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            select: Select { tags: PLANAR_FOG_TAGS, pass: PassFilter::All },
            entry,
            depth_read_only: true,
            view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None })),
            ..StageDesc::default()
        };
        let volumes: Vec<(u32, f32)> = self.instances.iter().enumerate().filter(|(k, _)| Some(*k) != inside).map(|(_, (volume, _))| (*volume, 1.0)).collect();
        let mut out = vec![stage("reach planar fog", PLANAR_FOG, volumes)];
        if let Some(k) = inside {
            out.push(stage("reach planar fog full screen", PLANAR_FOG_FULL, vec![(self.instances[k].1, 1.0)]));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square fog of two triangles at z = −48, normal up, as m50's
    /// `boardwalk_planar` and beaver creek's fogs are laid out, its prism
    /// 16 deep.
    fn square_fog() -> PlanarFog {
        let (a, b, c, d) = ([0.0, 0.0, -48.0], [10.0, 0.0, -48.0], [10.0, 10.0, -48.0], [0.0, 10.0, -48.0]);
        let prism = vec![[0.0, 0.0, 1.0, -48.0], [0.0, 0.0, -1.0, 64.0], [-1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 10.0], [0.0, -1.0, 0.0, 0.0], [0.0, 1.0, 0.0, 10.0]];
        PlanarFog {
            design: 0,
            index: 0,
            name: None,
            appearance: Some(PlanarFogAppearance { thickness: 0.15, full_fog_depth: 24.0, color: [0.2, 0.4, 0.8], color_intensity: 0.25, ..PlanarFogAppearance::default() }),
            vertices: vec![a, b, c, a, c, d],
            triangles: vec![prism.clone(), prism],
            normal: [0.0, 0.0, 1.0],
        }
    }

    /// `submit_shader_constants`' vectors: the colour × intensity with the
    /// thickness, the plane (−n, n · v0), 1 / full depth with the camera's
    /// depth; a full depth of 0 takes 10000. The palette needs both the flag
    /// and a bitmap.
    #[test]
    fn the_constants_follow_submit_shader_constants() {
        let fog = square_fog();
        let c = fog.constants([5.0, 5.0, -40.0]).unwrap();
        assert_eq!(c.settings[0], [0.05, 0.1, 0.2, 0.15]);
        assert_eq!(c.settings[1], [-0.0, -0.0, -1.0, -48.0]);
        assert_eq!(c.settings[2], [1.0 / 24.0, -8.0, -911.0, -911.0]);
        assert!(!c.enable_color_palette);
        let mut flat = fog.clone();
        flat.appearance.as_mut().unwrap().full_fog_depth = 0.0;
        assert_eq!(flat.constants([0.0; 3]).unwrap().settings[2][0], 10000.0);
        let mut flagged = fog.clone();
        flagged.appearance.as_mut().unwrap().enable_color_palette = true;
        assert!(!flagged.constants([0.0; 3]).unwrap().enable_color_palette, "a flag without a bitmap draws no palette");
        flagged.appearance.as_mut().unwrap().palette = Some("p".to_owned());
        flagged.appearance.as_mut().unwrap().enable_alpha_palette = true;
        let p = flagged.constants([0.0; 3]).unwrap();
        assert!(p.enable_color_palette && p.enable_alpha_palette);
        assert_eq!(p.palette_settings, [0.0, 0.25, 0.0, 0.0]);
        assert!(PlanarFog { appearance: None, ..fog }.constants([0.0; 3]).is_none());
    }

    /// The fog is under its surface: a scene point 4 units down is fogged
    /// (extinction under 1, inscatter the fog's colour share), the same
    /// point 4 units up is clear (the control); the two entries agree on
    /// the plane's depth for a point under the surface point.
    #[test]
    fn the_fog_lies_under_its_surface() {
        let fog = square_fog();
        let c = fog.constants([5.0, 5.0, 0.0]).unwrap();
        let (inscatter, below) = planar_fog_at(&c, [5.0, 5.0, -52.0], Some([5.0, 5.0, -48.0]));
        assert!(below < 1.0 && inscatter[2] > 0.0, "{below} {inscatter:?}");
        let expect = (-(0.15 * (4.0f32 / 24.0)) * 4.0).exp();
        assert!((below - expect).abs() < 1e-5, "{below} vs {expect}");
        let (clear_inscatter, above) = planar_fog_at(&c, [5.0, 5.0, -44.0], Some([5.0, 5.0, -48.0]));
        assert_eq!((clear_inscatter, above), ([0.0; 3], 1.0), "above the surface: no fog");
        let (_, full) = planar_fog_at(&c, [5.0, 5.0, -52.0], None);
        assert!((full - below).abs() < 1e-5);
    }

    /// `check_position`: inside a triangle's prism (within the 0.1 radius
    /// of its planes) is in the fog; above the surface, below the prism and
    /// beside it are not.
    #[test]
    fn the_camera_is_in_a_fog_inside_its_prism() {
        let fog = square_fog();
        assert!(fog.contains([5.0, 5.0, -50.0], CAMERA_RADIUS));
        assert!(fog.contains([5.0, 5.0, -47.95], CAMERA_RADIUS), "within the radius of the surface");
        assert!(!fog.contains([5.0, 5.0, -47.0], CAMERA_RADIUS), "above the surface");
        assert!(!fog.contains([5.0, 5.0, -70.0], CAMERA_RADIUS), "under the prism");
        assert!(!fog.contains([20.0, 5.0, -50.0], CAMERA_RADIUS), "beside it");
        let fogs = ReachPlanarFogs { fogs: vec![square_fog()], instances: vec![(3, 4)], ..ReachPlanarFogs::default() };
        assert_eq!(fogs.camera_fog([5.0, 5.0, -50.0]), Some(0));
        assert_eq!(fogs.camera_fog([5.0, 5.0, 0.0]), None);
    }

    /// Per view: outside every fog, one volume stage naming every fog's
    /// triangles; inside one, its triangles leave that stage and its quad
    /// draws full screen. The control: a level with no fog makes no stage.
    #[test]
    fn the_stages_follow_the_camera() {
        use blam_sim::render::render_view::{look_along, reversed_infinite_projection};
        let view_at = |p: [f32; 3]| View {
            position: p,
            view: look_along(p, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.0, 16.0 / 9.0, 0.05),
            size: [640, 360],
            forward: [1.0, 0.0, 0.0],
            depth: DepthConvention::Direct,
        };
        let fogs = ReachPlanarFogs { fogs: vec![square_fog(), PlanarFog { index: 1, ..square_fog() }], instances: vec![(3, 4), (5, 6)], ..ReachPlanarFogs::default() };
        let listed = |stage: &StageDesc| stage.view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.iter().map(|(i, _)| *i).collect::<Vec<_>>()).unwrap_or_default();
        let outside = fogs.stages(&view_at([5.0, 5.0, 0.0]));
        assert_eq!(outside.len(), 1);
        assert_eq!(listed(&outside[0]), [3, 5]);
        assert!(outside[0].depth_read_only && outside[0].entry == PLANAR_FOG);
        let inside = fogs.stages(&view_at([5.0, 5.0, -50.0]));
        assert_eq!(inside.len(), 2);
        assert_eq!(listed(&inside[0]), [5], "the camera's fog leaves the volume stage");
        assert_eq!((inside[1].entry, listed(&inside[1])), (PLANAR_FOG_FULL, vec![4]));
        assert!(ReachPlanarFogs::default().stages(&view_at([0.0; 3])).is_empty());
    }
}

//! Halo 4's patchy fog on the wgpu renderer (package W1c; 1-h4 §5.4):
//! explicit 56 `patchy_fog` over the level, from the engine's per-view
//! constants (`blam_sim::sky_atm::patchy_fog_halo4`:
//! `c_patchy_fog::evaluate_shader_constants` X `0x82B335C8`).
//!
//! `c_patchy_fog::render_patchy_fog` (X `0x82A408D8`, M `0x14090D980`, both
//! read): pass 1, entry 1 (`albedo`: `patchy_prepass_ps`) on vertex type 7
//! into `patchy_fog_buffer0` and `1` (M surfaces 55, 56: R8G8B8A8 at ¼),
//! blend mode 0, colour write RGBA on both, z mode 2 (no depth here: the
//! targets are a quarter of the frame); pass 2, entry 0 (`_default`:
//! `patchy_ps`) onto the accumulation with the depth tested (z mode 1, the
//! quad at `k_vs_z_epsilon` = the projected depth one unit ahead), colour
//! write RGB, blend mode 10 (word `0x3C9444A6`: colour and alpha `src ·
//! (1 − src.a) + dst · src.a`, `D3D11_BLEND_INV_SRC_ALPHA`,
//! `D3D11_BLEND_SRC_ALPHA`). Samplers: the noise (`atgf.Fog Bitmap`, wrap,
//! bilinear), the depth (clamp, point), the two buffers (clamp, bilinear).
//! The vertex constants: `k_vs_z_epsilon` and `k_vs_proj_to_world_relative`
//! (`get_projective_to_world_relative_to` the eye; here with the renderer's
//! y turn folded in, as the screen fog's `ps_view_transform_inverse`).
//!
//! Where it draws: `queue_patchy_fog` (X `0x82B98498`) adds it to the sorted
//! transparents at `atgf.Transparent sort distance` ahead (1,500 wu in the
//! kit), so it sorts behind every transparent nearer than that: here at the
//! head of `H4Slot::Transparents`, after the screen fog `[inferred: no kit
//! transparent sorts farther]`. `dt` is 0: a still preview does not scroll
//! the wind (named in the engine module).

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere_fog_halo4::Halo4Atmosphere;
use blam_sim::sky_atm::patchy_fog_halo4::{Halo4PatchyFogConstants, Halo4PatchyFogLevel, Halo4PatchyFogState, Halo4PatchyView};
use blam_tags::math::RealPoint3d;

use super::decorators::{TechniqueRef, share_slot_samplers, translated_pass_by};
use super::fog::{fog_layout, view_transform_inverse};
use super::level_frame::{BILINEAR_CLAMP, H4Exposure, h4_level_frame_value};
use super::shaders::H4Shaders;
use crate::app::model_preview::gen3::shaders::Gen3Value;
use crate::app::model_preview::h4::materials::shaders::{ExplicitStage, h4_explicit_path};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::games::halo3::level_frame::constant_texture;
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, write_member};
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{DrawContext, DrawableTags, EntryName, MaterialPasses, PassRef, VertexKind, VisibleSet};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{PassFilter, Select, StageDesc, StageKind, StageView, TargetDesc, TargetSet};
use crate::core::shader_interface::WgpuInterface;

/// `patchy_fog`'s place in `rasterizer_globals.explicit shaders`.
pub const PATCHY_FOG_EXPLICIT: usize = 56;
/// Pass 1 (entry 1, technique `albedo`) and pass 2 (entry 0, `_default`).
pub const PATCHY_PREPASS: EntryName = EntryName("halo4_patchy_prepass");
pub const PATCHY_APPLY: EntryName = EntryName("halo4_patchy_apply");

/// The two quarter buffers (`patchy_fog_buffer0`, `1`), after `base`.
pub fn patchy_targets() -> Vec<TargetDesc> {
    vec![TargetDesc::divided("patchy_fog_buffer0", wgpu::TextureFormat::Rgba8Unorm, 4), TargetDesc::divided("patchy_fog_buffer1", wgpu::TextureFormat::Rgba8Unorm, 4)]
}

/// The sampler groups: noise, depth, the buffers, the rest.
pub fn patchy_sampler_group(name: &str) -> u32 {
    if name.contains("tex_noise") {
        0
    } else if name.contains("scene_depth") {
        1
    } else if name.contains("patchy_buffer") {
        2
    } else {
        3
    }
}

/// Pass 1's state: no depth, both targets written whole, no blend.
pub fn prepass_state() -> PassState {
    PassState { depth_write: false, cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() }
}

/// Pass 2's state: blend mode 10 on colour and alpha, RGB written, the
/// depth tested and not written.
pub fn apply_state() -> PassState {
    let component = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::OneMinusSrcAlpha, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: component, alpha: component })); 4],
        depth_write: false,
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..PassState::default()
    }
}

/// What the engine's evaluation reads of `view` (the level view's direct
/// reversed depth: stored depth `near / distance`).
pub fn patchy_view(view: &View) -> Halo4PatchyView {
    let p = view.projection;
    let up = [view.view[0][1], view.view[1][1], view.view[2][1]];
    // A projection with no far plane: `w = −z`, depth `P32 / distance`.
    let p32 = if p[3][2].abs() > 1e-12 { p[3][2] } else { 1.0 };
    Halo4PatchyView {
        eye: view.position,
        forward: view.forward,
        up,
        near: p32,
        scale: [p[0][0], p[1][1]],
        off_centre: [p[2][0], p[2][1]],
        inverse_z: [0.0, -p[2][3] / p32, -1.0, p[2][2] / p32],
        window: [0, 0, view.size[0] as i32, view.size[1] as i32],
    }
}

/// `k_vs_proj_to_world_relative`: stored position and depth to the world
/// less the eye (rows; the y turn folded in).
pub fn proj_to_world_relative(view: &View) -> Option<[f32; 16]> {
    let mut m = view_transform_inverse(&view.view_projection())?;
    for row in 0..3 {
        for column in 0..4 {
            m[row * 4 + column] -= view.position[row] * m[12 + column];
        }
    }
    Some(m)
}

/// The projected depth one unit ahead (`k_vs_z_epsilon`).
pub fn z_epsilon(view: &View) -> f32 {
    let p = view.position;
    let f = view.forward;
    let clip = view.clip([p[0] + f[0], p[1] + f[1], p[2] + f[2]]);
    if clip[3].abs() > 1e-12 { clip[2] / clip[3] } else { 0.0 }
}

/// This view's constants, shared by both passes.
#[derive(Debug, Clone, Copy, Default)]
struct ViewConstants {
    patchy: Halo4PatchyFogConstants,
    z_epsilon: f32,
    proj_to_world: [f32; 16],
}

/// One of the two passes as a material on the screen quad.
pub struct H4PatchyPass {
    entry: EntryName,
    stages: Vec<ShaderStage>,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    noise: MaterialTexture,
    buffers: [TargetRef; 2],
    constants: Mutex<ViewConstants>,
    exposure: Arc<H4Exposure>,
}

impl H4PatchyPass {
    /// `technique` (`albedo`: pass 1; `_default`: pass 2) of explicit 56 for
    /// `entry`, the noise bitmap `noise`, the buffers at `buffers`.
    pub fn new(shaders: &mut H4Shaders, source: &crate::core::source::TagSource, entry: EntryName, technique: &str, noise: MaterialTexture, buffers: [TargetRef; 2]) -> Result<Self, String> {
        let reader = TagReader::new(source);
        let vertex_path = h4_explicit_path(&reader, PATCHY_FOG_EXPLICIT, ExplicitStage::Vertex)?;
        let pixel_path = h4_explicit_path(&reader, PATCHY_FOG_EXPLICIT, ExplicitStage::Pixel)?;
        let (stages, vertex, fragment, interface) =
            translated_pass_by(shaders, &vertex_path, &pixel_path, TechniqueRef::Named(technique), ("screen", "screen"), &[], &patchy_sampler_group, "halo4 patchy fog")?;
        let state = if technique == "albedo" { prepass_state() } else { apply_state() };
        let pass = PassRef { vertex, fragment: Some(fragment), layout: fog_layout().id(), interface: Some(interface.clone()), state };
        Ok(Self { entry, stages, pass, interface, noise, buffers, constants: Mutex::new(ViewConstants::default()), exposure: Arc::new(H4Exposure::preview()) })
    }

    /// The pass reading the level's shared view exposure.
    #[must_use]
    pub fn with_exposure(mut self, exposure: Arc<H4Exposure>) -> Self {
        self.exposure = exposure;
        self
    }

    pub fn entry(&self) -> EntryName {
        self.entry
    }

    fn set(&self, constants: ViewConstants) {
        *self.constants.lock().unwrap_or_else(PoisonError::into_inner) = constants;
    }

    /// The uniform block: every `PatchyFogPS` / `PatchyFogVS` member by its
    /// HLSL name, the rest as the level's frame values.
    pub fn block(&self) -> Vec<u8> {
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        let v = *self.constants.lock().unwrap_or_else(PoisonError::into_inner);
        let c = &v.patchy;
        let one = |x: [f32; 4]| MemberValue::Value(Gen3Value::Floats(x));
        let rows = |x: &[[f32; 4]]| MemberValue::Value(Gen3Value::FloatArray(x.to_vec()));
        for member in &block.members {
            let value = match member.name.as_str() {
                "k_ps_inverse_z_transform" => one(c.inverse_z_transform),
                "k_ps_texcoord_basis" => one(c.texcoord_basis),
                "k_ps_attenuation_data" => one(c.attenuation_data),
                "k_ps_eye_position" => one(c.eye_position),
                "k_ps_window_pixel_bounds" => one(c.window_pixel_bounds),
                "k_ps_tint_color" => one(c.tint_color),
                "k_ps_tint_color2" => one(c.tint_color2),
                "k_ps_optical_depth_scale" => one(c.optical_depth_scale),
                "k_ps_sheet_fade_factors" => rows(&c.sheet_fade_factors),
                "k_ps_sheet_depths" => rows(&c.sheet_depths),
                "k_ps_texcoord_offsets" => rows(&c.texcoord_offsets),
                "k_ps_texcoord_x_scale" => rows(&c.texcoord_x_scale),
                "k_ps_texcoord_y_scale" => rows(&c.texcoord_y_scale),
                "k_ps_height_fade_scales" => rows(&c.height_fade_scales),
                "k_ps_height_fade_offset" => rows(&c.height_fade_offset),
                "k_ps_depth_fade_scales" => rows(&c.depth_fade_scales),
                "k_ps_depth_fade_offset" => rows(&c.depth_fade_offset),
                "k_ps_sheet_fade" => rows(&c.sheet_fade),
                "k_vs_z_epsilon" => one([v.z_epsilon; 4]),
                "k_vs_proj_to_world_relative" => MemberValue::Matrix(v.proj_to_world),
                name => match name.strip_prefix("k_ps_tex_coord_transform").and_then(|k| k.parse::<usize>().ok()) {
                    Some(k) => match c.tex_coord_transform.get(k) {
                        Some(t) => one(*t),
                        None => continue,
                    },
                    None => match h4_level_frame_value(&self.exposure, name) {
                        Some(value) => MemberValue::Value(value),
                        None => continue,
                    },
                },
            };
            write_member(&mut bytes, member, &value);
        }
        bytes
    }
}

impl MaterialPasses for H4PatchyPass {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| self.pass.clone())
    }

    /// The noise (wrap, bilinear), the depth (point), the buffers
    /// (bilinear, clamped); white for the rest.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if entry != self.entry {
            return Vec::new();
        }
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings
            .iter()
            .map(|binding| match binding.name.as_str() {
                name if name.contains("tex_noise") => self.noise.clone(),
                name if name.contains("scene_depth") => MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()),
                name if name.contains("patchy_buffer0") => MaterialTexture::frame(self.buffers[0], BILINEAR_CLAMP),
                name if name.contains("patchy_buffer1") => MaterialTexture::frame(self.buffers[1], BILINEAR_CLAMP),
                _ => constant_texture(binding.kind, [255; 4]),
            })
            .collect();
        share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = draw;
        if entry == self.entry { self.block() } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// Per BSP, its baked sun (direction, intensity).
pub type BspSuns = Vec<(u8, ([f32; 3], [f32; 3]))>;

/// The level's patchy fog: the engine's inputs, the atmosphere's palette
/// and clusters, the two passes on their quad, `c_patchy_fog`'s state.
pub struct H4PatchyFogLayer {
    pub level: Arc<Halo4PatchyFogLevel>,
    pub atmosphere: Halo4Atmosphere,
    /// Per BSP, each cluster's atmosphere palette entry, and its baked sun.
    pub atmosphere_index: Vec<(u8, Vec<Option<u16>>)>,
    pub suns: BspSuns,
    /// The screen quad (a scene instance) both passes draw on.
    pub quad: u32,
    pub prepass: Arc<H4PatchyPass>,
    pub apply: Arc<H4PatchyPass>,
    pub buffers: [TargetRef; 2],
    pub state: Mutex<Halo4PatchyFogState>,
}

impl H4PatchyFogLayer {
    /// The camera cluster's atmosphere palette entry.
    pub fn palette_entry(&self, cluster: Option<(u8, u16)>) -> Option<u16> {
        let (bsp, cluster) = cluster?;
        let (_, clusters) = self.atmosphere_index.iter().find(|(b, _)| *b == bsp)?;
        clusters.get(usize::from(cluster)).copied().flatten()
    }

    /// The view's constants (`None`: the fog does not draw for it).
    pub fn constants(&self, view: &View, cluster: Option<(u8, u16)>) -> Option<Halo4PatchyFogConstants> {
        let eye = RealPoint3d { x: view.position[0], y: view.position[1], z: view.position[2] };
        let sun = cluster.and_then(|(bsp, _)| self.suns.iter().find(|(b, _)| *b == bsp)).map(|(_, s)| *s);
        let blend = self.level.sample(&self.atmosphere, self.palette_entry(cluster), eye, sun);
        let parameters = self.level.parameters(&blend)?;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.evaluate(&parameters, &patchy_view(view), 0.0)
    }

    /// The two stages for `view`: pass 1 into the buffers, pass 2 onto the
    /// accumulation; none when the fog does not draw.
    pub fn stages(&self, view: View, cluster: Option<(u8, u16)>) -> Vec<StageDesc> {
        let Some(patchy) = self.constants(&view, cluster) else { return Vec::new() };
        let Some(proj_to_world) = proj_to_world_relative(&view) else { return Vec::new() };
        let constants = ViewConstants { patchy, z_epsilon: z_epsilon(&view), proj_to_world };
        self.prepass.set(constants);
        self.apply.set(constants);
        patchy_stages(view, self.quad, self.buffers)
    }
}

/// Pass 1 and 2 over `quad` from `view`.
pub fn patchy_stages(view: View, quad: u32, buffers: [TargetRef; 2]) -> Vec<StageDesc> {
    let visible = VisibleSet { instances: vec![(quad, 1.0)], objects: Vec::new() };
    let stage_view = Arc::new(StageView { view, visible: Some(visible), viewport: None });
    let select = Select { tags: DrawableTags::SCREEN, pass: PassFilter::All };
    vec![
        StageDesc {
            name: "patchy fog sheets",
            kind: StageKind::Draw,
            targets: TargetSet { color: buffers.to_vec(), depth: None, inputs: Vec::new() },
            select,
            entry: PATCHY_PREPASS,
            view: Some(stage_view.clone()),
            ..StageDesc::default()
        },
        StageDesc {
            name: "patchy fog",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            select,
            entry: PATCHY_APPLY,
            depth_read_only: true,
            view: Some(stage_view),
            ..StageDesc::default()
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use crate::core::hlsl::wgpu_tests::naga_check;

    fn level_view() -> View {
        crate::app::model_preview::next::camera::FreeCamera { fov_y: 1.0, ..Default::default() }.view([640, 360])
    }

    /// The level view's depth is `near / distance`: the inverse transform
    /// gives `1 / (y·d + w)` = the distance (the control: a GL-style `z`
    /// row would not), and the epsilon is the depth one unit ahead.
    #[test]
    fn the_view_reads_the_direct_depth() {
        let view = level_view();
        let v = patchy_view(&view);
        let p = view.position;
        let f = view.forward;
        for distance in [2.0f32, 10.0, 300.0] {
            let clip = view.clip([p[0] + distance * f[0], p[1] + distance * f[1], p[2] + distance * f[2]]);
            let d = clip[2] / clip[3];
            let back = 1.0 / (v.inverse_z[1] * d + v.inverse_z[3]);
            assert!((back - distance).abs() / distance < 1e-3, "{back} for {distance}");
        }
        assert!((z_epsilon(&view) - v.near).abs() < 1e-6, "depth one unit ahead is near / 1");
        assert!(v.inverse_z[1] > 0.0 && v.inverse_z[3] == 0.0);
        let row = proj_to_world_relative(&view).expect("an invertible view");
        // The quad's centre at the epsilon depth lies one unit ahead of the eye.
        let stored = [0.0, 0.0, z_epsilon(&view), 1.0];
        let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| row[r * 4 + c] * stored[c]).sum());
        let ahead = [out[0] / out[3], out[1] / out[3], out[2] / out[3]];
        assert!((0..3).all(|k| (ahead[k] - f[k]).abs() < 1e-3), "{ahead:?} vs {f:?}");
    }

    /// Pass 1 writes both quarter buffers without depth; pass 2 blends onto
    /// the accumulation with the depth tested (the control: pass 1 attaches
    /// no depth, pass 2 writes none).
    #[test]
    fn the_stages_follow_the_engine() {
        let buffers = [TargetRef::Frame(9), TargetRef::Frame(10)];
        let stages = patchy_stages(level_view(), 3, buffers);
        assert_eq!(stages.len(), 2);
        assert_eq!(stages[0].targets.color, buffers.to_vec());
        assert!(stages[0].targets.depth.is_none());
        assert_eq!((stages[1].targets.color.clone(), stages[1].targets.depth, stages[1].depth_read_only), (vec![TargetRef::Hdr], Some(TargetRef::Depth), true));
        assert!(!apply_state().depth_write && !prepass_state().depth_write);
        assert_ne!(apply_state().blend, prepass_state().blend, "only pass 2 blends");
        let targets = patchy_targets();
        assert_eq!(targets[0].size_at([1280, 720]), [320, 180]);
        assert_eq!((patchy_sampler_group("k_ps_sampler_tex_noise"), patchy_sampler_group("k_ps_sampler_tex_scene_depth"), patchy_sampler_group("k_ps_sampler_patchy_buffer1")), (0, 1, 2));
    }

    /// With `BLAM_TEST_H4EK`: explicit 56 is the kit's `patchy_fog`; both
    /// techniques translate, link and validate in naga, and their blocks
    /// carry the engine's members; a technique the file lacks is refused
    /// (the control).
    #[test]
    fn halo4_patchy_fog_passes_validate_in_naga() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_patchy_fog_passes_validate_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        let noise = constant_texture(crate::core::shader_interface::TextureKind::D2, [255; 4]);
        let buffers = [TargetRef::Frame(0), TargetRef::Frame(1)];
        for (entry, technique, wanted) in [(PATCHY_PREPASS, "albedo", "k_ps_texcoord_offsets"), (PATCHY_APPLY, "_default", "k_ps_depth_fade_scales")] {
            let pass = H4PatchyPass::new(&mut shaders, &source, entry, technique, noise.clone(), buffers).unwrap_or_else(|e| panic!("{technique}: {e}"));
            let members: Vec<&str> = pass.interface.block.as_ref().map(|b| b.members.iter().map(|m| m.name.as_str()).collect()).unwrap_or_default();
            eprintln!("NOTE patchy {technique}: {} block bytes, members {members:?}, textures {:?}", pass.block().len(), pass.interface.textures.iter().map(|t| t.name.clone()).collect::<Vec<_>>());
            assert!(members.contains(&wanted), "{technique} has no {wanted}");
            for stage in &pass.stages {
                let crate::app::model_preview::next::cache::shaders::StageSource::Glsl { source, fragment } = &stage.source else { continue };
                let kind = if *fragment { crate::core::hlsl::emit::Stage::Pixel } else { crate::core::hlsl::emit::Stage::Vertex };
                if let Err(e) = naga_check(source, kind) {
                    panic!("{technique}: {e}");
                }
            }
        }
        assert!(H4PatchyPass::new(&mut shaders, &source, PATCHY_APPLY, "no_such_technique", noise, buffers).is_err());
    }
}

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
//! (`get_projective_to_world_relative_to` the eye: the view's clip inverse
//! with no y turn, [`proj_to_world_relative`]).
//!
//! Where it draws: `queue_patchy_fog` (X `0x82B98498`) adds it to the sorted
//! transparents at `atgf.Transparent sort distance` ahead (1,500 wu in the
//! kit), so it sorts behind every transparent nearer than that: here its
//! sheets pass draws at `H4Slot::Transparents` and its apply in the sorted
//! transparents, on a quad of its own ([`H4PatchyFogLayer::sorted`]) whose
//! material sorts that far ahead of each view (`effects::sorted::ViewSorted`). The wind
//! scrolls by the live clock's step (`c_patchy_fog::frame_advance_all`'s `dt`,
//! [`H4PatchyFogLayer::advance`]); a still steps nothing.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere_fog_halo4::Halo4Atmosphere;
use blam_sim::sky_atm::patchy_fog_halo4::{Halo4PatchyFogConstants, Halo4PatchyFogLevel, Halo4PatchyFogState, Halo4PatchyView};
use blam_tags::math::RealPoint3d;

use super::decorators::{TechniqueRef, share_slot_samplers, translated_pass_by};
use super::fog::{fog_layout, view_inverse};
use super::level_frame::{BILINEAR_CLAMP, H4Exposure, h4_level_frame_value};
use super::shaders::H4Shaders;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
use crate::app::model_preview::h4::materials::shaders::h4_explicit_path;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render::render_transparents::ViewSorted;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_shade::interface::WgpuInterface;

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
/// less the eye (rows). `patchy_prepass_vs` takes `world_space` through it
/// from the quad's stored `position` (the view's clip as it is, as the
/// screen fog's apply: `fog::view_inverse`), not from `texcoord.zw`, so no
/// y turn: the turned matrix rebuilt each pixel at its mirrored row, and
/// the sheets' height fade took that row's height (the fog's density
/// followed the camera's pitch; `the_prepass_world_is_its_own_row`).
pub fn proj_to_world_relative(view: &View) -> Option<[f32; 16]> {
    let mut m = view_inverse(&view.view_projection())?;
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
                "k_ps_texcoord_y_scale" => rows(&renderer_y_scale(&c.texcoord_y_scale)),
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

/// `k_ps_texcoord_y_scale` for the renderer's rows. The shader's window
/// coordinate is `texcoord.zw = texcoord · (2, −2) + (−1, 1)`: y +1 where
/// the quad's v is 0. [`fog_quad`]'s v 0 lies on row 0, the pixel's own
/// row for the depth read (`the_apply_fades_into_the_depth_of_its_own_pixel`),
/// and the renderer keeps the top of the view at the last row (y turned
/// over, `view_transform_inverse`), so there y is −1 where the engine's is
/// +1. `calc_warp_offset` is odd in y, so negating the engine's y scale
/// samples each pixel's noise where the engine does
/// (`the_prepass_noise_is_upright`).
pub fn renderer_y_scale(engine: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    engine.map(|row| row.map(|v| -v))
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
    /// The apply's own quad (a scene instance tagged patchy fog, its part
    /// transparent), drawn by the sorted transparents from the frame's
    /// visible set ([`Self::add_visible`]).
    pub sorted: u32,
    /// The apply's material on that quad: `Transparent sort distance` ahead
    /// of each view, answering the sorted list's entry.
    pub sort: Arc<ViewSorted>,
    /// The clock's seconds not yet given to an evaluation
    /// (`c_patchy_fog::ms_dt`, [`Self::advance`]).
    pub pending_dt: Mutex<f32>,
}

impl H4PatchyFogLayer {
    /// The camera cluster's atmosphere palette entry.
    pub fn palette_entry(&self, cluster: Option<(u8, u16)>) -> Option<u16> {
        let (bsp, cluster) = cluster?;
        let (_, clusters) = self.atmosphere_index.iter().find(|(b, _)| *b == bsp)?;
        clusters.get(usize::from(cluster)).copied().flatten()
    }

    /// The live clock stepped `dt` seconds (`c_patchy_fog::frame_advance_all`):
    /// the next evaluation scrolls the wind by it.
    pub fn advance(&self, dt: f32) {
        if dt > 0.0 {
            *self.pending_dt.lock().unwrap_or_else(PoisonError::into_inner) += dt;
        }
    }

    /// The view's constants (`None`: the fog does not draw for it); takes
    /// the clock's pending step ([`Self::advance`]).
    pub fn constants(&self, view: &View, cluster: Option<(u8, u16)>) -> Option<Halo4PatchyFogConstants> {
        let eye = RealPoint3d { x: view.position[0], y: view.position[1], z: view.position[2] };
        let sun = cluster.and_then(|(bsp, _)| self.suns.iter().find(|(b, _)| *b == bsp)).map(|(_, s)| *s);
        let blend = self.level.sample(&self.atmosphere, self.palette_entry(cluster), eye, sun);
        let parameters = self.level.parameters(&blend)?;
        let dt = std::mem::take(&mut *self.pending_dt.lock().unwrap_or_else(PoisonError::into_inner));
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.evaluate(&parameters, &patchy_view(view), dt)
    }

    /// The stage for `view`: pass 1 into the buffers (pass 2 onto the
    /// accumulation is the sorted transparents', [`Self::sorted`]); none
    /// when the fog does not draw.
    pub fn stages(&self, view: View, cluster: Option<(u8, u16)>) -> Vec<StageDesc> {
        let constants = self.constants(&view, cluster).and_then(|patchy| Some(ViewConstants { patchy, z_epsilon: z_epsilon(&view), proj_to_world: proj_to_world_relative(&view)? }));
        self.sort.set_shown(constants.is_some());
        let Some(constants) = constants else { return Vec::new() };
        self.prepass.set(constants);
        self.apply.set(constants);
        self.sort.follow(&view);
        let mut stages = patchy_stages(view, self.quad, self.buffers);
        stages.truncate(1);
        stages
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
    use blam_shade::hlsl::naga_check::naga_check;

    fn level_view() -> View {
        blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() }.view([640, 360])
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

    /// `k_vs_proj_to_world_relative` takes a quad corner's stored position
    /// (the view's clip: [`fog_quad`]'s corner at stored y lies on the row
    /// holding clip y) at the epsilon depth to that pixel's own ray, above
    /// and below the axis: the height fade reads the pixel's own height. The
    /// control: the y-turned matrix the prepass had rebuilt the mirrored
    /// row's ray (the other side of the eye's height).
    #[test]
    fn the_prepass_world_is_its_own_row() {
        use super::super::fog::view_transform_inverse;
        let view = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() }.view([200, 100]);
        let m = proj_to_world_relative(&view).expect("an invertible view");
        let mut turned = view_transform_inverse(&view.view_projection()).expect("an invertible view");
        for row in 0..3 {
            for column in 0..4 {
                turned[row * 4 + column] -= view.position[row] * turned[12 + column];
            }
        }
        let back = |m: &[f32; 16], stored: [f32; 4]| -> [f32; 3] {
            let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[r * 4 + c] * stored[c]).sum());
            [out[0] / out[3], out[1] / out[3], out[2] / out[3]]
        };
        let (p, f) = (view.position, view.forward);
        for up in [0.6f32, -0.6] {
            let point = [p[0] + 4.0 * f[0] + 0.3, p[1] + 4.0 * f[1], p[2] + 4.0 * f[2] + up];
            let clip = view.clip(point);
            let stored = [clip[0] / clip[3], clip[1] / clip[3], z_epsilon(&view), 1.0];
            let ray = back(&m, stored);
            // One unit of view depth along the point's own ray.
            let depth: f32 = (0..3).map(|k| (point[k] - p[k]) * f[k]).sum();
            let wanted: [f32; 3] = std::array::from_fn(|k| (point[k] - p[k]) / depth);
            assert!((0..3).all(|k| (ray[k] - wanted[k]).abs() < 1e-2), "{ray:?} vs {wanted:?}");
            let mirrored = back(&turned, stored);
            assert!(mirrored[2].signum() != wanted[2].signum(), "the control lands on the other side of the axis: {mirrored:?}");
        }
    }

    /// The user's report (ca_sanctuary, H2AMP: the fog "moves wildly" as
    /// the camera only turns): per sheet, the noise coordinate the prepass
    /// gives a fixed world point (`patchy_prepass_ps`: the offsets and
    /// scales at the point's window position plus `calc_warp_offset`) after
    /// a turn in place (yaw, pitch, both) against before. The slip is that
    /// change over a screen-locked fog's (the turn unseen: the state's last
    /// view the new one); the engine damps the turn (0.87 sideways, 0.94 up)
    /// against its warp, so the slip is small, not 0. The control: the
    /// screen-locked fog's change is the point's own motion on the screen.
    #[test]
    fn turning_in_place_keeps_the_patchy_fog_on_the_world() {
        use blam_sim::sky_atm::patchy_fog_halo4::{Halo4PatchyFogState, Halo4PatchyParameters};
        let p = Halo4PatchyParameters {
            sheets: 8,
            inverse_repeat: 1.0 / 3.0,
            distance_between_sheets: 20.0,
            depth_fade_factor: 0.1,
            density: 1.0,
            tint: [1.0; 3],
            tint_inner: [0.0; 3],
            half_height: 100.0,
            full_height: -100.0,
            wind: [0.0; 3],
            wind_strength: None,
        };
        let camera = |yaw: f32, pitch: f32| {
            blam_sim::camera::flying_camera::FlyingCamera { position: RealPoint3d { x: -8.82, y: 18.21, z: 8.4 }, yaw, pitch, fov_y: 1.0, speed: 1.0 }.view([1476, 946])
        };
        let uv = |c: &Halo4PatchyFogConstants, j: usize, ndc: [f32; 2]| -> [f32; 2] {
            let t = [c.optical_depth_scale[2], c.optical_depth_scale[3]];
            let delta = [ndc[0] * t[0], ndc[1] * t[1]];
            let d2 = delta[0] * delta[0] + delta[1] * delta[1];
            let offset = d2 * -0.185 + d2 * d2 * -0.023;
            let s = [ndc[0] + delta[0] * offset / t[0], ndc[1] + delta[1] * offset / t[1]];
            let (row, at) = (j / 2, (j & 1) * 2);
            let lane = |k: usize| c.texcoord_offsets[row][at + k] + c.texcoord_x_scale[row][at + k] * s[0] + c.texcoord_y_scale[row][at + k] * s[1];
            [lane(0), lane(1)]
        };
        let ndc = |view: &View, point: [f32; 3]| {
            let c = view.clip(point);
            [c[0] / c[3], c[1] / c[3]]
        };
        let distance = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
        let start = (0.4f32, -0.1f32);
        for (yaw, pitch) in [(0.55f32, -0.1f32), (0.4, 0.05), (0.52, 0.02)] {
            let (va, vb) = (camera(start.0, start.1), camera(yaw, pitch));
            let point: [f32; 3] = std::array::from_fn(|k| vb.position[k] + 60.0 * vb.forward[k]);
            let mut state = Halo4PatchyFogState::default();
            state.evaluate(&p, &patchy_view(&va), 0.0).expect("the fog draws");
            let before = state.evaluate(&p, &patchy_view(&va), 0.0).expect("the fog draws");
            let mut unseen = state.clone();
            let after = state.evaluate(&p, &patchy_view(&vb), 0.0).expect("the fog draws");
            let b = patchy_view(&vb);
            (unseen.last_eye, unseen.last_forward, unseen.last_up) = (b.eye, b.forward, b.up);
            let locked = unseen.evaluate(&p, &b, 0.0).expect("the fog draws");
            for j in 0..8 {
                let was = uv(&before, j, ndc(&va, point));
                let riding = distance(uv(&locked, j, ndc(&vb, point)), was);
                let slip = distance(uv(&after, j, ndc(&vb, point)), was) / riding;
                println!("turn to ({yaw}, {pitch}) sheet {j}: slip {slip:.3} of the screen-locked change {riding:.4}");
                assert!(riding > 1e-3, "the control: the turn moves the point on the screen");
                assert!(slip < 0.25, "sheet {j}: the noise at the world point slipped {slip:.3} of a screen-locked fog's change");
            }
        }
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

    /// With `BLAM_TEST_H4EK`: the translated apply (explicit 56,
    /// `_default`) over a box 5 units ahead in the top of the view and a
    /// wall 200 off, the sheets 10 to 80 units out and the buffers white:
    /// the depth fade leaves the box (in front of every sheet) as it was
    /// and fogs the wall rows that mirror it. The must-fail control, the
    /// quad's texcoord v turned over: the depth is read from the mirrored
    /// row, so the box is fogged and the mirrored wall is not.
    #[test]
    fn the_apply_fades_into_the_depth_of_its_own_pixel() {
        use super::super::fog::fog_quad;
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::Gpu;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::rasterizer::read_back_rgba8;
        use blam_sim::math::bounds::Aabb;
        use blam_sim::math::bounds::IDENTITY_TRANSFORM;
        use blam_sim::visibility::visibility_collection::FadeRange;
        use blam_render::render::render_instance::Instance;
        use blam_render::render::render_instance::InstanceLighting;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render_methods::render_method_submit::MaterialId;
        use blam_render::render::render_mesh::MeshDesc;
        use blam_render::render::render_mesh::MeshEntry;
        use blam_render::render::render_mesh::MeshId;
        use blam_render::render::render_mesh::MeshPart;
        use blam_render::render::render_mesh::PartKind;
        use blam_render::render::render_instance::PickId;
        use blam_render::render::render_scene::Scene;
        use blam_render::render::render_mesh::VertexLayout;
        use blam_render::render::render_stages::ClearValues;
        use blam_render::render::render_plain as plain;
        use blam_render::render::render_plain::PlainColour;
        use blam_render::render::render_plain::PlainMaterial;
        use blam_render::render::render_plain::plain_frame;
        use blam_render::render::FrameDesc;
        use blam_render::render::run_frame;

        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("the_apply_fades_into_the_depth_of_its_own_pixel: kit skipped (no Halo 4 kit)");
            return;
        };
        let Ok(gpu) = Gpu::windowless() else {
            println!("SKIPPED: no windowless adapter");
            return;
        };
        const SIZE: [u32; 2] = [64, 36];
        let view = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() }.view(SIZE);
        // A rectangle across x = `x`, y in ±`half_y`, z in `z`, both windings.
        let rect = |material: u32, x: f32, half_y: f32, z: [f32; 2]| -> MeshEntry {
            let corners = [[x, -half_y, z[0]], [x, half_y, z[0]], [x, half_y, z[1]], [x, -half_y, z[1]]];
            let mut bytes = Vec::new();
            for p in corners {
                for v in [p[0], p[1], p[2], 0.0, 0.0, 0.0, 0.0, 0.0] {
                    bytes.extend_from_slice(&f32::to_le_bytes(v));
                }
            }
            MeshEntry {
                desc: MeshDesc {
                    layout: VertexLayout::plain(),
                    vertices: Arc::from(bytes),
                    indices: Arc::from(vec![0u32, 1, 2, 0, 2, 3, 2, 1, 0, 3, 2, 0]),
                    parts: vec![MeshPart { index_start: 0, index_count: 12, material: MaterialId(material), kind: PartKind::Opaque, sort: None }],
                    streams: Vec::new(),
                    bounds: Aabb::from_points(corners),
                },
            }
        };
        let placed = |mesh: u32, tags: DrawableTags| Instance {
            mesh: MeshId(mesh),
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags,
            pick: PickId(mesh + 1),
        };
        let buffers = [TargetRef::Frame(0), TargetRef::Frame(1)];
        let mut shaders = H4Shaders::new(&source);
        let mut shoot = |fog: Option<bool>| -> Vec<u8> {
            let mut scene = Scene::default();
            scene.materials.push(MaterialEntry { passes: Arc::new(PlainMaterial::new([0.0, 1.0, 0.0, 1.0])) });
            scene.materials.push(MaterialEntry { passes: Arc::new(PlainMaterial::new([0.0, 0.0, 1.0, 1.0])) });
            scene.meshes.push(rect(0, 5.0, 2.0, [1.0, 3.0]));
            scene.meshes.push(rect(1, 200.0, 300.0, [-300.0, 300.0]));
            scene.instances.push(placed(0, DrawableTags::STRUCTURE));
            scene.instances.push(placed(1, DrawableTags::STRUCTURE));
            let clear = StageDesc {
                name: "clear",
                targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: Some(0.0), stencil: Some(0) }),
                ..StageDesc::default()
            };
            let white = StageDesc {
                name: "white buffers",
                targets: TargetSet { color: buffers.to_vec(), depth: None, inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([1.0; 4]), depth: None, stencil: None }),
                ..StageDesc::default()
            };
            let opaque = StageDesc {
                name: "opaque",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                select: Select { tags: DrawableTags::STRUCTURE, pass: PassFilter::All },
                entry: plain::MATERIAL,
                ..StageDesc::default()
            };
            let mut stages = vec![clear, white, opaque];
            if let Some(turned) = fog {
                let noise = constant_texture(blam_shade::interface::TextureKind::D2, [255; 4]);
                let pass = H4PatchyPass::new(&mut shaders, &source, PATCHY_APPLY, "_default", noise, buffers).expect("the apply translates");
                let mut patchy = Halo4PatchyFogConstants { inverse_z_transform: patchy_view(&view).inverse_z, ..Default::default() };
                patchy.tint_color = [1.0, 0.0, 0.0, 0.0];
                patchy.tint_color2 = [1.0, 0.0, 0.0, 1.0];
                patchy.optical_depth_scale = [-10.0, 1.0, 1.0, 1.0];
                for m in 0..8 {
                    patchy.depth_fade_scales[m / 4][m % 4] = 1.0;
                    patchy.depth_fade_offset[m / 4][m % 4] = -(10.0 + 10.0 * m as f32);
                }
                pass.set(ViewConstants { patchy, z_epsilon: z_epsilon(&view), proj_to_world: proj_to_world_relative(&view).expect("invertible") });
                scene.materials.push(MaterialEntry { passes: Arc::new(pass) });
                let mut quad = fog_quad(&[MaterialId(2)]);
                if turned {
                    // v at byte 12 of each 32-byte vertex.
                    let mut bytes = quad.vertices.to_vec();
                    for vertex in bytes.chunks_mut(32) {
                        let v = f32::from_le_bytes(vertex[12..16].try_into().unwrap());
                        vertex[12..16].copy_from_slice(&(1.0 - v).to_le_bytes());
                    }
                    quad.vertices = Arc::from(bytes);
                }
                scene.meshes.push(MeshEntry { desc: quad });
                scene.instances.push(placed(2, DrawableTags::SCREEN));
                stages.push(patchy_stages(view, 2, buffers).remove(1));
            }
            stages.push(plain_frame(PlainColour::Material, false).stages.pop().expect("the encode"));
            let target = |name| TargetDesc { name, format: wgpu::TextureFormat::Rgba8Unorm, size: None };
            let frame = FrameDesc { targets: vec![target("buffer0"), target("buffer1")], stages, ..FrameDesc::default() };
            let targets = SceneTargets::new(&gpu, SIZE);
            let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
            let visible = VisibleSet { instances: vec![(0, 1.0), (1, 1.0)], objects: Vec::new() };
            for _ in 0..100 {
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                let stats = run_frame(&gpu, &frame, &scene, &visible, &mut caches, &view, &mut encoder, &targets);
                gpu.queue.submit([encoder.finish()]);
                assert!(stats.errors.is_empty() && stats.pipelines_failed == 0, "{:?}", stats.errors);
                if stats.draws_waiting == 0 {
                    gpu.wait_idle();
                    return read_back_rgba8(&gpu, &targets.ldr);
                }
                caches.pipelines.wait_idle();
            }
            panic!("the frame never drew");
        };
        let clear = shoot(None);
        let [w, h] = SIZE.map(|n| n as usize);
        let at = |p: &[u8], i: usize| [p[i * 4], p[i * 4 + 1], p[i * 4 + 2]];
        let green = |c: [u8; 3]| c[1] > 150 && c[0] < 100 && c[2] < 100;
        let box_pixels: Vec<usize> = (0..w * h).filter(|&i| green(at(&clear, i))).collect();
        let mirrored: Vec<usize> = box_pixels.iter().map(|&i| (h - 1 - i / w) * w + i % w).filter(|&m| !green(at(&clear, m))).collect();
        assert!(box_pixels.len() > 100 && mirrored.len() * 10 >= box_pixels.len() * 9, "the box sits in one half: {} {}", box_pixels.len(), mirrored.len());
        let changed = |p: &[u8], set: &[usize]| set.iter().filter(|&&i| (0..3).any(|k| at(p, i)[k].abs_diff(at(&clear, i)[k]) > 30)).count();
        let ours = shoot(Some(false));
        let turned = shoot(Some(true));
        let (ours_box, ours_wall, turned_box, turned_wall) = (changed(&ours, &box_pixels), changed(&ours, &mirrored), changed(&turned, &box_pixels), changed(&turned, &mirrored));
        println!(
            "box {} px, its mirror {} px; fogged over the box / mirror: fog_quad {ours_box} / {ours_wall}, v turned {turned_box} / {turned_wall}",
            box_pixels.len(),
            mirrored.len()
        );
        assert!(ours_box * 100 <= box_pixels.len(), "the box in front of every sheet stays clear");
        assert!(ours_wall * 10 >= mirrored.len() * 9, "the wall behind the sheets is fogged");
        assert!(turned_box * 10 >= box_pixels.len() * 9 && turned_wall * 100 <= mirrored.len(), "the control reads the mirrored row's depth");
    }

    /// With `BLAM_TEST_H4EK`: the translated prepass (explicit 56,
    /// `albedo`) samples a two-row noise at `v = 0.5 + 0.25 · y` from its
    /// window y. With the block's y scale ([`renderer_y_scale`]) the top row
    /// of the view (the last row: the renderer turns y over) reads what the
    /// engine's +1 there reads: the lower row, the picture of a uniform 200
    /// noise. The must-fail control, the engine's y scale written as is:
    /// the top row reads the upper row (the uniform 50 picture).
    #[test]
    fn the_prepass_noise_is_upright() {
        use blam_render::cache::texture_cache::OwnedTexture;
        use blam_render::cache::texture_cache::TextureKey;
        use blam_render::cache::texture_cache::TextureSource;
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::Gpu;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::rasterizer::TextureKind;
        use blam_render::rasterizer::read_back_rgba8;
        use blam_sim::visibility::visibility_collection::FadeRange;
        use blam_render::render::render_instance::Instance;
        use blam_render::render::render_instance::InstanceLighting;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render_methods::render_method_submit::MaterialId;
        use blam_render::render::render_mesh::MeshEntry;
        use blam_render::render::render_mesh::MeshId;
        use blam_render::render::render_instance::PickId;
        use blam_render::render::render_scene::Scene;
        use blam_render::render::FrameDesc;
        use blam_render::render::run_frame;
        use super::super::fog::fog_quad;
        use blam_tags::bitmap::SubresourceOrder;

        struct Rows([u8; 2]);
        impl TextureSource for Rows {
            fn load(&self) -> Result<OwnedTexture, String> {
                let [a, b] = self.0;
                Ok(OwnedTexture::Raw {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    kind: TextureKind::D2,
                    width: 1,
                    height: 2,
                    mips: 1,
                    order: SubresourceOrder::ChainMajor,
                    bytes: vec![a, a, a, 255, b, b, b, 255],
                })
            }
        }
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("the_prepass_noise_is_upright: kit skipped (no Halo 4 kit)");
            return;
        };
        let Ok(gpu) = Gpu::windowless() else {
            println!("SKIPPED: no windowless adapter");
            return;
        };
        const SIZE: [u32; 2] = [32, 16];
        let view = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() }.view(SIZE);
        let mut shaders = H4Shaders::new(&source);
        let top_row = |rows: [u8; 2], y_scale: [[f32; 4]; 4], shaders: &mut H4Shaders| -> Vec<u8> {
            let noise = MaterialTexture { key: TextureKey::new(&format!("test\\rows {rows:?}"), 0), sampler: SamplerState::point_clamp(), source: Arc::new(Rows(rows)) };
            let pass = H4PatchyPass::new(shaders, &source, PATCHY_PREPASS, "albedo", noise, [TargetRef::Ldr, TargetRef::Frame(0)]).expect("the prepass translates");
            let patchy = Halo4PatchyFogConstants {
                texcoord_offsets: [[0.5; 4]; 4],
                texcoord_y_scale: y_scale,
                // The warp's tangents (`zw`): 0 would divide 0 by 0.
                optical_depth_scale: [0.0, 1.0, 0.5, 0.5],
                height_fade_offset: [[1.0; 4]; 2],
                sheet_fade_factors: [[1.0; 4]; 2],
                sheet_fade: [[1.0; 4]; 2],
                depth_fade_offset: [[1.0; 4]; 2],
                ..Default::default()
            };
            pass.set(ViewConstants { patchy, z_epsilon: z_epsilon(&view), proj_to_world: proj_to_world_relative(&view).expect("invertible") });
            let mut scene = Scene::default();
            scene.materials.push(MaterialEntry { passes: Arc::new(pass) });
            scene.meshes.push(MeshEntry { desc: fog_quad(&[MaterialId(0)]) });
            scene.instances.push(Instance {
                mesh: MeshId(0),
                transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: DrawableTags::SCREEN,
                pick: PickId(1),
            });
            let mut stages = patchy_stages(view, 0, [TargetRef::Ldr, TargetRef::Frame(0)]);
            stages.truncate(1);
            let frame = FrameDesc { targets: vec![TargetDesc { name: "probe second", format: wgpu::TextureFormat::Rgba8Unorm, size: None }], stages, ..FrameDesc::default() };
            let targets = SceneTargets::new(&gpu, SIZE);
            let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
            let visible = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
            for _ in 0..100 {
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                let stats = run_frame(&gpu, &frame, &scene, &visible, &mut caches, &view, &mut encoder, &targets);
                gpu.queue.submit([encoder.finish()]);
                assert!(stats.errors.is_empty() && stats.pipelines_failed == 0, "{:?}", stats.errors);
                if stats.draws_waiting == 0 {
                    assert_eq!(stats.draws, 1, "the prepass drew");
                    gpu.wait_idle();
                    let picture = read_back_rgba8(&gpu, &targets.ldr);
                    let row = (SIZE[1] - 1) as usize * SIZE[0] as usize * 4;
                    return picture[row..row + SIZE[0] as usize * 4].chunks(4).map(|p| p[0]).collect();
                }
                caches.pipelines.wait_idle();
            }
            panic!("the prepass never drew");
        };
        let engine = [[0.0, 0.25, 0.0, 0.25]; 4];
        // `top_row` writes its y scale through the block, which turns it:
        // the engine's constants give ours; pre-turned, the shader sees the
        // engine's sign unchanged (the control).
        let ours = top_row([50, 200], engine, &mut shaders);
        let control = top_row([50, 200], renderer_y_scale(&engine), &mut shaders);
        let low = top_row([200, 200], engine, &mut shaders);
        let high = top_row([50, 50], engine, &mut shaders);
        println!("top of the view: ours {:?}, the engine's sign {:?}, uniform 200 {:?}, uniform 50 {:?}", &ours[..4], &control[..4], &low[..4], &high[..4]);
        assert_ne!(low, high, "the noise reaches the picture");
        assert_eq!(ours, low, "the top of the view reads the engine's lower row");
        assert_eq!(control, high, "the control reads the upper row");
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
        let noise = constant_texture(blam_shade::interface::TextureKind::D2, [255; 4]);
        let buffers = [TargetRef::Frame(0), TargetRef::Frame(1)];
        for (entry, technique, wanted) in [(PATCHY_PREPASS, "albedo", "k_ps_texcoord_offsets"), (PATCHY_APPLY, "_default", "k_ps_depth_fade_scales")] {
            let pass = H4PatchyPass::new(&mut shaders, &source, entry, technique, noise.clone(), buffers).unwrap_or_else(|e| panic!("{technique}: {e}"));
            let members: Vec<&str> = pass.interface.block.as_ref().map(|b| b.members.iter().map(|m| m.name.as_str()).collect()).unwrap_or_default();
            eprintln!("NOTE patchy {technique}: {} block bytes, members {members:?}, textures {:?}", pass.block().len(), pass.interface.textures.iter().map(|t| t.name.clone()).collect::<Vec<_>>());
            assert!(members.contains(&wanted), "{technique} has no {wanted}");
            for stage in &pass.stages {
                let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Glsl { source, fragment } = &stage.source else { continue };
                let kind = if *fragment { blam_shade::hlsl::emit::Stage::Pixel } else { blam_shade::hlsl::emit::Stage::Vertex };
                if let Err(e) = naga_check(source, kind) {
                    panic!("{technique}: {e}");
                }
            }
        }
        assert!(H4PatchyPass::new(&mut shaders, &source, PATCHY_APPLY, "no_such_technique", noise, buffers).is_err());
    }
}

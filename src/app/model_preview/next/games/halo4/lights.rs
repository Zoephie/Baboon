//! Halo 4's Dynamic `stli` lights on the wgpu renderer: stage 13's
//! screen-space lights (`RenderScreenspaceLights` X 0x829E62C0 / M
//! 0x1408DECA0, `MidnightLightParfait::Render` X 0x82A0A3F0) over the
//! G-buffer after static lighting, so structure and objects alike take them.
//!
//! Each light is the GL preview's `H4LitLight` (`h4::light_pass`): explicit
//! shader 187 `gobo_specular` (artistic) or 204 `pointphysicallycorrect`
//! (physically correct), technique by place (`MAKE_SS_LIGHT_TECHNIQUE`: spot
//! 4, specular 8), its `tiny_position` pixel stage over the whole picture,
//! `ps_screen_space_light_constants` from `RenderSSLightInternal`
//! (`H4LitLight::constants`), added (`ONE, ONE`), or taken away where its
//! colour is negative. The game bounds each with a stencilled volume
//! (explicit 52); its falloff reaches zero inside it, so the whole picture is
//! the same [inferred, as the GL preview's].
//!
//! From H4-A's `Halo4DynamicLight` (`light_new_unattached`, M 0x140E5F960):
//! physically correct unless the definition is Artistic; a spot by type
//! (`Area` and `Sun` already Points); colour × intensity at age 0; the
//! attenuation start and end; the cone angles, whole, degrees → radians.
//! Specular and diffuse are the definition's `Specular Contribution` and
//! `Diffuse Contribution` (H4-A: def +198 / +199 → light datum +95 / +96,
//! `MidnightLightFromDefinition` M 0x1408DD5A0), 1 or 0. The technique is
//! H4-A's `screen_space_technique()` (gobo·1 + shadow·2 + spot·4 +
//! specular·8, the same function); the shadow bit only where the light has
//! its map ([`shadowed_technique`]: `super::light_shadows`, which draws a
//! shadowed spot on its own quad after its map, and fills
//! `ps_screen_space_light_constants[10..14]`, the Poisson taps and
//! `ps_shadow_depth_map`). Forward spots are `super::forward_lights'`.
//!
//! # Gobos (`RenderSpotlight` X `0x83ADEC20`, screen-space branch)
//!
//! A spot naming a gobo bitmap (datum +160) binds image `frame mod count`
//! (datum +192, 0 at creation: image 0) at sampler 4 (`gobo_sampler`)
//! through `setup_gobo_sampler` (X `0x83AE3158`): `Tile Behavior` Clamp →
//! clamp, Repeat → wrap, Mirror → mirror, filter trilinear (Ares'
//! `e_sampler_address_mode` / `e_sampler_filter_mode` numbering). A gobo
//! whose tag does not resolve is no gobo (the datum's index is −1), so the
//! bit drops. The pixel stage (`gobo_specular.fx`) multiplies the light by
//! `gobo.rgb` at `(r.y, r.x) / r.z`, `r = mul(float4(light→pixel, 1),
//! rows 7–9)`; the rows are [`gobo_rows`] (`BuildGoboRotationMatrix` X
//! `0x83AE1508` over the spot's matrix with its up turned by the gobo
//! rotation). The GL preview's rows (`H4LitLight::constants`) leave out the
//! rotation, aspect, repeat and offset; they are replaced here.
//!
//! The pixel stage rebuilds the world point from the pixel and the depth
//! through the matrix in the constants' first four registers. The GL
//! preview's (`screen_to_relative_world`) is GL's: y up, depth `2z − 1`.
//! Here it is the level picture's: every gen3+ stage turns its clip y
//! (`patch_stage`, B-2's convention, as Reach's `view_xform_inverse` and
//! the objects' `object_pixel_to_relative_world` read it), so pixel row `y`
//! holds clip `y / w = 2y/h − 1`; and the level view's direct reversed depth
//! (`z` as stored). Read unturned (`1 − 2y/h`), each pixel took the depth of
//! its own row and the direction of the mirrored row: points behind a spot
//! were rebuilt inside its cone and read its shadow map wherever the
//! mirrored ray fell (H4-LSHAPE, z11_valhalla's entrance light: bright
//! blocks with straight edges on the floor decals and lower walls that
//! moved with the camera).

use std::sync::Arc;

use blam_sim::structures::structure_lighting_info_halo4::{Halo4DynamicLight, Halo4GoboTile, Halo4LightType};

use super::level_frame::{H4Bitmap, H4Exposure, h4_level_frame_value};
use super::materials::{normal_axis, write_mat3, ALBEDO_TARGET, NORMAL_TARGET};
use super::shaders::H4Shaders;
use blam_sim::math::real_math::Rows;
use blam_sim::math::real_math::rows4_inverse;
use blam_sim::math::real_math::rows_product;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_sim::objects::object_lights_halo4::H4LitLight;
use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
use crate::app::model_preview::h4::materials::shaders::h4_explicit_path;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo2::screen::screen_layout;
use blam_render::render::views::render_player_view::BitmapSource;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::camera_matrices;
use blam_render::render_methods::render_method_submit::patch_stage;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_shade::hlsl::emit::{Backend, Stage, TranslateOptions, translate};
use blam_shade::interface::WgpuInterface;
use blam_sim::math::real_math::cross as cross3;
use blam_sim::math::real_math::dot as dot3;

/// The lights stage's entry.
pub const LIGHT: EntryName = EntryName("halo4_screen_light");

/// `rasterizer_globals`' explicit shaders the lights draw with
/// (`h4::lights`' `GOBO_SPECULAR` and `POINT_PHYSICALLY_CORRECT`).
pub const GOBO_SPECULAR: usize = 187;
pub const POINT_PHYSICALLY_CORRECT: usize = 204;

/// `light_color_too_dark` (X360 0x829ECEE8).
const SMALLEST: f32 = 1e-4;

/// H4-A's Dynamic light as the GL preview's lit light (see the module
/// doc); `None` for a forward light or one too dark to draw. A spot takes
/// this pass unless it draws forward (`RenderSpotlight` X `0x83ADEC20`:
/// screen-space or not artistic; `super::forward_lights::draws_forward`).
pub fn dynamic_lit_light(light: &Halo4DynamicLight) -> Option<H4LitLight> {
    let screen = light.screen_space || (light.light_type == Halo4LightType::Spot && !super::forward_lights::draws_forward(light));
    if !screen || light.colour.iter().map(|c| c.abs()).sum::<f32>() <= SMALLEST {
        return None;
    }
    let definition = &light.definition;
    Some(H4LitLight {
        physical: !definition.artistic,
        spot: light.light_type == Halo4LightType::Spot,
        specular: if definition.specular { 1.0 } else { 0.0 },
        diffuse: if definition.diffuse { 1.0 } else { 0.0 },
        position: light.position,
        forward: light.forward,
        up: light.up,
        color: light.colour,
        start: definition.attenuation_start,
        end: definition.attenuation_end,
        outer: definition.outer_cone.to_radians(),
        inner: definition.inner_cone.to_radians(),
    })
}

/// The technique a Dynamic light draws with when it has no shadow map:
/// [`shadowed_technique`] without one.
#[cfg(test)]
pub fn drawn_technique(light: &Halo4DynamicLight, gobo: bool) -> usize {
    shadowed_technique(light, gobo, false)
}

/// The technique a Dynamic light draws with here: H4-A's
/// `screen_space_technique()` less the gobo bit (1) unless `gobo` (its
/// bitmap was found: see [`H4Gobo::of`]) and less the shadow bit (2) unless
/// `shadow` (its map is drawn: `super::light_shadows::H4LightShadow::of`).
pub fn shadowed_technique(light: &Halo4DynamicLight, gobo: bool, shadow: bool) -> usize {
    let mask = 0b1100 | u8::from(gobo) | (u8::from(shadow) << 1);
    usize::from(light.screen_space_technique() & mask)
}

/// `rotate_vector_about_axis` (X `0x82ADACC0`): `v` turned about the unit
/// `axis` by the angle of `sine`, `cosine`: `c·v + (1 − c)(v·k)k − s(v × k)`.
pub fn rotate_about_axis(v: [f32; 3], axis: [f32; 3], sine: f32, cosine: f32) -> [f32; 3] {
    let along = (1.0 - cosine) * dot3(v, axis);
    let across = cross3(v, axis);
    std::array::from_fn(|k| cosine * v[k] + along * axis[k] - sine * across[k])
}

/// The gobo rows (`ps_screen_space_light_constants[7..10]`) of a
/// screen-space spot (`RenderSpotlight` X `0x83ADEC20` builds the spot's
/// matrix, `RenderSSLightInternal` X `0x83AE2910` passes it to
/// `BuildGoboRotationMatrix` X `0x83AE1508`):
///
/// - up `U` = the light's up turned about its forward `F` by the gobo
///   rotation (datum +164), left `L = U × F`;
/// - `cot = 1 / tan(outer cone / 2)` (datum +108, the whole angle);
/// - `x = cot · 1 · aspect · repeat x` (the 1 is the spot geometry's +8,
///   `MidnightLightBuildRenderGeometry`), `y = cot · repeat y`;
/// - rows `(½(F − U·x), offset x)`, `(½(F − L·y), offset y)`, `(F, 0)`.
pub fn gobo_rows(light: &Halo4DynamicLight) -> [[f32; 4]; 3] {
    let gobo = &light.definition.gobo_placement;
    let forward = light.forward;
    let up = rotate_about_axis(light.up, forward, gobo.rotation.sin(), gobo.rotation.cos());
    let left = cross3(up, forward);
    let cot = 1.0 / (light.definition.outer_cone.to_radians() * 0.5).tan();
    let x = cot * gobo.aspect * gobo.repeat[0];
    let y = cot * gobo.repeat[1];
    let row = |side: [f32; 3], by: f32, w: f32| [0.5 * (forward[0] - side[0] * by), 0.5 * (forward[1] - side[1] * by), 0.5 * (forward[2] - side[2] * by), w];
    [row(up, x, gobo.offset[0]), row(left, y, gobo.offset[1]), [forward[0], forward[1], forward[2], 0.0]]
}

/// A spot's gobo: its bitmap's image 0 under the tile behaviour's sampler,
/// its rows, and the switch a test turns it off with.
#[derive(Clone)]
pub struct H4Gobo {
    pub texture: MaterialTexture,
    pub rows: [[f32; 4]; 3],
    /// The spot's place and axis (where a camera frames it).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub position: [f32; 3],
    #[allow(dead_code)]
    pub forward: [f32; 3],
    /// On by default. Off, the gobo binds white: the light then draws as it
    /// would without one (`gobo.rgb` = 1), the gates' "without" picture.
    pub shown: Arc<std::sync::atomic::AtomicBool>,
}

impl H4Gobo {
    /// The gobo of `light` when it is a spot naming a bitmap that `exists`
    /// (the tag on disk); else none, as the game's −1 index.
    pub fn of(light: &Halo4DynamicLight, source: &crate::core::source::TagSource, exists: impl Fn(&str) -> bool) -> Option<H4Gobo> {
        if light.light_type != Halo4LightType::Spot {
            return None;
        }
        let gobo = light.definition.gobo.as_ref()?;
        if !exists(gobo.path.as_str()) {
            return None;
        }
        let address = match light.definition.gobo_placement.tile {
            Halo4GoboTile::Clamp => wgpu::AddressMode::ClampToEdge,
            Halo4GoboTile::Repeat => wgpu::AddressMode::Repeat,
            Halo4GoboTile::Mirror => wgpu::AddressMode::MirrorRepeat,
        };
        let sampler = SamplerState { address: [address; 3], filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] };
        let bitmap = BitmapSource { source: source.clone(), path: gobo.path.clone(), image: 0, kind: blam_shade::interface::TextureKind::D2 };
        Some(H4Gobo {
            texture: H4Bitmap(bitmap).texture(sampler),
            rows: gobo_rows(light),
            position: light.position,
            forward: light.forward,
            shown: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        })
    }
}

/// The matrix taking `(pixel x, pixel y, stored depth, 1)` to the world less
/// `origin`, for the level picture's turned rows (see the module doc).
/// `view_projection` is the level view's (columns, as
/// `View::view_projection` gives them).
#[cfg(test)]
pub fn wgpu_pixel_to_relative_world(view_projection: &[[f32; 4]; 4], size: [u32; 2], origin: [f32; 3]) -> Option<Rows<4>> {
    pixel_to_relative_world(view_projection, size, origin, true)
}

/// [`wgpu_pixel_to_relative_world`], or with `turned` false the defect's
/// unturned rows (`1 − 2y/h`): the gates' control only.
pub fn pixel_to_relative_world(view_projection: &[[f32; 4]; 4], size: [u32; 2], origin: [f32; 3], turned: bool) -> Option<Rows<4>> {
    let clip: Rows<4> = std::array::from_fn(|row| std::array::from_fn(|column| view_projection[column][row]));
    let [width, height] = size.map(|side| side.max(1) as f32);
    let rows = if turned { [0.0, 2.0 / height, 0.0, -1.0] } else { [0.0, -2.0 / height, 0.0, 1.0] };
    let pixel_to_ndc: Rows<4> = [[2.0 / width, 0.0, 0.0, -1.0], rows, [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let [x, y, z] = origin;
    let translate: Rows<4> = [[1.0, 0.0, 0.0, -x], [0.0, 1.0, 0.0, -y], [0.0, 0.0, 1.0, -z], [0.0, 0.0, 0.0, 1.0]];
    Some(rows_product(translate, rows_product(rows4_inverse(&clip)?, pixel_to_ndc)))
}

/// The lights' vertex stage: the screen quad's corner at `(2c.x − 1,
/// 1 − 2c.y)`, at the far plane (reversed depth's 0).
pub fn light_vertex_stage() -> ShaderStage {
    let source = r#"
@vertex
fn vs_h4_screen_light(@location(0) corner: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(2.0 * corner.x - 1.0, 1.0 - 2.0 * corner.y, 0.0, 1.0);
}
"#;
    ShaderStage { label: "halo4 screen light vertex", source: StageSource::Wgsl(Arc::from(source)), entry: "vs_h4_screen_light".to_owned() }
}

/// The additive state (`ONE, ONE`), or reverse-subtract for a light that
/// takes away; no depth, no culling.
fn light_state(subtract: bool) -> PassState {
    let component = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: if subtract { wgpu::BlendOperation::ReverseSubtract } else { wgpu::BlendOperation::Add },
    };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: component, alpha: component })); 4],
        depth_write: false,
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The sampler slot a screen light's texture shares: the G-buffer, depth
/// and the light's shadow map (point, clamped) 0, the gobo its own 2 (its
/// tile behaviour's), the rest (white constants) 1.
pub fn light_sampler_group(name: &str) -> u32 {
    match name {
        "depth_samplerTexture" | "albedo_samplerTexture" | "normal_samplerTexture" => 0,
        name if name.starts_with("ps_shadow_depth_map") => 0,
        "gobo_samplerTexture" => 2,
        _ => 1,
    }
}

/// One technique's pixel stage of explicit shader `index`, translated with
/// the wgpu back end and patched for the renderer (the header in its block).
pub fn light_pixel_stage(shaders: &mut H4Shaders, reader_source: &crate::core::source::TagSource, index: usize, technique: usize) -> Result<(ShaderStage, Arc<WgpuInterface>), String> {
    let reader = crate::app::model_preview::load::TagReader::new(reader_source);
    let path = h4_explicit_path(&reader, index, ExplicitStage::Pixel)?;
    // Kept on disk between runs (TAG-LOAD step 3): read back, the shader is
    // not parsed.
    let translated = shaders.kept(&[&path], &format!("light pixel|{technique}"), |shaders| {
        let program = shaders.program(&path)?;
        let found = program.techniques.get(technique).ok_or_else(|| format!("{path}: no technique {technique}"))?;
        let (_, passes) = found.passes.iter().find(|(name, _)| &**name == "tiny_position").ok_or_else(|| format!("{path}: no tiny_position pass"))?;
        let shader = passes.iter().find(|shader| &*shader.stage == "ps").ok_or_else(|| format!("{path}: no pixel shader"))?;
        // Textures share sampler slots: the G-buffer and depth (point,
        // clamped), and the rest, which bind white; so a pass binds ≤ 16.
        let first = translate(&program, &shader.function, Stage::Pixel, &TranslateOptions { arguments: &shader.arguments, backend: Backend::Wgpu450, ..TranslateOptions::default() })?;
        let groups: Vec<(String, u32)> = first
            .textures
            .iter()
            .map(|(name, _)| (name.clone(), light_sampler_group(name)))
            .collect();
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        translate(&program, &shader.function, Stage::Pixel, &TranslateOptions { arguments: &shader.arguments, backend: Backend::Wgpu450, sampler_states: &states, ..TranslateOptions::default() })
    })?;
    let interface = translated.interface.clone().ok_or("a pass without an interface")?;
    let text = patch_stage(&translated.source, Stage::Pixel, DepthConvention::Direct)?;
    let stage = ShaderStage { label: "halo4 screen light", source: StageSource::Glsl { source: Arc::from(text), fragment: true }, entry: "main".to_owned() };
    Ok((stage, Arc::new(interface)))
}

/// One Dynamic light as a material on the lights' screen quad.
pub struct H4ScreenLight {
    pub light: H4LitLight,
    vertex: ShaderStage,
    fragment: ShaderStage,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    /// The level's view exposure (the colour's scale).
    exposure: Arc<H4Exposure>,
    /// A spot's gobo (drawn when the technique has the gobo bit).
    gobo: Option<H4Gobo>,
    /// A shadowed spot's map (read when the technique has the shadow bit).
    shadow: Option<super::light_shadows::H4LightShadow>,
    /// Set, the pixel matrix reads the rows unturned (the H4-LSHAPE
    /// defect): the gates' control only.
    unturned: Arc<std::sync::atomic::AtomicBool>,
    /// An effect's cheap light's camera fades (`h4::lights::cheap_light_fade`),
    /// applied to its colour per view; `None` for every other light.
    fades: Option<[f32; 3]>,
    /// A turning gear's attached light: how it shines at each scene time
    /// (`attached_lights::H4TurningLight`); `None` keeps [`Self::light`].
    relight: Option<super::attached_lights::H4Relight>,
}

impl H4ScreenLight {
    /// `light` drawn with its explicit shader's `technique` (by place:
    /// [`drawn_technique`]).
    pub fn new(shaders: &mut H4Shaders, source: &crate::core::source::TagSource, light: H4LitLight, technique: usize) -> Result<Self, String> {
        let index = if light.physical { POINT_PHYSICALLY_CORRECT } else { GOBO_SPECULAR };
        let (fragment, interface) = light_pixel_stage(shaders, source, index, technique)?;
        let vertex = light_vertex_stage();
        let subtract = !light.color.iter().any(|channel| *channel > 0.0);
        let pass = PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout: screen_layout().id(), interface: Some(interface.clone()), state: light_state(subtract) };
        Ok(Self { light, vertex, fragment, pass, interface, exposure: Arc::new(H4Exposure::preview()), gobo: None, shadow: None, unturned: Arc::default(), fades: None, relight: None })
    }

    /// A light with stand-in stages and no interface (no kit): for tests of
    /// what is built around it.
    #[cfg(test)]
    pub fn for_tests(light: H4LitLight) -> Self {
        let vertex = light_vertex_stage();
        let fragment = ShaderStage {
            label: "halo4 screen light stand-in",
            source: StageSource::Wgsl(Arc::from("@fragment\nfn fs_stand_in() -> @location(0) vec4<f32> {\n    return vec4<f32>(0.0);\n}\n")),
            entry: "fs_stand_in".to_owned(),
        };
        let interface = Arc::new(WgpuInterface::default());
        let pass = PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout: screen_layout().id(), interface: Some(interface.clone()), state: light_state(false) };
        Self { light, vertex, fragment, pass, interface, exposure: Arc::new(H4Exposure::preview()), gobo: None, shadow: None, unturned: Arc::default(), fades: None, relight: None }
    }

    /// The light reading `shadow`'s map (its technique must carry the
    /// shadow bit).
    #[must_use]
    pub fn with_shadow(mut self, shadow: Option<super::light_shadows::H4LightShadow>) -> Self {
        self.shadow = shadow;
        self
    }

    /// Its shadow, when it reads a map.
    pub fn shadow(&self) -> Option<&super::light_shadows::H4LightShadow> {
        self.shadow.as_ref()
    }

    /// Its shadow, for the layer to point at the map's target.
    pub fn shadow_mut(&mut self) -> Option<&mut super::light_shadows::H4LightShadow> {
        self.shadow.as_mut()
    }

    /// The light projecting `gobo` (its technique must carry the gobo bit).
    #[must_use]
    pub fn with_gobo(mut self, gobo: Option<H4Gobo>) -> Self {
        self.gobo = gobo;
        self
    }

    /// Its gobo, when it projects one.
    pub fn gobo(&self) -> Option<&H4Gobo> {
        self.gobo.as_ref()
    }

    /// The light sharing `unturned` (see the field): a gate's switch.
    #[must_use]
    pub fn with_unturned_switch(mut self, unturned: Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.unturned = unturned;
        self
    }

    /// An effect's cheap light, faded from each view's camera by `fades`
    /// (`EffectsSubmitCheapAttachment`, `h4::lights::cheap_light_fade`).
    #[must_use]
    pub fn with_cheap_fades(mut self, fades: [f32; 3]) -> Self {
        self.fades = Some(fades);
        self
    }

    /// A turning gear's attached light, shining at each scene time as
    /// `relight` gives it (dark where it gives none).
    #[must_use]
    pub fn with_relight(mut self, relight: super::attached_lights::H4Relight) -> Self {
        self.relight = Some(relight);
        self
    }

    /// The light as `view` draws it at scene time `time`: a turning gear's
    /// as it shines then (dark: no colour), an effect cheap light's colour
    /// faded by its distance from the camera.
    pub fn light_for(&self, eye: [f32; 3], time: f32) -> H4LitLight {
        let mut light = match &self.relight {
            Some(relight) => relight(time).unwrap_or_else(|| H4LitLight { color: [0.0; 3], ..self.light.clone() }),
            None => self.light.clone(),
        };
        if let Some(fades) = self.fades {
            let distance = (0..3).map(|k| (light.position[k] - eye[k]).powi(2)).sum::<f32>().sqrt();
            let fade = blam_sim::objects::object_lights_halo4::cheap_light_fade(fades, distance);
            light.color = light.color.map(|channel| channel * fade);
        }
        light
    }

    /// The light reading the level's shared view exposure.
    #[must_use]
    pub fn with_exposure(mut self, exposure: Arc<H4Exposure>) -> Self {
        self.exposure = exposure;
        self
    }

    /// Whether it takes light away (drawn after those that add).
    pub fn subtracts(&self) -> bool {
        !self.light.color.iter().any(|channel| *channel > 0.0)
    }

    /// The block for `view` at scene time `time` (the executor puts its
    /// header first).
    fn block(&self, view: &View, time: f32) -> Vec<u8> {
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        let vp = view.view_projection();
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (_, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        let exposure = self.exposure.dark_exposure();
        let turned = !self.unturned.load(std::sync::atomic::Ordering::Relaxed);
        let light = self.light_for(view.position, time);
        let constants = pixel_to_relative_world(&vp, view.size, light.position, turned).map(|matrix| {
            let mut constants = light.constants(&matrix, view.position, exposure);
            if let Some(gobo) = &self.gobo {
                constants[7..10].copy_from_slice(&gobo.rows);
            }
            if let Some(shadow) = &self.shadow {
                constants[10..13].copy_from_slice(&shadow.rows);
                constants[13][0] = shadow.projection[0];
                constants[13][1] = shadow.projection[1];
            }
            constants
        });
        for member in &block.members {
            match member.name.as_str() {
                "ps_screen_space_light_constants" => {
                    if let Some(constants) = constants {
                        write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(constants.to_vec())));
                    }
                }
                "ps_midgraph_poisson_shadow_taps" => {
                    if let Some(shadow) = &self.shadow {
                        write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(shadow.taps.clone())));
                    }
                }
                "ps_midgraph_poisson_shadow_info" => {
                    if let Some(shadow) = &self.shadow {
                        write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::Floats(shadow.info)));
                    }
                }
                "ps_worldspace_normal_axis" => write_mat3(&mut bytes, member, &normal_axis(&camera_to_world)),
                "vs_view_camera_to_world_matrix" | "ps_camera_to_world_matrix" => write_member(&mut bytes, member, &MemberValue::Matrix(camera_to_world)),
                "vs_view_view_projection_matrix" => {
                    let flat: [f32; 16] = std::array::from_fn(|i| vp[i / 4][i % 4]);
                    write_member(&mut bytes, member, &MemberValue::Matrix(flat));
                }
                "ps_material_blend_constant" => write_member(
                    &mut bytes,
                    member,
                    &MemberValue::Value(Gen3Value::Floats(crate::app::model_preview::h4::materials::submit::blend_constant(blam_tags::material::MaterialAlphaBlendMode::Additive))),
                ),
                name => {
                    if let Some(value) = h4_level_frame_value(&self.exposure, name) {
                        write_member(&mut bytes, member, &MemberValue::Value(value));
                    }
                }
            }
        }
        bytes
    }
}

impl MaterialPasses for H4ScreenLight {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == LIGHT).then(|| self.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The G-buffer and the depth by name (`depth_samplerTexture`,
    /// `albedo_samplerTexture`, `normal_samplerTexture`), the gobo
    /// (`gobo_samplerTexture`) and the shadow map (`ps_shadow_depth_map…`,
    /// the frame target `super::light_shadows` draws it into) when it has
    /// them, the white stand-in for the rest.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if entry != LIGHT {
            return Vec::new();
        }
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings
            .iter()
            .map(|binding| match binding.name.as_str() {
                "depth_samplerTexture" => MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()),
                "albedo_samplerTexture" => MaterialTexture::frame(ALBEDO_TARGET, SamplerState::point_clamp()),
                "normal_samplerTexture" => MaterialTexture::frame(NORMAL_TARGET, SamplerState::point_clamp()),
                "gobo_samplerTexture" => match &self.gobo {
                    Some(gobo) if gobo.shown.load(std::sync::atomic::Ordering::Relaxed) => gobo.texture.clone(),
                    _ => constant_texture(binding.kind, [255; 4]),
                },
                name if name.starts_with("ps_shadow_depth_map") => match &self.shadow {
                    Some(shadow) => MaterialTexture::frame(shadow.target(), SamplerState::point_clamp()),
                    None => constant_texture(binding.kind, [255; 4]),
                },
                _ => constant_texture(binding.kind, [255; 4]),
            })
            .collect();
        super::decorators::share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry == LIGHT { self.block(draw.view, draw.scene.constants.view.time) } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An effect cheap light's colour fades per view by its distance from
    /// the camera; the control: the same light without fades keeps its
    /// colour at every eye.
    #[test]
    fn effect_cheap_lights_fade_per_view() {
        let lit = H4LitLight { physical: false, spot: false, specular: 0.0, diffuse: 1.0, position: [0.0; 3], forward: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], color: [2.0, 1.0, 0.5], start: 1.0, end: 5.0, outer: 6.3, inner: 6.3 };
        let faded = H4ScreenLight::for_tests(lit.clone()).with_cheap_fades([0.0, 8.0, 10.0]);
        assert_eq!(faded.light_for([1.0, 0.0, 0.0], 0.0).color, [2.0, 1.0, 0.5]);
        assert_eq!(faded.light_for([9.0, 0.0, 0.0], 0.0).color, [1.0, 0.5, 0.25]);
        assert_eq!(faded.light_for([12.0, 0.0, 0.0], 0.0).color, [0.0; 3]);
        let plain = H4ScreenLight::for_tests(lit);
        assert_eq!(plain.light_for([12.0, 0.0, 0.0], 0.0).color, [2.0, 1.0, 0.5], "the control");
    }

    /// A turning gear's attached light shines as its relight gives it at
    /// each scene time, and is dark where it gives none; the control: the
    /// same light without a relight keeps its built colour at every time.
    #[test]
    fn a_turning_gears_light_follows_the_clock() {
        let lit = H4LitLight { physical: false, spot: false, specular: 0.0, diffuse: 1.0, position: [0.0; 3], forward: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], color: [2.0, 1.0, 0.5], start: 1.0, end: 5.0, outer: 6.3, inner: 6.3 };
        let shining = lit.clone();
        let relight: super::super::attached_lights::H4Relight =
            Arc::new(move |time: f32| (time < 1.0).then(|| H4LitLight { color: shining.color.map(|c| c * time), ..shining.clone() }));
        let turning = H4ScreenLight::for_tests(lit.clone()).with_relight(relight);
        assert_eq!(turning.light_for([0.0; 3], 0.5).color, [1.0, 0.5, 0.25]);
        assert_eq!(turning.light_for([0.0; 3], 2.0).color, [0.0; 3], "dark where it gives none");
        let still = H4ScreenLight::for_tests(lit);
        assert_eq!(still.light_for([0.0; 3], 0.5).color, still.light_for([0.0; 3], 2.0).color, "the control");
        assert_eq!(still.light_for([0.0; 3], 2.0).color, [2.0, 1.0, 0.5]);
    }
    use blam_sim::structures::structure_lighting_info_halo4::Halo4LightDefinition;

    fn dynamic(screen_space: bool, colour: [f32; 3], light_type: Halo4LightType) -> Halo4DynamicLight {
        Halo4DynamicLight {
            bsp: 0,
            instance: 0,
            position: [1.0, 2.0, 3.0],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            light_type,
            definition: Halo4LightDefinition { artistic: true, attenuation_start: 1.0, attenuation_end: 5.0, outer_cone: 90.0, inner_cone: 60.0, ..Default::default() },
            colour,
            screen_space,
        }
    }

    /// A screen-space light becomes the GL preview's lit light (artistic, a
    /// spot's cone in radians); a forward light and a black one do not (the
    /// control).
    #[test]
    fn dynamic_lights_become_lit_lights() {
        let lit = dynamic_lit_light(&dynamic(true, [1.0, 0.5, 0.0], Halo4LightType::Spot)).unwrap();
        assert!(!lit.physical && lit.spot);
        assert!((lit.outer - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!((lit.start, lit.end, lit.position), (1.0, 5.0, [1.0, 2.0, 3.0]));
        assert!(dynamic_lit_light(&dynamic(false, [1.0; 3], Halo4LightType::Point)).is_none(), "forward lights are not screen-space");
        assert!(dynamic_lit_light(&dynamic(true, [0.0; 3], Halo4LightType::Point)).is_none(), "too dark");
        assert_eq!((lit.specular, lit.diffuse), (0.0, 0.0), "the definition's contributions, off");
    }

    /// The technique: spot 4 and specular 8 from H4-A's; the gobo and shadow
    /// bits dropped (the control: specular off leaves the spot alone).
    #[test]
    fn the_technique_follows_the_definition() {
        let mut spot = dynamic(true, [1.0; 3], Halo4LightType::Spot);
        spot.definition.specular = true;
        spot.definition.diffuse = true;
        spot.definition.shadows = true;
        assert_eq!(spot.screen_space_technique(), 2 | 4 | 8);
        assert_eq!(drawn_technique(&spot, false), 4 | 8);
        let lit = dynamic_lit_light(&spot).unwrap();
        assert_eq!((lit.specular, lit.diffuse), (1.0, 1.0));
        spot.definition.specular = false;
        assert_eq!(drawn_technique(&spot, false), 4);
        assert_eq!(drawn_technique(&dynamic(true, [1.0; 3], Halo4LightType::Point), false), 0);
        // The gobo bit: kept for a spot whose gobo was found, dropped when it
        // was not (the control), never for a point.
        spot.definition.gobo = Some(blam_sim::tag_files::TagRef { group: "bitmap".into(), path: "g".into() });
        assert_eq!(drawn_technique(&spot, true), 1 | 4);
        assert_eq!(drawn_technique(&spot, false), 4);
        let mut point = dynamic(true, [1.0; 3], Halo4LightType::Point);
        point.definition.gobo = spot.definition.gobo;
        assert_eq!(drawn_technique(&point, true), 0);
    }

    /// The gobo rows put the spot's axis at the gobo's centre `(½, ½)` and
    /// the cone's edge along up at its border, as `gobo_specular.fx` reads
    /// them (`r = rows · (d, 1)`, sampled at `(r.y, r.x) / r.z`). The
    /// rotation turns the picture: a quarter turn moves the up edge onto
    /// the other coordinate (the control: unturned it stays).
    #[test]
    fn gobo_rows_map_the_cone_onto_the_gobo() {
        let mut spot = dynamic(true, [1.0; 3], Halo4LightType::Spot);
        spot.definition.outer_cone = 90.0;
        let read = |rows: &[[f32; 4]; 3], d: [f32; 3]| {
            let r: [f32; 3] = std::array::from_fn(|k| rows[k][0] * d[0] + rows[k][1] * d[1] + rows[k][2] * d[2] + rows[k][3]);
            [r[1] / r[2], r[0] / r[2]]
        };
        let rows = gobo_rows(&spot);
        let centre = read(&rows, spot.forward);
        assert!((centre[0] - 0.5).abs() < 1e-6 && (centre[1] - 0.5).abs() < 1e-6, "{centre:?}");
        // 45° off the axis towards up (the half cone of a 90° spot): x = 0.
        let edge = |up: [f32; 3]| std::array::from_fn::<f32, 3, _>(|k| spot.forward[k] + up[k]);
        let at_up = read(&rows, edge(spot.up));
        assert!(at_up[1].abs() < 1e-6 && (at_up[0] - 0.5).abs() < 1e-6, "{at_up:?}");
        spot.definition.gobo_placement.rotation = std::f32::consts::FRAC_PI_2;
        let turned = read(&gobo_rows(&spot), edge(spot.up));
        assert!((turned[1] - 0.5).abs() < 1e-5 && (turned[0] - 0.5).abs() > 0.49, "{turned:?}");
        // Offsets move the whole picture; repeat scales it.
        spot.definition.gobo_placement = blam_sim::structures::structure_lighting_info_halo4::Halo4GoboPlacement { repeat: [2.0, 1.0], ..Default::default() };
        let repeated = read(&gobo_rows(&spot), edge(spot.up));
        assert!((repeated[1] + 0.5).abs() < 1e-5, "{repeated:?}");
    }

    /// With the Halo 4 kit: explicit 187's and 204's techniques with and
    /// without the gobo bit translate for wgpu and validate in naga; the gobo
    /// ones bind `gobo_samplerTexture`, in a sampler slot of its own.
    #[test]
    fn halo4_gobo_light_techniques_validate_in_naga() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_gobo_light_techniques_validate_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        for index in [GOBO_SPECULAR, POINT_PHYSICALLY_CORRECT] {
            for technique in [0usize, 1, 4, 5, 8, 9, 12, 13] {
                let (stage, interface) = light_pixel_stage(&mut shaders, &source, index, technique).unwrap_or_else(|e| panic!("explicit {index} technique {technique}: {e}"));
                let StageSource::Glsl { source: text, .. } = &stage.source else { panic!("a GLSL stage") };
                if let Err(e) = naga_check(text, Stage::Pixel) {
                    panic!("explicit {index} technique {technique}: {e}");
                }
                let gobo = interface.textures.iter().find(|t| t.name == "gobo_samplerTexture");
                eprintln!("NOTE explicit {index} technique {technique}: {} textures, gobo bound {}", interface.textures.len(), gobo.is_some());
                // The translator keeps a branch on a constant argument, so a
                // technique without the bit may still declare the gobo.
                assert!(gobo.is_some() || technique & 1 == 0, "explicit {index} technique {technique} reads no gobo");
                if let Some(gobo) = gobo {
                    let mut others = interface.textures.iter().filter(|t| t.name != "gobo_samplerTexture");
                    assert!(others.all(|t| t.sampler_slot != gobo.sampler_slot), "the gobo shares its sampler slot");
                }
            }
        }
    }

    /// `rotate_vector_about_axis`: a quarter turn of x about z is y.
    #[test]
    fn rotation_about_an_axis_is_right_handed() {
        let v = rotate_about_axis([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0, 0.0);
        assert!(v[0].abs() < 1e-6 && (v[1] - 1.0).abs() < 1e-6 && v[2].abs() < 1e-6, "{v:?}");
    }

    /// The pixel matrix inverts the level picture's projection: a world
    /// point drawn through the view (clip y turned, as `patch_stage` turns
    /// every gen3+ stage's, then wgpu's viewport) lands at a pixel and
    /// stored depth the matrix takes back to the point less the origin, so
    /// pixel row 0 lies below the view axis (the picture is drawn upside
    /// down). The control: the unturned rows (the H4-LSHAPE defect) rebuild
    /// the point mirrored, off by metres, and put row 0 above the axis.
    #[test]
    fn the_pixel_matrix_inverts_the_turned_picture() {
        let camera = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() };
        let view = camera.view([200, 100]);
        let vp = view.view_projection();
        let origin = [view.position[0] + 0.5, view.position[1] - 0.25, view.position[2] + 1.0];
        let up = [view.view[0][1], view.view[1][1], view.view[2][1]];
        let right = [view.view[0][0], view.view[1][0], view.view[2][0]];
        // A point ahead, up and to the right of the axis.
        let p: [f32; 3] = std::array::from_fn(|k| view.position[k] + 6.0 * view.forward[k] + 1.5 * up[k] + 0.7 * right[k]);
        let clip: [f32; 4] = std::array::from_fn(|r| vp[0][r] * p[0] + vp[1][r] * p[1] + vp[2][r] * p[2] + vp[3][r]);
        let (x, y, z, w) = (clip[0], -clip[1], clip[2], clip[3]);
        let [width, height] = view.size.map(|side| side as f32);
        let pixel = [(x / w + 1.0) * 0.5 * width, (1.0 - y / w) * 0.5 * height, z / w];
        assert!(pixel[1] > 0.5 * height, "a point above the axis is drawn in the lower half: {pixel:?}");
        let back = |m: &Rows<4>, q: [f32; 3]| -> [f32; 3] {
            let h: [f32; 4] = std::array::from_fn(|r| m[r][0] * q[0] + m[r][1] * q[1] + m[r][2] * q[2] + m[r][3]);
            [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
        };
        let wanted: [f32; 3] = std::array::from_fn(|k| p[k] - origin[k]);
        let found = back(&wgpu_pixel_to_relative_world(&vp, view.size, origin).unwrap(), pixel);
        assert!(found.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-3), "{found:?} {wanted:?}");
        let unturned = pixel_to_relative_world(&vp, view.size, origin, false).unwrap();
        let mirrored = back(&unturned, pixel);
        let miss = mirrored.iter().zip(wanted).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt();
        assert!(miss > 2.0, "the unturned rows must miss the point: {mirrored:?} {wanted:?}");
        // Row 0 at a stored depth: below the axis turned, above it unturned.
        let top = back(&wgpu_pixel_to_relative_world(&vp, view.size, view.position).unwrap(), [100.0, 0.5, 0.5]);
        assert!(top[0] * up[0] + top[1] * up[1] + top[2] * up[2] < 0.0, "pixel row 0 is below the axis: {top:?}");
        let top = back(&pixel_to_relative_world(&vp, view.size, view.position, false).unwrap(), [100.0, 0.5, 0.5]);
        assert!(top[0] * up[0] + top[1] * up[1] + top[2] * up[2] > 0.0, "the control reads row 0 above the axis: {top:?}");
    }
}

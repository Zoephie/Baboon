//! Halo 2's weather particles on the wgpu renderer (W9b): `render_weather`
//! (M `0x6ABA80`, `render_scene` step 19) drawing each system of the view's
//! weather palette entries through the kit's own weather blobs (H2-X's
//! translator), fed by the engine's still field
//! (`blam_sim::render::render_weather_halo2`, whose module doc holds the
//! rules and the divergences).
//!
//! - **Pixel side**: rain (`type` 2) the shared vertex colour blob
//!   (`shared.vertex_color`, `out = COLOR0`), every other type
//!   `weather.tinted` (`t3 × COLOR0`, the `sprites` bitmap bound to stage 3,
//!   here to every texture place the translation declares).
//! - **Vertex side** (written here; the game's weather vertex shader
//!   `sub_9108A0` was not reduced): each corner's world position through the
//!   view, its texture coordinate in every `TEXCOORDn`, its colour in
//!   `COLOR0`. The corners are worked out on the CPU per draw from the view
//!   (`weather_corners`) and read from a storage buffer by `vertex_index`,
//!   as the particles' are; the mesh is a placeholder of as many indices.
//! - **State**: SRCALPHA / INVSRCALPHA, depth LESSEQUAL (reversed:
//!   `GreaterEqual`), no depth write, nothing culled. The alpha test (> 0)
//!   changes nothing under that blend with no depth write.
//! - **Stage**: `h2 weather` right before `h2 transparent`
//!   ([`weather_stage_at`]), drawing only the instances of the systems the
//!   view's clusters name (`Halo2Part` sets them and their weights).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::render::render_weather_halo2::{WeatherCamera, WeatherParticle, WeatherParticleSystem, weather_corners, weather_fade};

use super::level::bitmap_texture;
use super::screen::{H2ScreenStage, screen_stage};
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey, CullKey};
use crate::app::model_preview::next::gpu::{Filter, PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::{MaterialTexture, StorageData};
use crate::app::model_preview::next::scene::{DrawContext, EntryName, MaterialPasses, PassRef, VertexKind, VisibleSet};
use crate::app::model_preview::next::stages::{DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, StageView, TargetRef, TargetSet};
use crate::core::dxbc::{Library, Role};
use crate::core::shader_interface::{Attribute, StorageBinding, UniformBlock, ValueType};
use crate::core::source::TagSource;

/// The weather stage's entry.
pub const WEATHER_ENTRY: EntryName = EntryName("h2 weather");

/// Floats per corner in the storage buffer: position 3, texture
/// coordinate 2, colour 4.
pub const CORNER_FLOATS: usize = 9;

/// The sprites' sampler `[inferred: render_weather sets no sampler state
/// for stage 3; trilinear, wrapped]`.
pub const SPRITE_SAMPLER: SamplerState = SamplerState { address: [wgpu::AddressMode::Repeat; 3], filter: Filter::Trilinear, anisotropy: 1, border: None };

/// Each drawn palette entry's weight this view (`render_weather`'s `v53`),
/// set by the level each frame and read by the systems' draws.
#[derive(Default)]
pub struct H2WeatherShared {
    weights: Mutex<HashMap<usize, f32>>,
}

impl H2WeatherShared {
    pub fn set(&self, weights: &[(usize, f32)]) {
        let mut held = self.weights.lock().unwrap_or_else(PoisonError::into_inner);
        held.clear();
        held.extend(weights.iter().copied());
    }

    pub fn weight(&self, palette: usize) -> Option<f32> {
        self.weights.lock().unwrap_or_else(PoisonError::into_inner).get(&palette).copied()
    }
}

/// The pass state (module doc).
pub fn weather_state() -> PassState {
    let over = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: over, alpha: over })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::GreaterEqual),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The blob a system draws with (module doc).
pub fn weather_role(system: &WeatherParticleSystem) -> Role {
    if system.kind.streaks() { Role::VertexColor } else { Role::WeatherTinted }
}

/// The vertex stage for a pixel shader of `rows` `cb0` rows: its block is
/// those rows, then the view-projection; the corners come from storage.
pub fn weather_vertex_stage(rows: u32) -> ShaderStage {
    let pad = if rows > 0 { format!("    pixel_rows: array<vec4<f32>, {rows}>,\n") } else { String::new() };
    let mut outputs = String::new();
    let mut writes = String::new();
    for n in 0..8 {
        let _ = writeln!(outputs, "    @location({}) tc{n}: vec4<f32>,", 3 + n);
        let _ = writeln!(writes, "    out.tc{n} = vec4<f32>(uv, 0.0, 1.0);");
    }
    let source = format!(
        r#"struct WeatherBlock {{
{pad}    view_projection: mat4x4<f32>,
}}
@group(0) @binding(0) var<uniform> weather: WeatherBlock;
@group(2) @binding(0) var<storage, read> corners: array<f32>;

struct VsOut {{
    @builtin(position) position: vec4<f32>,
    @location(1) color0: vec4<f32>,
    @location(2) color1: vec4<f32>,
{outputs}}}

@vertex
fn vs_h2_weather(@builtin(vertex_index) index: u32) -> VsOut {{
    var out: VsOut;
    let base = index * {CORNER_FLOATS}u;
    let position = vec3<f32>(corners[base], corners[base + 1u], corners[base + 2u]);
    let uv = vec2<f32>(corners[base + 3u], corners[base + 4u]);
    var clip = weather.view_projection * vec4<f32>(position, 1.0);
    clip.y = -clip.y;
    out.position = clip;
    out.color0 = vec4<f32>(corners[base + 5u], corners[base + 6u], corners[base + 7u], corners[base + 8u]);
    out.color1 = vec4<f32>(1.0);
{writes}    return out;
}}
"#
    );
    ShaderStage { label: "halo 2 weather vertex", source: StageSource::Wgsl(Arc::from(source)), entry: "vs_h2_weather".to_owned() }
}

/// The view's camera as the field's corners want it.
pub fn weather_camera(view: &View) -> WeatherCamera {
    let m = &view.view;
    let p11 = view.projection[1][1];
    WeatherCamera {
        position: view.position,
        forward: view.forward,
        up: [m[0][1], m[1][1], m[2][1]],
        pixel_scale: p11 * view.size[1] as f32 * 0.5,
        height: view.size[1] as f32,
        frustum_height: if p11 != 0.0 { 2.0 / p11 } else { 2.0 },
    }
}

/// `corners` as the storage buffer's floats, padded with transparent
/// corners at the origin to `capacity` corners.
pub fn corner_bytes(corners: &[blam_sim::render::render_weather_halo2::WeatherCorner], capacity: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(capacity * CORNER_FLOATS * 4);
    for corner in corners.iter().take(capacity) {
        for value in corner.position.iter().chain(&corner.uv).chain(&corner.color) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.resize(capacity * CORNER_FLOATS * 4, 0);
    bytes
}

/// One weather particle system of one palette entry as a material.
pub struct H2WeatherMaterial {
    palette: usize,
    system: WeatherParticleSystem,
    field: Arc<[WeatherParticle]>,
    fade_radius: f32,
    stage: H2ScreenStage,
    vertex: ShaderStage,
    pass_ref: PassRef,
    textures: Vec<MaterialTexture>,
    shared: Arc<H2WeatherShared>,
}

impl H2WeatherMaterial {
    /// `system` of palette entry `palette` (its tag's `fade_radius`), its
    /// still `field`, from `library`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        library: &Library,
        source: &TagSource,
        palette: usize,
        system: WeatherParticleSystem,
        field: Arc<[WeatherParticle]>,
        fade_radius: f32,
        shared: Arc<H2WeatherShared>,
    ) -> Result<Self, String> {
        let role = weather_role(&system);
        let stage = screen_stage(library, role)?;
        let rows = stage.rows as usize * 16;
        let vertex = weather_vertex_stage(stage.rows);
        let mut interface = (*stage.interface).clone();
        interface.block = Some(UniformBlock { size: (rows + 64) as u32, members: Vec::new() });
        interface.attributes = vec![Attribute { semantic: "POSITION0".to_owned(), location: 0, ty: ValueType::Float }];
        interface.buffers = vec![StorageBinding { name: "corners".to_owned(), binding: 0 }];
        let pass_ref = PassRef {
            vertex: vertex.id(),
            fragment: Some(stage.fragment.id()),
            layout: crate::app::model_preview::next::effects::shader::particle_layout().id(),
            interface: Some(Arc::new(interface)),
            state: weather_state(),
        };
        let sprite = system.sprites.as_ref().map(|r| bitmap_texture(source, &r.path, 0, SPRITE_SAMPLER));
        let textures = stage.texture_slots.iter().filter_map(|_| sprite.clone()).collect::<Vec<_>>();
        if textures.len() != stage.texture_slots.len() {
            return Err(format!("{}: a sprite system with no sprites bitmap", role.name()));
        }
        Ok(Self { palette, system, field, fade_radius, stage, vertex, pass_ref, textures, shared })
    }

    /// Corners its placeholder holds: six a particle.
    pub fn capacity(&self) -> u32 {
        (self.system.max_particles as usize * 6) as u32
    }

    pub fn role(&self) -> Role {
        self.stage.role
    }

    /// The corners one draw from `view` reads, at the entry's weight.
    pub fn corners(&self, view: &View) -> Vec<u8> {
        let fade = self.shared.weight(self.palette).map_or(1.0, |weight| weather_fade(weight, self.fade_radius));
        let corners = weather_corners(&self.system, &self.field, &weather_camera(view), fade);
        corner_bytes(&corners, self.capacity() as usize)
    }

    /// The block for one draw: `cb0` (no constants: zero) then the
    /// view-projection.
    pub fn block_for(&self, view: &View) -> Vec<u8> {
        let mut bytes = vec![0u8; self.stage.rows as usize * 16];
        for value in view.view_projection().iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }
}

impl MaterialPasses for H2WeatherMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == WEATHER_ENTRY).then(|| self.pass_ref.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == WEATHER_ENTRY { self.textures.clone() } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == WEATHER_ENTRY).then(|| self.block_for(draw.view))
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != WEATHER_ENTRY {
            return Vec::new();
        }
        vec![StorageData::new(Arc::from(self.corners(draw.view)))]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.stage.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// Insert the `h2 weather` stage right before `h2 transparent` (step 19),
/// drawing `instances` alone; false (and nothing added) without either.
pub fn weather_stage_at(frame: &mut FrameDesc, view: View, instances: Vec<u32>) -> bool {
    let Some(at) = frame.stages.iter().position(|stage| stage.name == "h2 transparent") else { return false };
    if instances.is_empty() {
        return false;
    }
    let visible = VisibleSet { instances: instances.into_iter().map(|i| (i, 1.0)).collect(), objects: Vec::new() };
    frame.stages.insert(at, StageDesc {
        name: "h2 weather",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: super::screen::H2_SCREEN, pass: PassFilter::All },
        entry: WEATHER_ENTRY,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view, visible: Some(visible), viewport: None })),
        depth_read_only: true,
        ..StageDesc::default()
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_weather_halo2::{WeatherCorner, WeatherKind};

    /// The storage holds exactly `capacity` corners, the drawn ones first;
    /// the padding is transparent (the control: a corner past the capacity
    /// is dropped, not written over the next buffer).
    #[test]
    fn corners_pack_to_the_capacity() {
        let corner = WeatherCorner { position: [1.0, 2.0, 3.0], uv: [0.5, 0.25], color: [1.0, 1.0, 1.0, 0.5] };
        let bytes = corner_bytes(&[corner; 3], 6);
        assert_eq!(bytes.len(), 6 * CORNER_FLOATS * 4);
        let float = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!((float(0), float(3), float(8)), (1.0, 0.5, 0.5));
        assert_eq!(float(3 * CORNER_FLOATS + 8), 0.0, "padding alpha 0");
        assert_eq!(corner_bytes(&[corner; 8], 6).len(), 6 * CORNER_FLOATS * 4);
    }

    /// The camera the corners use is the view's: up orthogonal to forward,
    /// the pixel scale `P₁₁·h/2`; rain picks the vertex colour blob and
    /// snow the tinted one (the control: they differ).
    #[test]
    fn the_camera_and_the_roles_follow_the_view_and_the_type() {
        let view = crate::app::model_preview::next::camera::FreeCamera::default().view([640, 480]);
        let camera = weather_camera(&view);
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        assert!(dot(camera.forward, camera.up).abs() < 1e-5 && (dot(camera.up, camera.up) - 1.0).abs() < 1e-4);
        assert!((camera.pixel_scale - view.projection[1][1] * 240.0).abs() < 1e-3);
        assert!((camera.frustum_height * view.projection[1][1] - 2.0).abs() < 1e-5);
        let rain = WeatherParticleSystem { kind: WeatherKind::Rain, ..WeatherParticleSystem::default() };
        let snow = WeatherParticleSystem { kind: WeatherKind::Snow, ..WeatherParticleSystem::default() };
        assert_eq!(weather_role(&rain), Role::VertexColor);
        assert_eq!(weather_role(&snow), Role::WeatherTinted);
    }

    /// The vertex stage parses and validates in naga with a pixel block of
    /// any size (the control: a block of 0 rows declares no pad member).
    #[test]
    fn the_vertex_stage_validates() {
        for rows in [0, 3] {
            let stage = weather_vertex_stage(rows);
            let StageSource::Wgsl(text) = &stage.source else { unreachable!() };
            assert_eq!(text.contains("pixel_rows"), rows > 0);
            let module = naga::front::wgsl::parse_str(text).unwrap_or_else(|error| panic!("{}", error.emit_to_string(text)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("valid");
        }
    }

    /// The kit's weather blobs translate and re-bind (`weather.tinted`
    /// binds one texture, the vertex colour blob none).
    #[test]
    fn kit_weather_roles_bind() {
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("kit_weather_roles_bind: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let library = crate::core::dxbc::scan::cached(&root);
        let tinted = screen_stage(&library, Role::WeatherTinted).expect("weather.tinted");
        let plain = screen_stage(&library, Role::VertexColor).expect("shared.vertex_color");
        eprintln!("NOTE weather.tinted slots {:?} rows {}; vertex colour slots {:?}", tinted.texture_slots, tinted.rows, plain.texture_slots);
        assert_eq!(tinted.texture_slots.len(), 1);
        assert!(plain.texture_slots.is_empty());
    }
}

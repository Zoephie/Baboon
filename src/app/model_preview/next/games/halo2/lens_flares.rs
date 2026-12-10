//! Halo 2's lens flares on the wgpu renderer (W9c): `lens_flares_draw`
//! (M `0x92E4A0`, `render_scene` step 26) drawing the sky's flares through
//! the kit's `lens_flare.flare` blob (H2-X's translator), fed by the
//! engine's `blam_sim::render::render_lens_flares_halo2` (whose module doc
//! holds the rules and what is not ported).
//!
//! - **Which flares**: `render_sky_submit_lens_flares` (M `0x6BCD90`) submits
//!   the lights of the sky `render_scene` draws (`Code_26`; here the view's
//!   `render_fog` sky when it draws, `[inferred]`: `Code_26` was not traced
//!   to its writer), each light with a `lens flare`, at most 64.
//! - **One material per reflection**: the pixel shader reads its colour and
//!   alpha (`color0`, `c16`) and the tint (`tint_factor.w`, `c17`) as
//!   constants set per sprite (`lens_flare_draw_callback` M `0x92C920`:
//!   `sub_6A0620(…, 16, …, 2)`), so each (sky light, reflection) is its own
//!   material and placeholder instance; one draw works the submission and
//!   its sprites from the view (`sky_flare_view_sprites`) and keeps its own.
//!   A sprite that does not draw this view writes transparent corners.
//! - **Pixel side** (`lens_flare.flare`): `rgb = t·c + (1 − c)·tint·t⁶`,
//!   `a = c.a`, `t` the flare bitmap's image `bitmap index` (`sub_9373A0`;
//!   a reflection naming no image draws nothing, as the bind fails).
//! - **Vertex side** (the weather's, `super::weather::weather_vertex_stage`):
//!   the quad `rasterizer_widget_draw_sprite3d` (M `0x936EC0`) builds in
//!   screen space is a quad in the view plane at the sprite's depth, so its
//!   corners are worked out in world space on the CPU
//!   (`lens_flare_sprite_corners`) and read from a storage buffer.
//! - **State** (`lens_flares_draw`): SRCALPHA / ONE, colour write RGB, no
//!   cull, no depth write, depth test off except for reflections
//!   `occluded by solid objects` (render state 7 per sprite; LESSEQUAL,
//!   reversed here to `GreaterEqual`).
//! - **Occlusion** `[deviation]`: the occlusion queries
//!   (`lens_flare_occlusion_callback` M `0x92DCD0`, step 23) are not run;
//!   both results are taken as 1, so a flare draws through walls unless its
//!   reflection is depth tested. The sky flare fade (`dword_11EDCD8`) is 0.

use std::sync::Arc;

use blam_sim::render::render_lens_flares_halo2::{
    FlareCamera, LensFlareDefinition, LensFlareSprite, SPRITE_TRIANGLES, SkyLensFlare, lens_flare_sprite_corners, reflection_flags, sky_flare_view_sprites,
};

use super::level::bitmap_texture;
use super::screen::{H2ScreenStage, LINEAR_CLAMP, screen_stage};
use super::weather::{CORNER_FLOATS, weather_vertex_stage};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::{MaterialTexture, StorageData};
use crate::app::model_preview::next::scene::{DrawContext, EntryName, MaterialPasses, PassRef, VertexKind, VisibleSet};
use crate::app::model_preview::next::stages::{DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, StageView, TargetRef, TargetSet};
use crate::core::dxbc::{Library, Role};
use crate::core::shader_interface::{Attribute, StorageBinding, UniformBlock, ValueType};
use crate::core::source::TagSource;

/// The lens flare stage's entry.
pub const LENS_FLARE_ENTRY: EntryName = EntryName("h2 lens flares");
/// The stage's name.
pub const LENS_FLARE_STAGE: &str = "h2 lens flares";

/// Corners one sprite's placeholder holds (two triangles).
pub const SPRITE_CORNERS: usize = SPRITE_TRIANGLES.len();

/// The flare bitmap's sampler `[inferred: the bind (sub_9373A0) sets the
/// bitmap's own state, not read; clamped, bilinear]`.
pub const FLARE_SAMPLER: SamplerState = LINEAR_CLAMP;

/// The pass state (module doc); `depth_tested` for reflections
/// `occluded by solid objects`.
pub fn lens_flare_state(depth_tested: bool) -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let rgb = (wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8;
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(if depth_tested { wgpu::CompareFunction::GreaterEqual } else { wgpu::CompareFunction::Always }),
        cull: CullKey::NONE,
        write_mask: [rgb; 4],
        ..PassState::default()
    }
}

/// The view's camera as the flare code reads it: position, forward, and
/// the screen's right and up (the view matrix's first two rows).
pub fn flare_camera(view: &View) -> FlareCamera {
    let m = &view.view;
    FlareCamera { position: view.position, forward: view.forward, right: [m[0][0], m[1][0], m[2][0]], up: [m[0][1], m[1][1], m[2][1]] }
}

/// The storage buffer's floats for one sprite (position, uv, colour and
/// alpha per corner, [`SPRITE_CORNERS`] corners in triangle order); all
/// zero (transparent, degenerate) when it draws nothing.
pub fn sprite_corner_bytes(sprite: Option<&LensFlareSprite>, camera: &FlareCamera) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(SPRITE_CORNERS * CORNER_FLOATS * 4);
    if let Some((sprite, quad)) = sprite.and_then(|s| lens_flare_sprite_corners(s, camera).map(|q| (s, q))) {
        for &i in &SPRITE_TRIANGLES {
            let corner = quad[i];
            let colour = [sprite.color[0], sprite.color[1], sprite.color[2], sprite.alpha];
            for value in corner.position.iter().chain(&corner.uv).chain(&colour) {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    bytes.resize(SPRITE_CORNERS * CORNER_FLOATS * 4, 0);
    bytes
}

/// One reflection of one sky light's flare as a material.
pub struct H2LensFlareMaterial {
    flare: SkyLensFlare,
    /// The sky's `global sky rotation` (radians).
    rotation: f32,
    definition: Arc<LensFlareDefinition>,
    reflection: usize,
    stage: H2ScreenStage,
    vertex: ShaderStage,
    pass_ref: PassRef,
    textures: Vec<MaterialTexture>,
}

impl H2LensFlareMaterial {
    /// Reflection `reflection` of `definition`, the flare of sky light
    /// `flare` under the sky's `rotation`, from `library`; an error when the
    /// reflection names no image of the flare's bitmap (the game skips its
    /// draw) or the blob does not take the constants.
    pub fn new(library: &Library, source: &TagSource, flare: SkyLensFlare, rotation: f32, definition: Arc<LensFlareDefinition>, reflection: usize) -> Result<Self, String> {
        let r = definition.reflections.get(reflection).ok_or_else(|| format!("{}: no reflection {reflection}", definition.tag.path))?;
        let bitmap = definition.bitmap.as_ref().filter(|b| !b.path.is_empty()).ok_or_else(|| format!("{}: no bitmap", definition.tag.path))?;
        let image = usize::try_from(r.bitmap_index).ok().filter(|&i| i < definition.bitmap_images).ok_or_else(|| {
            format!("{} reflection {reflection}: bitmap index {} of {} images draws nothing", definition.tag.path, r.bitmap_index, definition.bitmap_images)
        })?;
        let stage = screen_stage(library, Role::LensFlare)?;
        let vertex = weather_vertex_stage(stage.rows);
        let mut interface = (*stage.interface).clone();
        interface.block = Some(UniformBlock { size: (stage.rows as usize * 16 + 64) as u32, members: Vec::new() });
        interface.attributes = vec![Attribute { semantic: "POSITION0".to_owned(), location: 0, ty: ValueType::Float }];
        interface.buffers = vec![StorageBinding { name: "corners".to_owned(), binding: 0 }];
        let pass_ref = PassRef {
            vertex: vertex.id(),
            fragment: Some(stage.fragment.id()),
            layout: crate::app::model_preview::next::effects::shader::particle_layout().id(),
            interface: Some(Arc::new(interface)),
            state: lens_flare_state(r.flags & reflection_flags::OCCLUDED_BY_SOLID_OBJECTS != 0),
        };
        let texture = bitmap_texture(source, &bitmap.path, image, FLARE_SAMPLER);
        let textures = stage.texture_slots.iter().map(|_| texture.clone()).collect();
        let material = Self { flare, rotation, definition, reflection, stage, vertex, pass_ref, textures };
        material.pixel_constants(None)?;
        Ok(material)
    }

    pub fn role(&self) -> Role {
        self.stage.role
    }

    pub fn reflection(&self) -> usize {
        self.reflection
    }

    /// This reflection's sprite from `view`, when it draws (occlusion 1,
    /// fade 0: module doc).
    pub fn sprite(&self, view: &View) -> Option<LensFlareSprite> {
        sky_flare_view_sprites(&self.definition, &self.flare, self.rotation, &flare_camera(view), 0.0, (1.0, 1.0)).into_iter().find(|s| s.reflection == self.reflection)
    }

    /// `cb0` for `sprite` (`color0` = colour and alpha, `tint_factor.w` =
    /// the tint; zero for none).
    pub fn pixel_constants(&self, sprite: Option<&LensFlareSprite>) -> Result<Vec<u8>, String> {
        let rows = self.stage.rows as usize * 16;
        let Some(cb) = &self.stage.constants else { return Err(format!("{}: no constant buffer", self.stage.role.name())) };
        let (color, tint) = sprite.map_or(([0.0; 4], 0.0), |s| ([s.color[0], s.color[1], s.color[2], s.alpha], s.tint));
        let mut bytes = cb.pack(rows, &[("color0", &color), ("tint_factor", &[0.0, 0.0, 0.0, tint])]).map_err(|error| format!("{}: {error}", self.stage.role.name()))?;
        bytes.resize(rows, 0);
        Ok(bytes)
    }

    /// The block for one draw: `cb0` then the view-projection.
    pub fn block_for(&self, view: &View) -> Vec<u8> {
        let sprite = self.sprite(view);
        let mut bytes = self.pixel_constants(sprite.as_ref()).unwrap_or_else(|_| vec![0; self.stage.rows as usize * 16]);
        for value in view.view_projection().iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    /// The corners one draw from `view` reads.
    pub fn corners(&self, view: &View) -> Vec<u8> {
        sprite_corner_bytes(self.sprite(view).as_ref(), &flare_camera(view))
    }
}

impl MaterialPasses for H2LensFlareMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == LENS_FLARE_ENTRY).then(|| self.pass_ref.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == LENS_FLARE_ENTRY { self.textures.clone() } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == LENS_FLARE_ENTRY).then(|| self.block_for(draw.view))
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != LENS_FLARE_ENTRY {
            return Vec::new();
        }
        vec![StorageData::new(Arc::from(self.corners(draw.view)))]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.stage.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// Insert the `h2 lens flares` stage (step 26) right before the
/// postprocess's first `resolve` copy, drawing `instances` alone; false
/// (and nothing added) without either.
pub fn lens_flare_stage_at(frame: &mut FrameDesc, view: View, instances: Vec<u32>) -> bool {
    let Some(at) = frame.stages.iter().position(|stage| stage.name == "resolve") else { return false };
    if instances.is_empty() {
        return false;
    }
    let visible = VisibleSet { instances: instances.into_iter().map(|i| (i, 1.0)).collect(), objects: Vec::new() };
    frame.stages.insert(at, StageDesc {
        name: LENS_FLARE_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: super::screen::H2_SCREEN, pass: PassFilter::All },
        entry: LENS_FLARE_ENTRY,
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

    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// Additive by alpha, RGB only, nothing culled or written to depth;
    /// the depth test only for reflections occluded by solid objects (the
    /// control: the two states differ in nothing else).
    #[test]
    fn the_state_is_lens_flares_draws() {
        let open = lens_flare_state(false);
        let tested = lens_flare_state(true);
        assert_eq!(open.depth_compare.function(), wgpu::CompareFunction::Always);
        assert_eq!(tested.depth_compare.function(), wgpu::CompareFunction::GreaterEqual);
        assert!(!open.depth_write && open.cull == CullKey::NONE);
        assert_eq!(open.write_mask[0], (wgpu::ColorWrites::ALL.bits() & !wgpu::ColorWrites::ALPHA.bits()) as u8);
        assert_eq!(PassState { depth_compare: open.depth_compare, ..tested }, open);
    }

    /// The camera's right and up are the view's screen axes: unit,
    /// orthogonal to forward, and `right × up = −forward` (Halo's frame:
    /// forward x, right −y, up z). The control: a turned camera's right
    /// differs.
    #[test]
    fn the_flare_camera_is_the_views() {
        use crate::app::model_preview::next::camera::FreeCamera;
        let view = FreeCamera::default().view([640, 480]);
        let c = flare_camera(&view);
        assert!(dot(c.right, c.forward).abs() < 1e-5 && dot(c.up, c.forward).abs() < 1e-5 && dot(c.right, c.up).abs() < 1e-5);
        assert!((dot(c.right, c.right) - 1.0).abs() < 1e-4 && (dot(c.up, c.up) - 1.0).abs() < 1e-4);
        let cross = [c.right[1] * c.up[2] - c.right[2] * c.up[1], c.right[2] * c.up[0] - c.right[0] * c.up[2], c.right[0] * c.up[1] - c.right[1] * c.up[0]];
        assert!((dot(cross, c.forward) + 1.0).abs() < 1e-4, "right × up = −forward");
        let turned = flare_camera(&FreeCamera { yaw: 1.0, ..FreeCamera::default() }.view([640, 480]));
        assert!(dot(turned.right, c.right) < 0.99);
    }

    /// A drawn sprite fills six corners of its quad with its colour and
    /// alpha, centred on it; none writes the same size, all zero (the
    /// control).
    #[test]
    fn sprite_corners_pack_in_triangle_order() {
        let camera = FlareCamera { position: [0.0; 3], forward: [1.0, 0.0, 0.0], right: [0.0, -1.0, 0.0], up: [0.0, 0.0, 1.0] };
        let sprite = LensFlareSprite { reflection: 0, bitmap_index: 0, position: [10.0, 0.0, 0.0], width: 1.0, height: 2.0, rotation: 0.0, color: [1.0, 0.5, 0.25], alpha: 0.75, tint: 0.0, depth_tested: false };
        let bytes = sprite_corner_bytes(Some(&sprite), &camera);
        assert_eq!(bytes.len(), SPRITE_CORNERS * CORNER_FLOATS * 4);
        let float = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        let mut sum = [0.0f32; 3];
        for corner in 0..SPRITE_CORNERS {
            let at = corner * CORNER_FLOATS;
            for (k, s) in sum.iter_mut().enumerate() {
                *s += float(at + k);
            }
            assert_eq!([float(at + 5), float(at + 6), float(at + 7), float(at + 8)], [1.0, 0.5, 0.25, 0.75]);
        }
        // Triangles (0,1,2) and (2,1,3): corners 1 and 2 twice, so the sum is
        // 6·centre only along x (all corners share the view depth).
        assert!((sum[0] - 60.0).abs() < 1e-4);
        assert_eq!((float(3), float(4)), (1.0, 0.0), "corner 0's uv");
        let none = sprite_corner_bytes(None, &camera);
        assert_eq!(none.len(), bytes.len());
        assert!(none.iter().all(|&b| b == 0));
    }

    /// The stage goes right before the postprocess's first resolve and
    /// draws only the flares' instances (the controls: no instances, or a
    /// frame with no resolve, add nothing).
    #[test]
    fn the_stage_sits_before_the_postprocess() {
        use crate::app::model_preview::next::camera::FreeCamera;
        let view = FreeCamera::default().view([64, 64]);
        let resolve = || StageDesc { name: "resolve", kind: StageKind::Copy { from: 0, to: 1 }, ..StageDesc::default() };
        let mut frame = FrameDesc { targets: Vec::new(), stages: vec![StageDesc { name: "h2 transparent", ..StageDesc::default() }, resolve(), resolve()], shaders: Vec::new() };
        assert!(lens_flare_stage_at(&mut frame, view, vec![4, 5]));
        let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
        assert_eq!(names, ["h2 transparent", LENS_FLARE_STAGE, "resolve", "resolve"]);
        let stage = &frame.stages[1];
        assert!(stage.depth_read_only && stage.entry == LENS_FLARE_ENTRY);
        let drawn: Vec<u32> = stage.view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.iter().map(|(i, _)| *i).collect()).unwrap_or_default();
        assert_eq!(drawn, [4, 5]);
        assert!(!lens_flare_stage_at(&mut frame, view, Vec::new()));
        let mut bare = FrameDesc { targets: Vec::new(), stages: vec![StageDesc { name: "h2 transparent", ..StageDesc::default() }], shaders: Vec::new() };
        assert!(!lens_flare_stage_at(&mut bare, view, vec![1]));
        assert_eq!(bare.stages.len(), 1);
    }

    /// The kit's `lens_flare.flare` translates and re-binds: one texture,
    /// 18 rows, `color0` written at byte 256 and the tint at 284 (the
    /// control: a sprite of alpha 0 writes 0 there).
    #[test]
    fn kit_flare_role_binds() {
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("kit_flare_role_binds: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let library = crate::core::dxbc::scan::cached(&root);
        let stage = screen_stage(&library, Role::LensFlare).expect("lens_flare.flare");
        eprintln!("NOTE lens_flare.flare slots {:?} rows {}", stage.texture_slots, stage.rows);
        assert_eq!(stage.texture_slots.len(), 1);
        assert_eq!(stage.rows, 18);
        let definition = Arc::new(LensFlareDefinition {
            bitmap: Some(blam_sim::tag_files::TagRef { group: "bitmap".to_owned(), path: "effects\\bitmaps\\lens_flares\\flares_generic".to_owned() }),
            bitmap_images: 1,
            reflections: vec![blam_sim::render::render_lens_flares_halo2::LensFlareReflection { radius: (1.0, 1.0), brightness: (1.0, 1.0), ..Default::default() }],
            ..LensFlareDefinition::default()
        });
        let flare = SkyLensFlare { light: 0, flare: definition.tag.clone(), direction: [1.0, 0.0, 0.0] };
        let source = TagSource::LooseFolder { root: crate::core::test_kits::h2ek_tags(), game: Some(blam_tags::game::GameId::Halo2), definitions_root: crate::core::bundled::locate_definitions_root() };
        let material = H2LensFlareMaterial::new(&library, &source, flare.clone(), 0.0, Arc::clone(&definition), 0).expect("a material");
        let sprite = LensFlareSprite { reflection: 0, bitmap_index: 0, position: [0.0; 3], width: 1.0, height: 1.0, rotation: 0.0, color: [1.0, 0.5, 0.25], alpha: 0.5, tint: 0.75, depth_tested: false };
        let bytes = material.pixel_constants(Some(&sprite)).expect("constants");
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(bytes.len(), 18 * 16);
        assert_eq!([float(256), float(260), float(264), float(268), float(284)], [1.0, 0.5, 0.25, 0.5, 0.75]);
        let dark = material.pixel_constants(Some(&LensFlareSprite { alpha: 0.0, ..sprite })).expect("constants");
        assert_eq!(f32::from_le_bytes(dark[268..272].try_into().unwrap()), 0.0);
        // A reflection naming an image the bitmap lacks builds no material.
        let past = Arc::new(LensFlareDefinition { bitmap_images: 0, ..(*definition).clone() });
        assert!(H2LensFlareMaterial::new(&library, &source, flare, 0.0, past, 0).is_err());
    }
}

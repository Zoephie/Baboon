//! Halo 2's weather background plates on the wgpu renderer (G-H2): each
//! `background plates` element of a drawn `weather_system` is one
//! full-screen pass of the kit's `weather.rain_snow` blob (H2-X's
//! translator), before the particles (`render_weather` M `0x6ABA80`:
//! per plate `sub_6AC660`, then `rasterizer_fullscreen_pass_draw(0,
//! sub_6ADF40, sub_6ADDF0, sub_6AE210, plate, 5, 1)`). The rules and the
//! first frame's values are the engine's
//! (`blam_sim::render::render_weather_halo2::plate_still`).
//!
//! - **Kept between frames** (`sub_6AC660`, `PlateLive`): each draw brings
//!   the plate's state to the scene's clock (`constants.view.time`, still
//!   with Animate off) from that draw's camera: the plates scroll as the
//!   camera turns or moves (the world sliding past at each plate's
//!   distance) and as they fall; the first frame is the still.
//!   `[deviation]`: one state per plate element, so two views drawing the
//!   same scene share it.
//!
//! - **Pixel side** (`0xCBD248`): `t0` the depth digits (target 3, stage 0:
//!   point, clamped), `t1..t3` the plate's three bitmaps (stages 1–3:
//!   wrapped, linear, linear mips); `cb0` = `tint_colors[3]`,
//!   `dot_factors[3]`.
//! - **Vertex side** (`sub_6ADDF0`, 5 texture stages): TEXCOORD0 the screen
//!   UV (case 1), TEXCOORD1 the depth blend (case 2, constant), TEXCOORD2..4
//!   each plate's `offset + corner × scale` (cases 3–5), colour white
//!   (case 6), position the corner (case 0, z 0).
//! - **State** (`sub_6ADF40`): `SRCBLEND = BLENDFACTOR`, `DESTBLEND =
//!   INVSRCALPHA`, factor `0x00FFFFFF` (the fog's premultiplied over,
//!   [`fog_blend`]), colour writes all, no depth test or write, nothing
//!   culled, no alpha test.
//! - **Stage**: `h2 weather plates` right before `h2 weather` (or before
//!   `h2 transparent` when no particle system draws), the view's plate
//!   instances alone. `[deviation]` the game draws each system's plates then
//!   its particles, system by system; here every plate goes before every
//!   particle (one weather entry is in view on every kit level read).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::render::render_weather_halo2::{PlateCamera, PlateFrame, PlateLive, WEATHER_INTENSITY_AT_LOAD, WeatherBackgroundPlate};

use super::level::bitmap_texture;
use super::level_frame::{Z_TARGET, fog_blend};
use super::screen::{H2_SCREEN, H2ScreenMaterial, ScreenCoord, ScreenVertex, screen_stage, screen_state};
use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use blam_shade::dxbc::{Library, Role};
use crate::core::source::TagSource;

/// The plates' stage entry.
pub const PLATES_ENTRY: EntryName = EntryName("h2 weather plates");

/// Stages 1–3 (`sub_6ADF40`): address 1 (wrap) on u and v, mag/min/mip 2
/// (linear).
pub const PLATE_SAMPLER: SamplerState = SamplerState::wrap();

/// The camera the plates read, from the view: its eye and forward, the
/// frustum's height at unit depth `2/P₁₁` (`2·tan(fovy/2)`), and the far
/// clip the depth digits are scaled by.
pub fn plate_camera(view: &View, z_far: f32) -> PlateCamera {
    let p11 = view.projection[1][1];
    let m = &view.view;
    PlateCamera { position: view.position, forward: view.forward, up: [m[0][1], m[1][1], m[2][1]], frustum_height: if p11 != 0.0 { 2.0 / p11 } else { 2.0 }, z_far }
}

/// The vertex side of `frame`: TEXCOORD0 the screen UV, TEXCOORD1 the depth
/// blend, TEXCOORD2..4 the plates' coordinates; the others unused; z 0
/// (`sub_9458B0` with depth 0, which no depth test reads).
pub fn plate_vertex(frame: &PlateFrame) -> ScreenVertex {
    let mut vertex = ScreenVertex::default();
    vertex.coords[0] = ScreenCoord::screen();
    vertex.coords[1] = ScreenCoord::constant(frame.depth);
    for (coord, (&s, &[u, v])) in vertex.coords[2..5].iter_mut().zip(frame.uv_scale.iter().zip(&frame.uv_offset)) {
        *coord = ScreenCoord { a: [s, 0.0, 0.0], b: [0.0, s, 0.0], k: [u, v, 0.0] };
    }
    vertex
}

/// One plate element's screen material, its values worked out per draw
/// from the plate's kept state (module doc).
pub struct H2WeatherPlateMaterial {
    screen: H2ScreenMaterial,
    palette: usize,
    shared: Arc<super::weather::H2WeatherShared>,
    plate: WeatherBackgroundPlate,
    live: Mutex<PlateLive>,
    /// The far clip the depth digits are scaled by (bits; set per frame).
    z_far: AtomicU32,
}

impl H2WeatherPlateMaterial {
    /// The plate's values for `view` at clock `time` (`None`: no time
    /// passes), the state brought along (module doc).
    pub fn frame(&self, view: &View, time: Option<f32>) -> PlateFrame {
        let camera = plate_camera(view, f32::from_bits(self.z_far.load(Ordering::Relaxed)));
        let blowing = self.shared.wind(self.palette, &self.plate.wind.model, time);
        self.live.lock().unwrap_or_else(PoisonError::into_inner).frame(&self.plate, &camera, time, WEATHER_INTENSITY_AT_LOAD, blowing)
    }

    /// Set the screen material's block to `frame`.
    fn set(&self, frame: &PlateFrame) -> Result<(), String> {
        let tint = frame.tint_colors.as_flattened().to_vec();
        let factors = frame.dot_factors.as_flattened().to_vec();
        self.screen.set(&[("tint_colors", &tint), ("dot_factors", &factors)], &plate_vertex(frame))
    }

    /// The block as last set (tests).
    #[cfg(test)]
    pub fn block_bytes(&self) -> Vec<u8> {
        self.screen.block_bytes()
    }
}

impl MaterialPasses for H2WeatherPlateMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.screen.pass(entry, vertex)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.screen.textures(entry)
    }

    /// The plate brought to the draw's clock from its camera, then the
    /// screen material's block.
    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        if entry == PLATES_ENTRY {
            let frame = self.frame(draw.view, Some(draw.scene.constants.view.time));
            // The constants' names were checked when the frame was built
            // (`H2WeatherPlate::update`); the block keeps its last values
            // should they fail here.
            let _ = self.set(&frame);
        }
        self.screen.draw_block(entry, draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.screen.stage(id)
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.screen.blend_constant(entry)
    }
}

/// One plate element of one weather palette entry, as a screen material
/// whose values each draw sets.
pub struct H2WeatherPlate {
    pub palette: usize,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub plate: WeatherBackgroundPlate,
    pub material: Arc<H2WeatherPlateMaterial>,
}

impl H2WeatherPlate {
    /// `plate` of palette entry `palette` through `library`'s
    /// `weather.rain_snow`, its bitmaps from `source`; its wind the entry's
    /// in `shared`.
    pub fn new(library: &Library, source: &TagSource, palette: usize, plate: WeatherBackgroundPlate, shared: Arc<super::weather::H2WeatherShared>) -> Result<Self, String> {
        let stage = screen_stage(library, Role::WeatherRainSnow)?;
        let mut textures = Vec::with_capacity(stage.texture_slots.len());
        for slot in &stage.texture_slots {
            let texture = match slot {
                0 => MaterialTexture::frame(Z_TARGET, SamplerState::point_clamp()),
                1..=3 => {
                    let Some(reference) = plate.textures[*slot as usize - 1].as_ref().filter(|r| !r.path.is_empty()) else {
                        return Err(format!("weather plate: no texture {}", slot - 1));
                    };
                    bitmap_texture(source, &reference.path, 0, PLATE_SAMPLER)
                }
                other => return Err(format!("weather plate: texture slot t{other}")),
            };
            textures.push(texture);
        }
        let (blend, constant) = fog_blend();
        let screen = H2ScreenMaterial::new(stage, PLATES_ENTRY, screen_state(blend, wgpu::CompareFunction::Always), textures, Some(constant))?;
        let seed = 0x91A7_E000 ^ palette as u32;
        let material = H2WeatherPlateMaterial { screen, palette, shared, live: Mutex::new(PlateLive::new(&plate, seed)), plate: plate.clone(), z_far: AtomicU32::new(1024f32.to_bits()) };
        Ok(Self { palette, plate, material: Arc::new(material) })
    }

    /// The plate's values for `view` with no time passing (the state as the
    /// last draw left it; the first frame's still before any).
    pub fn frame(&self, view: &View, z_far: f32) -> PlateFrame {
        self.material.z_far.store(z_far.to_bits(), Ordering::Relaxed);
        self.material.frame(view, None)
    }

    /// Set the material's block for `view` (each draw sets it again at the
    /// draw's clock).
    pub fn update(&self, view: &View, z_far: f32) -> Result<(), String> {
        let frame = self.frame(view, z_far);
        self.material.set(&frame)
    }
}

/// Insert the `h2 weather plates` stage drawing `instances` right before
/// `h2 weather`, else right before `h2 transparent`; false (and nothing
/// added) without instances or either stage.
pub fn plates_stage_at(frame: &mut FrameDesc, view: View, instances: Vec<u32>) -> bool {
    if instances.is_empty() {
        return false;
    }
    let at = frame.stages.iter().position(|stage| stage.name == "h2 weather").or_else(|| frame.stages.iter().position(|stage| stage.name == "h2 transparent"));
    let Some(at) = at else { return false };
    let visible = VisibleSet { instances: instances.into_iter().map(|i| (i, 1.0)).collect(), objects: Vec::new() };
    frame.stages.insert(at, StageDesc {
        name: "h2 weather plates",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: Vec::new() },
        select: Select { tags: H2_SCREEN, pass: PassFilter::All },
        entry: PLATES_ENTRY,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view, visible: Some(visible), viewport: None })),
        ..StageDesc::default()
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;

    fn still() -> PlateFrame {
        PlateFrame { depth: [20.48, 0.0, -0.2], uv_scale: [2.0, 3.0, 4.0], uv_offset: [[0.5, 0.25], [0.0; 2], [0.0; 2]], ..PlateFrame::default() }
    }

    /// The coordinates follow `sub_6ADDF0`: the screen UV, the depth blend
    /// at every corner, each plate `offset + corner × scale` (the control:
    /// plate 1 at the far corner is its scale, not plate 0's).
    #[test]
    fn plate_coordinates_follow_the_callback() {
        let vertex = plate_vertex(&still());
        assert_eq!(vertex.coords[0].at([1.0, 0.0]), [1.0, 0.0, 0.0]);
        assert_eq!(vertex.coords[1].at([0.0, 0.0]), vertex.coords[1].at([1.0, 1.0]));
        assert_eq!(vertex.coords[1].at([1.0, 1.0]), [20.48, 0.0, -0.2]);
        assert_eq!(vertex.coords[2].at([1.0, 1.0]), [2.5, 2.25, 0.0]);
        assert_eq!(vertex.coords[3].at([1.0, 1.0]), [3.0, 3.0, 0.0]);
        assert_ne!(vertex.coords[3].at([1.0, 1.0]), vertex.coords[2].at([1.0, 1.0]));
        assert_eq!(vertex.depth, 0.0);
    }

    /// The camera's frustum height is `2/P₁₁` and its eye the view's.
    #[test]
    fn the_plate_camera_is_the_views() {
        let view = FlyingCamera::default().view([640, 480]);
        let camera = plate_camera(&view, 1024.0);
        assert!((camera.frustum_height * view.projection[1][1] - 2.0).abs() < 1e-5);
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        assert!(dot(camera.up, camera.forward).abs() < 1e-5 && (dot(camera.up, camera.up) - 1.0).abs() < 1e-4);
        assert_eq!((camera.position, camera.forward, camera.z_far), (view.position, view.forward, 1024.0));
    }

    /// The stage goes right before the particles, else before the
    /// transparents; no instances, no stage (the control).
    #[test]
    fn the_plates_stage_sits_before_the_particles() {
        use super::super::level_frame::{H2LevelOptions, h2_level_frame, z_target_stage};
        use super::super::weather::weather_stage_at;
        let view = FlyingCamera::default().view([640, 480]);
        let mut frame = h2_level_frame(&view, 0, [0.0; 3], H2LevelOptions::default(), z_target_stage(0.01, 1024.0, 0.01));
        assert!(plates_stage_at(&mut frame, view, vec![3]));
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name);
        assert_eq!(at("h2 weather plates").map(|i| i + 1), at("h2 transparent"));
        let mut with_particles = h2_level_frame(&view, 0, [0.0; 3], H2LevelOptions::default(), z_target_stage(0.01, 1024.0, 0.01));
        assert!(weather_stage_at(&mut with_particles, view, vec![5]));
        assert!(plates_stage_at(&mut with_particles, view, vec![3]));
        let names: Vec<&str> = with_particles.stages.iter().map(|stage| stage.name).collect();
        let plates = names.iter().position(|n| *n == "h2 weather plates").expect("plates");
        assert_eq!(names[plates + 1], "h2 weather");
        let stage = &with_particles.stages[plates];
        assert_eq!((stage.targets.depth, stage.entry), (None, PLATES_ENTRY));
        let mut empty = h2_level_frame(&view, 0, [0.0; 3], H2LevelOptions::default(), z_target_stage(0.01, 1024.0, 0.01));
        assert!(!plates_stage_at(&mut empty, view, Vec::new()));
        assert!(empty.stages.iter().all(|stage| stage.entry != PLATES_ENTRY));
    }

    /// The kit's `weather.rain_snow` binds four textures (`t0` the depth
    /// digits, `t1..t3` the plates) and six `cb0` rows, and takes the
    /// plate's constants by name (the control: a plate with a texture
    /// missing is refused).
    #[test]
    fn kit_rain_snow_binds() {
        let Some(root) = super::super::weather::tests::kit_exe_root() else { return };
        let library = blam_shade::dxbc::scan::cached(&root);
        let stage = screen_stage(&library, Role::WeatherRainSnow).expect("weather.rain_snow");
        eprintln!("NOTE weather.rain_snow slots {:?} rows {}", stage.texture_slots, stage.rows);
        assert_eq!((stage.texture_slots.clone(), stage.rows), (vec![0, 1, 2, 3], 6));
        let source = TagSource::LooseFolder { root: crate::core::test_kits::h2ek_tags(), game: Some(blam_tags::game::GameId::Halo2), definitions_root: crate::core::bundled::locate_definitions_root() };
        let reference = |path: &str| Some(blam_sim::tag_files::TagRef { group: "bitmap".to_owned(), path: path.to_owned() });
        let plate = WeatherBackgroundPlate {
            textures: [reference("scenarios\\bitmaps\\solo\\sentinelhq\\snow_a_4"), reference("scenarios\\bitmaps\\solo\\sentinelhq\\snow_a_4"), reference("scenarios\\bitmaps\\solo\\sentinelhq\\snow_c_4")],
            plate_z: (5.0, 50.0),
            depth_blend_z: (10.0, 60.0),
            opacity: [1.0; 3],
            flags: 6,
            tint: [[1.0; 3]; 3],
            texture_scale: [0.3, 0.2, 0.03],
            ..WeatherBackgroundPlate::default()
        };
        let built = H2WeatherPlate::new(&library, &source, 0, plate.clone(), Arc::default()).expect("plate material");
        let view = FlyingCamera::default().view([640, 480]);
        built.update(&view, 1024.0).expect("constants by name");
        let block = built.material.block_bytes();
        let float = |at: usize| f32::from_le_bytes(block[at..at + 4].try_into().unwrap());
        // dot_factors[0].x at row 3, the tint's red at row 0.
        assert_eq!((float(0), float(48)), (1.0, 1.0));
        // Kept between frames: the first frame is the still; a turn with
        // the clock standing scrolls every plate (the world slides past),
        // then time scrolls it down (the control: the still from the
        // turned camera scrolls nothing).
        let still = blam_sim::render::render_weather_halo2::plate_still(&plate, &plate_camera(&view, 1024.0), WEATHER_INTENSITY_AT_LOAD);
        assert_eq!(built.material.frame(&view, Some(1.0)), still);
        let mut camera = FlyingCamera::default();
        camera.yaw += 0.2;
        let turned = camera.view([640, 480]);
        let after = built.material.frame(&turned, Some(1.0));
        assert!(after.uv_offset.iter().all(|o| o[0].abs() > 1e-3), "a turn scrolls: {:?}", after.uv_offset);
        let still_turned = blam_sim::render::render_weather_halo2::plate_still(&plate, &plate_camera(&turned, 1024.0), WEATHER_INTENSITY_AT_LOAD);
        assert_eq!(still_turned.uv_offset, [[0.0; 2]; 3], "the control: the still is screen-locked");
        eprintln!("NOTE turned 0.2 rad: offsets {:?}", after.uv_offset);
        let missing = WeatherBackgroundPlate { textures: [None, None, None], ..plate };
        assert!(H2WeatherPlate::new(&library, &source, 0, missing, Arc::default()).is_err());
    }
}

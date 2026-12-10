//! Halo 2's weather background plates on the wgpu renderer (G-H2): each
//! `background plates` element of a drawn `weather_system` is one
//! full-screen pass of the kit's `weather.rain_snow` blob (H2-X's
//! translator), before the particles (`render_weather` M `0x6ABA80`:
//! per plate `sub_6AC660`, then `rasterizer_fullscreen_pass_draw(0,
//! sub_6ADF40, sub_6ADDF0, sub_6AE210, plate, 5, 1)`). The rules and the
//! first frame's values are the engine's
//! (`blam_sim::render::render_weather_halo2::plate_still`).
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

use std::sync::Arc;

use blam_sim::render::render_weather_halo2::{PlateCamera, PlateFrame, WEATHER_INTENSITY_AT_LOAD, WeatherBackgroundPlate, plate_still};

use super::level::bitmap_texture;
use super::level_frame::{Z_TARGET, fog_blend};
use super::screen::{H2_SCREEN, H2ScreenMaterial, ScreenCoord, ScreenVertex, screen_stage, screen_state};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::SamplerState;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{EntryName, VisibleSet};
use crate::app::model_preview::next::stages::{DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, StageView, TargetRef, TargetSet};
use crate::core::dxbc::{Library, Role};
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
    PlateCamera { position: view.position, forward: view.forward, frustum_height: if p11 != 0.0 { 2.0 / p11 } else { 2.0 }, z_far }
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

/// One plate element of one weather palette entry, as a screen material
/// whose values the frame sets per view.
pub struct H2WeatherPlate {
    pub palette: usize,
    pub plate: WeatherBackgroundPlate,
    pub material: Arc<H2ScreenMaterial>,
}

impl H2WeatherPlate {
    /// `plate` of palette entry `palette` through `library`'s
    /// `weather.rain_snow`, its bitmaps from `source`.
    pub fn new(library: &Library, source: &TagSource, palette: usize, plate: WeatherBackgroundPlate) -> Result<Self, String> {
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
        let material = H2ScreenMaterial::new(stage, PLATES_ENTRY, screen_state(blend, wgpu::CompareFunction::Always), textures, Some(constant))?;
        Ok(Self { palette, plate, material: Arc::new(material) })
    }

    /// The plate's values for `view` (the first frame's, intensity at load).
    pub fn frame(&self, view: &View, z_far: f32) -> PlateFrame {
        plate_still(&self.plate, &plate_camera(view, z_far), WEATHER_INTENSITY_AT_LOAD)
    }

    /// Set the material's block for `view`.
    pub fn update(&self, view: &View, z_far: f32) -> Result<(), String> {
        let frame = self.frame(view, z_far);
        let tint = frame.tint_colors.as_flattened().to_vec();
        let factors = frame.dot_factors.as_flattened().to_vec();
        self.material.set(&[("tint_colors", &tint), ("dot_factors", &factors)], &plate_vertex(&frame))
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
    use crate::app::model_preview::next::camera::FreeCamera;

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
        let view = FreeCamera::default().view([640, 480]);
        let camera = plate_camera(&view, 1024.0);
        assert!((camera.frustum_height * view.projection[1][1] - 2.0).abs() < 1e-5);
        assert_eq!((camera.position, camera.forward, camera.z_far), (view.position, view.forward, 1024.0));
    }

    /// The stage goes right before the particles, else before the
    /// transparents; no instances, no stage (the control).
    #[test]
    fn the_plates_stage_sits_before_the_particles() {
        use super::super::level_frame::{H2LevelOptions, h2_level_frame, z_target_stage};
        use super::super::weather::weather_stage_at;
        let view = FreeCamera::default().view([640, 480]);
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
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("kit_rain_snow_binds: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let library = crate::core::dxbc::scan::cached(&root);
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
        let built = H2WeatherPlate::new(&library, &source, 0, plate.clone()).expect("plate material");
        let view = FreeCamera::default().view([640, 480]);
        built.update(&view, 1024.0).expect("constants by name");
        let block = built.material.block_bytes();
        let float = |at: usize| f32::from_le_bytes(block[at..at + 4].try_into().unwrap());
        // dot_factors[0].x at row 3, the tint's red at row 0.
        assert_eq!((float(0), float(48)), (1.0, 1.0));
        let missing = WeatherBackgroundPlate { textures: [None, None, None], ..plate };
        assert!(H2WeatherPlate::new(&library, &source, 0, missing).is_err());
    }
}

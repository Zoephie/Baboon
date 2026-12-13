//! Reach's effect water ripples in a level (REACH-RIPPLE): an effect's
//! `render_water_ripple` (`rwrd`) part disturbs the water as the game's does.
//!
//! # What the game does (Reach 360 build, `render_water.cpp`)
//!
//! - `event_generate_part` (`0x82EB4FB8`, case `rwrd`) makes nothing to
//!   draw: as Halo 3's, it tests a 0.01 sphere 0.025 below the part's
//!   origin against the water (`water_physics_test_sphere`), takes the point
//!   straight up by the found surface distance (`point_from_line3d`), and
//!   when a player's camera is within the ripple's
//!   `water_physics_get_water_ripple_interaction_max_distance` (`0x83014D28`:
//!   the tag's `max visibility distance`, else 40) of it adds an event with
//!   no object velocity and the instance's flow
//!   (`c_water_renderer::game_interation_event_add`, `0x8277E068`).
//! - `c_water_renderer::frame_advance` (`0x8277DD88`): `ripple_check_new`,
//!   and while a ripple was added within 300 ticks `ripple_add` and
//!   `ripple_update`; `animate_water_ripples` (`0x82780148`) then runs
//!   `ripple_apply` (`0x827802A0`: explicit 58 entry 1, `albedo`, 8,192
//!   strips additively into surface 62, the pattern `rasterizer_globals`'
//!   default bitmap 11 and its array size) and `ripple_slope`
//!   (`0x82780528`: entry 9, `dynamic_light`, surface 62 into 63).
//! - The water's part function reads 63 as `tex_ripple_buffer_slope_height`
//!   while interacting (`next::games::reach::water`).
//!
//! The CPU side is Halo 3's ([`Halo3Ripples`], [`RippleState`]) run by
//! [`RippleRules::Reach`], which holds where the 360's code differs: the
//! event's flow z, the ring's count advanced twice a batch, the shader's
//! `life > −0.1`, `≤ 300` ticks, and `s_ripple`'s 128-byte layout. The
//! passes are the kit's `water\water_ripple.hlsl` translated by
//! [`ReachShaders`] (the DX11 path MCC builds: the ring a structured
//! buffer, four instances a particle), through Halo 3's
//! [`RippleMaterial`].
//!
//! Reach's water volumes are its scenario's `structure designs` (not
//! Halo 3's `structure bsps[]/structure design`), each instance's flow its
//! `flow velocity` as stored (the result `water_physics_test_sphere_result_write`,
//! `0x83011858`, copies from the instance's word 1): [`reach_water_volumes_read`].
//!
//! [inferred]: Reach's `water_physics_test_primitive` (the per-instance
//! sphere test) and `active_user_close_to_point_not_deterministic` are not
//! read; both are taken as Halo 3's ([`WaterVolumes::test_sphere`],
//! [`RippleSource::close_to`]). Only the event's x and y place a ripple, so
//! the surface height it finds does not show. Every design the scenario
//! names is taken as active, as `rain_reach`'s occluders take them. The
//! 300-tick window is counted at 60 ticks a second, Reach Sapien's
//! `game_tick_rate()` as Halo 3's (`water::game_ticks`). `ripple_add` draws the position's y offset before
//! its x; the ring here draws x first (the two are one distribution, and
//! the game's local random is not seeded deterministically).
//!
//! Left out: the rain's splash ripples (`render_splash_ripples`,
//! `0x8278E668`, explicit 153): the kit ships only their compiled shaders,
//! no source to translate, and they read earlier frames' depth and normals.
//!
//! In the kits only `levels\solo\m30\fx\drainage_pipe` (effect scenery,
//! placed once in `levels\multi\30_settlement`; its one looping event of 1 s,
//! a `fx\water_ripples\large_drips` part each pass) makes
//! ripples at rest.
//!
//! [`RippleState`]: crate::app::model_preview::next::games::halo3::water::RippleState
//! [`RippleSource::close_to`]: crate::app::model_preview::next::games::halo3::ripples::RippleSource::close_to

use std::sync::Arc;

use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;
use blam_tags::TagStruct;

use super::shaders::{ReachExplicit, ReachShaders};
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
use crate::app::model_preview::next::games::halo3::ripples::Halo3Ripples;
use crate::app::model_preview::next::games::halo3::transparents::ExplicitMaterial;
use crate::app::model_preview::next::games::halo3::water::{
    RIPPLE_APPLY_ENTRY, RIPPLE_SLOPE_ENTRY, RippleMaterial, RippleRules, WaterFrame, WaterVolume, WaterVolumes, push_screen_drawable, ripple_apply_layout_id,
    ripple_apply_mesh, ripple_apply_state, ripple_apply_textures, ripple_slope_state, ripple_slope_textures, screen_strip, screen_strip_layout,
};
use crate::app::model_preview::next::gpu::{PassState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::material::SortLayer;
use crate::app::model_preview::next::scene::{EntryName, MaterialPasses, PassRef, Scene};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::core::source::TagSource;

fn point(s: &TagStruct<'_>, name: &str) -> [f32; 3] {
    let p = s.read_point3d(name);
    [p.x, p.y, p.z]
}

/// One `structure_design`'s water instances (`physics/water instances
/// block`, `s_structure_physics_water_instance`, 84 bytes): its group's
/// name, its planes, its debug triangles' corners, and its `flow velocity`
/// as the instance's flow. `design` stands in [`WaterVolume::bsp`].
fn read_reach_design(root: &TagStruct<'_>, design: u8, out: &mut Vec<WaterVolume>) {
    let groups: Vec<Option<String>> = root
        .field_path("physics/water groups block")
        .and_then(|f| f.as_block())
        .map(|b| b.iter().map(|g| g.read_string_id("name")).collect())
        .unwrap_or_default();
    let Some(instances) = root.field_path("physics/water instances block").and_then(|f| f.as_block()) else { return };
    for instance in instances.iter() {
        let group = usize::try_from(instance.read_block_index("group")).ok().and_then(|g| groups.get(g).cloned().flatten());
        let planes = instance
            .field("water planes block")
            .and_then(|f| f.as_block())
            .map(|b| {
                b.iter()
                    .map(|e| {
                        let p = e.read_plane3d("plane");
                        [p.i, p.j, p.k, p.d]
                    })
                    .collect()
            })
            .unwrap_or_default();
        let debug_points = instance
            .field("water debug triangles block")
            .and_then(|f| f.as_block())
            .map(|b| b.iter().flat_map(|t| ["point0", "point1", "point2"].map(|n| point(&t, n))).collect())
            .unwrap_or_default();
        let flow = instance.read_vec3("flow velocity");
        // `scenario_position_underwater` (the 360's 0x82D195D8): the
        // instance's `fog color` (r, g, b) and `fog murkiness`.
        let fog = match instance.field("fog color").and_then(|field| field.value()) {
            Some(blam_tags::TagFieldData::RealArgbColor(color)) => instance.read_real("fog murkiness").map(|murkiness| ([color.red, color.green, color.blue], murkiness)),
            _ => None,
        };
        out.push(WaterVolume { bsp: design, group, planes, debug_points, velocity: [flow.i, flow.j, flow.k], fog });
    }
}

/// The water volumes of `scenario`'s structure designs (every one it
/// names, in block order; module doc), with no underwater settings (Reach
/// keeps its fog on the instance, which this does not read).
pub fn reach_water_volumes_read(p: &mut dyn TagProvider, scenario: &str) -> WaterVolumes {
    // `setup_for_frame` (the 360's 0x8277E4B8): the frame's murkiness × log2 e.
    let mut out = WaterVolumes { murkiness_scale: Some(std::f32::consts::LOG2_E), ..WaterVolumes::default() };
    let designs: Vec<String> = match p.read_tag("scenario", scenario) {
        Ok(tag) => tag
            .root()
            .field("structure designs")
            .and_then(|f| f.as_block())
            .map(|b| b.iter().filter_map(|e| e.read_tag_ref_path("structure design")).filter(|path| !path.is_empty()).collect())
            .unwrap_or_default(),
        Err(error) => {
            out.warnings.push(format!("reach water volumes: {scenario} did not read: {error:?}"));
            return out;
        }
    };
    for (index, path) in designs.iter().enumerate() {
        match p.read_tag("structure_design", path) {
            Ok(design) => read_reach_design(&design.root(), u8::try_from(index).unwrap_or(u8::MAX), &mut out.instances),
            Err(error) => out.warnings.push(format!("reach water volumes: {path} did not read: {error:?}")),
        }
    }
    out
}

/// [`reach_water_volumes_read`] for `level`'s scenario.
pub fn reach_water_volumes_load(p: &mut dyn TagProvider, level: &Level) -> WaterVolumes {
    reach_water_volumes_read(p, &level.scenario.path)
}

/// The ripple parts of `level`'s started attachments (`loader`'s) over
/// `volumes`, run by Reach's code; none without any.
pub fn reach_ripples_load(loader: &mut EffectSceneryLoader, level: &Level, p: &mut dyn TagProvider, volumes: &WaterVolumes, notes: &mut Vec<String>) -> Option<Halo3Ripples> {
    Halo3Ripples::load_with(loader, level, p, volumes, notes, RippleRules::Reach)
}

/// An explicit shader's pass as an [`ExplicitMaterial`] for meshes of
/// `layout`, drawn in `state` for `entry`, its stages kept as GLSL under
/// `label` (as `water::reach_underwater_fog` keeps the fog's).
pub fn reach_explicit_material(
    shaders: &mut ReachShaders,
    shader: ReachExplicit,
    layout: VertexLayoutId,
    state: PassState,
    entry: EntryName,
    label: &'static str,
) -> Result<ExplicitMaterial, String> {
    let pass = shaders.explicit(shader, &[])?;
    let mut stages = Vec::new();
    let mut keep = |id: ShaderId| -> Result<ShaderId, String> {
        let kept = shaders.stage(id).ok_or_else(|| format!("{label}: a stage the shaders did not keep"))?;
        let stage = ShaderStage {
            label,
            source: StageSource::Glsl { source: Arc::clone(&kept.source), fragment: kept.stage == crate::core::hlsl::emit::Stage::Pixel },
            entry: "main".to_owned(),
        };
        let id = stage.id();
        stages.push(stage);
        Ok(id)
    };
    let vertex = keep(pass.vertex)?;
    let fragment = pass.fragment.map(&mut keep).transpose()?;
    let pass = PassRef { vertex, fragment, layout, interface: pass.interface.clone(), state };
    let mut material = ExplicitMaterial::new(pass, entry, Vec::new(), SortLayer::NORMAL);
    material.stages = stages;
    Ok(material)
}

/// The two ripple passes' materials (`ripple_apply`, `ripple_slope`), made
/// once the water's frame exists, for the water layer to draw
/// (`water::reach_water_layer_with`).
#[derive(Clone, Default)]
pub struct ReachRipplePasses {
    /// `albedo`: the ring's particles into the height surface.
    pub apply: Option<Arc<dyn MaterialPasses>>,
    /// `dynamic_light`: the height's slope into the slope surface.
    pub slope: Option<Arc<dyn MaterialPasses>>,
    /// The stages their passes name.
    pub stages: Vec<ShaderStage>,
    /// What could not be made.
    pub notes: Vec<String>,
}

impl ReachRipplePasses {
    /// The kit's passes over `frame`'s ring, the slope reading `height`;
    /// `pattern` is `water::ripple_pattern`'s.
    pub fn build(shaders: &mut ReachShaders, frame: &Arc<WaterFrame>, height: TargetRef, pattern: Option<&(TagSource, String, f32)>) -> Self {
        let mut out = Self::default();
        let apply = ReachExplicit::WaterRipple("albedo");
        match reach_explicit_material(shaders, apply, ripple_apply_layout_id(), ripple_apply_state(), RIPPLE_APPLY_ENTRY, "reach ripple apply") {
            Ok(mut material) => {
                let count = pattern.map_or(1.0, |(_, _, count)| *count);
                material.textures = ripple_apply_textures(&material.texture_names(), pattern);
                out.stages.extend(material.stages.iter().cloned());
                out.apply = Some(Arc::new(RippleMaterial::new(material, Arc::clone(frame), count)));
            }
            Err(error) => out.notes.push(format!("ripple apply: {}", error.lines().next().unwrap_or(""))),
        }
        let slope = ReachExplicit::WaterRipple("dynamic_light");
        match reach_explicit_material(shaders, slope, screen_strip_layout().id(), ripple_slope_state(), RIPPLE_SLOPE_ENTRY, "reach ripple slope") {
            Ok(mut material) => {
                material.textures = ripple_slope_textures(&material.texture_names(), height);
                out.stages.extend(material.stages.iter().cloned());
                out.slope = Some(Arc::new(RippleMaterial::new(material, Arc::clone(frame), 1.0)));
            }
            Err(error) => out.notes.push(format!("ripple slope: {}", error.lines().next().unwrap_or(""))),
        }
        out
    }

    /// Add their drawables to `scene` (the apply's 8,192 instanced strips,
    /// the slope's one), tagged water and sky as every screen drawable of
    /// the water is; returns how many.
    pub fn push(&self, scene: &mut Scene) -> usize {
        let mut added = 0;
        if let Some(apply) = &self.apply {
            push_screen_drawable(scene, Arc::clone(apply), ripple_apply_mesh);
            added += 1;
        }
        if let Some(slope) = &self.slope {
            push_screen_drawable(scene, Arc::clone(slope), screen_strip);
            added += 1;
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::games::halo3::water::{
        InteractionEvent, MAXIMUM_RIPPLE_LIFE_TICKS, MAXIMUM_RIPPLE_PARTICLES, REACH_RIPPLE_PARTICLE_BYTES, RIPPLE_PARTICLE_BYTES, RippleDefinition,
        RippleParticle, RippleState, ripple_storage_bytes,
    };

    fn word(bytes: &[u8], k: usize) -> [u8; 4] {
        bytes[4 * k..4 * k + 4].try_into().unwrap()
    }

    /// `game_interation_event_add` (`0x8277E068`): Reach writes `20·|flow|²`
    /// over the flow's z when `|flow|² > 1e-4`; a still pool's event keeps
    /// its z; Halo 3's never changes it (control).
    #[test]
    fn reachs_event_writes_the_flows_square_over_its_z() {
        let flow = [0.41602513, 0.2773501, 0.0];
        let reach = RippleRules::Reach.interaction_event([1.0, 2.0, 3.0], [0.0; 3], flow);
        let squared = flow[0] * flow[0] + flow[1] * flow[1];
        assert_eq!(reach.water_velocity[..2], flow[..2]);
        assert!((reach.water_velocity[2] - 20.0 * squared).abs() < 1e-6, "{:?}", reach.water_velocity);
        let still = RippleRules::Reach.interaction_event([0.0; 3], [0.0; 3], [0.005, 0.0, 0.0]);
        assert_eq!(still.water_velocity, [0.005, 0.0, 0.0], "|flow|² 2.5e-5 is under the threshold");
        let halo3 = RippleRules::Halo3.interaction_event([1.0, 2.0, 3.0], [0.0; 3], flow);
        assert_eq!(halo3, InteractionEvent { position: [1.0, 2.0, 3.0], object_velocity: [0.0; 3], water_velocity: flow }, "control");
    }

    /// Reach's ring (`ripple_add` `0x8277F260`, `is_active_ripple_exist`
    /// `0x8277F1E8`, `ripple_update_main`): a batch of 3 lands 3 slots on
    /// and the next batch 6 further (the count moves twice a batch); a
    /// ripple is active 300 ticks on (`≤`); a particle at life −0.05 still
    /// ages. Controls: Halo 3's ring writes slots 0..3 and 3.., is calm at
    /// 300, and leaves the −0.05 particle alone.
    #[test]
    fn reachs_ring_advances_twice_and_ages_past_zero() {
        let definition = RippleDefinition { radius: 0.15, duration_min: 2.5, duration_max: 3.0, ..RippleDefinition::default() };
        let event = InteractionEvent { position: [5.0, 6.0, 0.0], ..InteractionEvent::default() };
        let batch = vec![(definition, event); 3];
        let mut mid = |lo: f32, hi: f32| (lo + hi) * 0.5;
        let alive = |state: &RippleState| -> Vec<usize> { state.particles.iter().enumerate().filter(|(_, p)| p.life > 0.0).map(|(i, _)| i).collect() };
        let mut reach = RippleState::with_rules(RippleRules::Reach);
        assert_eq!(reach.add(10, 1.0 / 30.0, &batch, &mut mid), 3);
        assert_eq!(alive(&reach), vec![3, 4, 5]);
        reach.add(11, 1.0 / 30.0, &batch, &mut mid);
        assert_eq!(alive(&reach), vec![3, 4, 5, 9, 10, 11]);
        assert!(reach.is_active(11 + MAXIMUM_RIPPLE_LIFE_TICKS) && !reach.is_active(12 + MAXIMUM_RIPPLE_LIFE_TICKS));
        let mut halo3 = RippleState::default();
        halo3.add(10, 1.0 / 30.0, &batch, &mut mid);
        halo3.add(11, 1.0 / 30.0, &batch, &mut mid);
        assert_eq!(alive(&halo3), vec![0, 1, 2, 3, 4, 5], "control: Halo 3's ring");
        assert!(!halo3.is_active(11 + MAXIMUM_RIPPLE_LIFE_TICKS), "control: Halo 3 is calm at 300");
        // `life > −0.1` ages; Halo 3's `> 0` does not.
        reach.particles[3].life = -0.05;
        halo3.particles[0].life = -0.05;
        reach.update(1.0 / 30.30303);
        halo3.update(1.0 / 30.30303);
        assert!((reach.particles[3].life - (-0.08)).abs() < 1e-5, "{}", reach.particles[3].life);
        assert_eq!(halo3.particles[0].life, -0.05, "control");
        // A step of no game time adds nothing (`game_dt > 1e-5`).
        assert_eq!(reach.add(12, 0.00001, &batch, &mut mid), 0);
        assert_eq!(halo3.add(12, 0.00001, &batch, &mut mid), 3, "control: Halo 3 takes `≥ 1e-5`");
    }

    /// `s_ripple` (kit `water\ripple.hlsl`) as `ripple_add` writes it:
    /// pattern start at word 16, foam at 20..23, flags at 24 (a word each),
    /// functions at 28; words 15, 18 and 19 the pads (0). The ring's storage
    /// is 2,048 of them back to back. Control: Halo 3's layout puts the
    /// pattern at word 15 and the drift flag at 21.
    #[test]
    fn reachs_particle_keeps_the_ripple_struct_pads() {
        let particle = RippleParticle {
            life: 2.0,
            pendulum_phase_repeat: 7.0,
            pattern_start_index: 1.5,
            pattern_end_index: 2.5,
            foam_out_radius: 0.3,
            foam_duration: 0.65,
            flag_drift: true,
            flag_foam_unit: true,
            func_rise: 2,
            func_foam: 3,
            ..RippleParticle::DEAD
        };
        let bytes = particle.reach_bytes();
        assert_eq!(bytes.len(), REACH_RIPPLE_PARTICLE_BYTES);
        let f = |k: usize| f32::from_le_bytes(word(&bytes, k));
        let i = |k: usize| i32::from_le_bytes(word(&bytes, k));
        assert_eq!((f(4), f(14), f(16), f(17), f(20), f(23)), (2.0, 7.0, 1.5, 2.5, 0.3, 0.65));
        assert_eq!((f(15), f(18), f(19)), (0.0, 0.0, 0.0), "the pads");
        assert_eq!((i(24), i(25), i(27), i(28), i(31)), (1, 0, 1, 2, 3));
        let halo3 = particle.bytes();
        assert_eq!(halo3.len(), RIPPLE_PARTICLE_BYTES);
        assert_eq!(f32::from_le_bytes(word(&halo3, 15)), 1.5, "control: Halo 3's pattern at word 15");
        assert_eq!(i32::from_le_bytes(word(&halo3, 21)), 1, "control: Halo 3's drift flag at word 21");
        let mut ring = RippleState::with_rules(RippleRules::Reach);
        ring.particles[1] = particle;
        let storage = ripple_storage_bytes(&ring);
        assert_eq!(storage.len(), MAXIMUM_RIPPLE_PARTICLES * REACH_RIPPLE_PARTICLE_BYTES);
        assert_eq!(&storage[REACH_RIPPLE_PARTICLE_BYTES..2 * REACH_RIPPLE_PARTICLE_BYTES], &bytes[..]);
        assert_ne!(ripple_storage_bytes(&RippleState::default()).len(), storage.len(), "control: Halo 3's ring is 116 a particle");
    }

    /// The ripple's own distance (`water_physics_get_water_ripple_interaction_max_distance`):
    /// above 0 it is taken, else 40. The m30 `large_drips` ripple reads its
    /// fields from the kit (its `max visibility distance` 0: 40).
    #[test]
    fn the_interaction_distance_is_the_tags_or_forty() {
        assert_eq!(RippleDefinition { interaction_distance: 12.0, ..RippleDefinition::default() }.interaction_max_distance(), 12.0);
        assert_eq!(RippleDefinition::default().interaction_max_distance(), 40.0);
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join("fx/water_ripples/large_drips.render_water_ripple");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let mut provider = SourceProvider::loose(&tags, GameId::HaloReach, &crate::core::bundled::locate_definitions_root());
        let drips = RippleDefinition::load(&mut provider, "fx\\water_ripples\\large_drips").expect("large_drips reads");
        assert_eq!((drips.flags, drips.radius, drips.amplitude, drips.duration_min, drips.duration_max), (0xF, 0.15, 0.1, 2.5, 3.0));
        assert_eq!((drips.foam_out_radius, drips.foam_duration, drips.foam_fade_function), (0.3, 0.65, 3), "the foam after Reach's extra word");
        assert_eq!(drips.interaction_max_distance(), 40.0);
    }

    /// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): Reach's underwater fog takes
    /// the water instance's own `fog color` and `fog murkiness`
    /// (`scenario_position_underwater`, the 360's 0x82D195D8), the murkiness
    /// times log2 e (`setup_for_frame`, 0x8277E4B8). 30_settlement's pool
    /// under the drainage pipe (instance 66: murkiness 1, fog (0.208, 0.271,
    /// 0.255)): a point 0.5 under its top is in it. Controls: a point 1 above
    /// is not; Halo 3's rules (no scale) keep the murkiness as authored.
    #[test]
    fn reachs_underwater_fog_is_the_instances_times_log2_e() {
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let scenario = "levels\\multi\\30_settlement\\30_settlement";
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::HaloReach, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("30_settlement loads");
        let volumes = reach_water_volumes_load(&mut provider, &level);
        let under = volumes.underwater([116.97, 226.97, 37.2]).expect("under the pool's top");
        assert!((under.murkiness - std::f32::consts::LOG2_E).abs() < 1e-5, "{under:?}");
        assert!((under.fog_color[0] - 0.2078).abs() < 1e-3 && (under.fog_color[1] - 0.2706).abs() < 1e-3, "{under:?}");
        assert!(volumes.underwater([116.97, 226.97, 38.7]).is_none(), "the control: above the water");
        let halo3 = crate::app::model_preview::next::games::halo3::water::WaterVolumes { murkiness_scale: None, ..volumes.clone() };
        assert!((halo3.underwater([116.97, 226.97, 37.2]).expect("the same pool").murkiness - 1.0).abs() < 1e-6, "the control: no scale");
    }

    /// The user's case: 30_settlement's drainage pipe (the only rest-time
    /// `rwrd` in the kit). Reach's volumes come from its structure design
    /// (Halo 3's reader finds none: the control), the pipe's part lands on
    /// instance 66's surface (top at z ≈ 37.718) with its flow, and the ring
    /// fills on the level clock within 40 units; 41 units away (control) it
    /// stays calm.
    #[test]
    fn the_settlement_drainage_pipe_ripples_its_pool() {
        use crate::app::model_preview::next::games::halo3::water::water_volumes_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let scenario = "levels\\multi\\30_settlement\\30_settlement";
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = TagSource::LooseFolder { root: tags.clone(), game: Some(GameId::HaloReach), definitions_root: definitions.clone() };
        let mut provider = SourceProvider::loose(&tags, GameId::HaloReach, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("30_settlement loads");
        let volumes = reach_water_volumes_load(&mut provider, &level);
        assert_eq!(volumes.instances.len(), 219, "the design's water instances; warnings {:?}", volumes.warnings);
        assert!(water_volumes_load(&mut provider, &level).instances.is_empty(), "control: Halo 3's reader finds no Reach water");
        let mut loader = EffectSceneryLoader::new(&source, GameId::HaloReach);
        let mut notes = Vec::new();
        let ripples = reach_ripples_load(&mut loader, &level, &mut provider, &volumes, &mut notes).unwrap_or_else(|| panic!("the pipe's part over the water; notes {notes:?}"));
        assert_eq!(ripples.sources.len(), 1, "{notes:?}");
        let pipe = &ripples.sources[0];
        assert!((pipe.surface[0] - 116.97).abs() < 0.1 && (pipe.surface[1] - 226.97).abs() < 0.1, "{:?}", pipe.surface);
        assert!((pipe.surface[2] - 37.718).abs() < 0.02, "on the pool's top: {:?}", pipe.surface);
        assert!((pipe.water_velocity[0] - 0.416).abs() < 1e-3 && (pipe.water_velocity[1] - 0.277).abs() < 1e-3, "the instance's flow: {:?}", pipe.water_velocity);
        let near = [pipe.surface[0] + 3.0, pipe.surface[1], pipe.surface[2] + 2.0];
        ripples.advance_to(1.0, near);
        let state = ripples.state.lock().unwrap();
        let live = state.particles.iter().filter(|p| p.life > 0.0).count();
        assert_eq!(state.rules, RippleRules::Reach);
        // The event lasts 1 s (`duration bounds` 1, 1), and each pass makes
        // one drip, which lives 2.5 to 3 s: two to four at once.
        assert!((2..=4).contains(&live), "a drip a pass of 1 s for the 2.5–3 s a ripple lives: {live}");
        drop(state);
        let far = reach_ripples_load(&mut loader, &level, &mut provider, &volumes, &mut notes).unwrap();
        far.advance_to(1.0, [pipe.surface[0] + 41.0, pipe.surface[1], pipe.surface[2]]);
        assert_eq!(far.state.lock().unwrap().particles.iter().filter(|p| p.life > 0.0).count(), 0, "control: 41 units off");
    }

    /// The kit's ripple passes translate (explicit 58's `albedo` and the
    /// slope's renamed `default_dynamic_light_vs`), and the apply's loader
    /// steps 32 words a particle, `s_ripple` with its pads (control: not
    /// Halo 3's 29).
    #[test]
    fn the_kit_ripple_passes_translate_and_read_the_padded_ring() {
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::app::model_preview::next::games::halo3::water::WaterSetup;
        use crate::core::game::GameId;
        let Some(root) = kit_root(GameId::HaloReach) else { return };
        let source = kit_source_at(&root, GameId::HaloReach);
        let mut shaders = ReachShaders::new(&source);
        let frame = Arc::new(WaterFrame::new(WaterSetup::default()));
        let passes = ReachRipplePasses::build(&mut shaders, &frame, TargetRef::Frame(0), None);
        assert!(passes.notes.is_empty(), "{:?}", passes.notes);
        assert!(passes.apply.is_some() && passes.slope.is_some());
        let apply_vertex = passes
            .stages
            .iter()
            .find_map(|stage| match &stage.source {
                StageSource::Glsl { source, fragment: false } if stage.label == "reach ripple apply" => Some(Arc::clone(source)),
                _ => None,
            })
            .expect("the apply's vertex stage");
        let words = REACH_RIPPLE_PARTICLE_BYTES / 4;
        assert!(apply_vertex.contains(&format!("int w = i * {words};")), "ripple_apply's loader steps another stride than {words} words");
        assert!(!apply_vertex.contains(&format!("int w = i * {};", RIPPLE_PARTICLE_BYTES / 4)), "control: not Halo 3's 29");
        let mut scene = Scene::default();
        assert_eq!(passes.push(&mut scene), 2);
        assert_eq!(scene.instances.len(), 2);
    }
}

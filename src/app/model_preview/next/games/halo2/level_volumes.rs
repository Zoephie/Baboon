//! Halo 2's light volumes and liquids on a level's objects (H2-FX-AUDIT).
//!
//! An object's `light_volume` (`MGS2`) and `liquid` (`tdtl`) attachments,
//! and the `MGS2`/`tdtl` parts of the effects it starts, are no particles:
//! `effect_generate_part` (MCC halo2_mcc_tool 0x7CEB90) returns on both, and
//! the render submit (0x7CE6E0, `render_submit_special_model_groups`) draws
//! them at their markers each frame (0x8E19B0, 0xAFA870), as the object
//! preview does (`games::halo2::object_sprites`); object antennas
//! (`draw_antennas`) draw the same way. A level drew only the
//! particle systems, so the census's 90 placements of light volumes at rest
//! (the 01b/03a capital ships' engines, 06a's sentinel conduits, phantoms'
//! antigrav) were missing.
//!
//! - **What.** Each created object's volumes and liquids as its object
//!   preview reads them (`h2.light_volumes`, `h2.liquids`), at its
//!   placement, in its model's rest pose (the skinning rows the level's
//!   flares read), valued by the object's functions at rest
//!   (`H2ObjectState::values`) as its flares are.
//! - **Quads.** Worked on the CPU per view as the object view works them
//!   (`H2LightVolume::quads`, `H2LiquidAt::quads`): the view taken into the
//!   object's space, the quads built there and their corners carried to the
//!   world.
//! - **Drawing.** Through the particle program with a plain look of the
//!   quad's map: a volume additive when `fuzzy`, else premultiplied; a
//!   liquid premultiplied (`gen3_set_blend`, the object view's looks). One
//!   part each, tagged `PARTICLES`, in its object's cluster, sorting from
//!   its object's origin.
//! - **Fog.** None, as the game: `rasterizer_light_volumes.cpp` and
//!   `rasterizer_liquid.cpp` draw through the widget path
//!   (`rasterizer_dx11_widgets.cpp` `sub_B35090`: vertex shader 10, pixel
//!   shader 39, no fog constants set).
//! - **Clock.** The quads are worked at the still's moment, and at the
//!   level's clock once it runs ([`LevelSpriteFeed::advance_to`],
//!   `advance_level`).

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::objects::antennas::Antenna;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_sim::render::render_quads::AntennaQuad;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::render::render_blend::Gen3Blend;
use blam_sim::effects::light_volumes_halo2::H2LightVolume;
use blam_sim::objects::lights_halo2::AttachmentDraw;
use blam_sim::effects::liquid_halo2::H2LiquidAt;
use blam_sim::effects::liquid_halo2::LiquidScratch;
use blam_sim::render::render_view::View;
use blam_render::effects::effects::add_part;
use blam_render::effects::effects::placeholder_mesh;
use blam_render::effects::particle_emitter_material::CornerFeed;
use blam_render::effects::particle_emitter_material::MaterialFeed;
use blam_render::effects::particle_emitter_material::ParticleMaterial;
use blam_render::effects::effect_scenery_halo1::ce_world_corners;
use blam_render::effects::effect_scenery_halo1::local_frame;
use blam_render::effects::particle_emitter::pack_corners;
use blam_sim::render::render_view::view_frame_of;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::transform_point;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render::render_scene::Scene;
use blam_sim::effects::particles::ParticleCorner;
use blam_sim::effects::particles::SpriteShader;

/// Where a part's corners reach: anywhere (no bounds to cull by).
const REACH: f32 = 1.0e5;

/// The corners a part holds: a volume's sprites (`sprites[256]`) or a
/// liquid arc's, two triangles each.
const CORNERS: u32 = 256 * 6;

/// What a placed object's sprites are worked from.
pub struct LevelSpriteSource {
    /// The object's space to the world.
    pub to_world: [f32; 12],
    /// Its function values at rest (its flares' and lights'), if it has
    /// functions.
    pub values: Option<Arc<FunctionValues>>,
    /// Its four change colours at rest.
    pub change_colors: [[f32; 3]; 4],
    /// Its model's rest-pose skinning rows.
    pub rows: Option<Arc<[[f32; 4]]>>,
    /// The level's clock the quads are worked at.
    pub time: f32,
    /// The object's cluster, which its parts join.
    pub cluster: Option<(u8, u16)>,
}

/// One drawn part: a volume (its index in its tag), a liquid's arc, or an
/// antenna widget.
pub enum LevelSprite {
    Volume { source: Arc<LevelSpriteSource>, at: H2LightVolume, volume: usize },
    Liquid { source: Arc<LevelSpriteSource>, at: H2LiquidAt, arc: usize },
    Antenna { source: Arc<LevelSpriteSource>, antenna: Antenna },
}

impl LevelSprite {
    fn source(&self) -> &LevelSpriteSource {
        match self {
            Self::Volume { source, .. } | Self::Liquid { source, .. } | Self::Antenna { source, .. } => source,
        }
    }

    /// Its map and blend, the object view's (module doc); none without a map
    /// (`draw_volume`: nothing drawn).
    fn look(&self) -> Option<(Arc<Image>, Gen3Blend)> {
        match self {
            Self::Volume { at, volume, .. } => {
                let volume = at.volumes().get(*volume)?;
                Some((volume.bitmap()?.clone(), if volume.fuzzy() { Gen3Blend::Additive } else { Gen3Blend::PreMultiplied }))
            }
            Self::Liquid { at, arc, .. } => Some((at.arcs().get(*arc)?.bitmap()?.clone(), Gen3Blend::PreMultiplied)),
            // `draw_antennas`: `SRC_ALPHA, ONE_MINUS_SRC_ALPHA` (Halo 2's
            // antennas have no spring).
            Self::Antenna { antenna, .. } => Some((Arc::clone(&antenna.image), Gen3Blend::AlphaBlend)),
        }
    }

    /// Its quads seen from `view` (in the object's space), at `time`
    /// (the source's still moment when none).
    fn quads(&self, view: &View, time: Option<f32>) -> Vec<AntennaQuad> {
        let source = self.source();
        let time = time.unwrap_or(source.time);
        let local = local_frame(&source.to_world, &view_frame_of(view));
        let values = source.values.as_deref();
        let bones = source.rows.as_deref();
        match self {
            Self::Volume { at, volume, .. } => {
                let Some(volume) = at.volumes().get(*volume) else { return Vec::new() };
                let draw = AttachmentDraw { values, change_colors: &source.change_colors, bones, view: &local, time, onset: 0.0 };
                let mut quads = Vec::new();
                at.quads(volume, draw, &mut quads);
                quads
            }
            Self::Liquid { at, arc, .. } => {
                let Some(arc) = at.arcs().get(*arc) else { return Vec::new() };
                let mut scratch = LiquidScratch::default();
                at.quads(arc, values, bones, &local, time, &mut scratch);
                std::mem::take(&mut scratch.quads)
            }
            // At rest: no tip (no spring in Halo 2).
            Self::Antenna { antenna, .. } => antenna.quads(bones, &local, None),
        }
    }

    /// Its triangles seen from `view` at `time`, in the world.
    fn corners(&self, view: &View, time: Option<f32>) -> Vec<ParticleCorner> {
        let to_world = self.source().to_world;
        self.quads(view, time).iter().flat_map(|quad| ce_world_corners(quad.corners, quad.color, &to_world, [0.0, 0.0, 1.0])).collect()
    }
}

#[derive(Default)]
struct FeedState {
    view: Option<View>,
    /// The level's live clock (`advance_level`), in place of each part's
    /// still moment once it runs.
    time: Option<f32>,
    parts: Vec<StorageData>,
    drawn: Vec<usize>,
}

/// The parts' corners for the views they are drawn from.
pub struct LevelSpriteFeed {
    parts: Vec<LevelSprite>,
    state: Mutex<FeedState>,
}

impl LevelSpriteFeed {
    fn lock(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn refresh(&self, state: &mut FeedState, view: &View) {
        let same = state.view.as_ref().is_some_and(|last| View { size: [0, 0], ..*last } == View { size: [0, 0], ..*view });
        if same {
            return;
        }
        let built: Vec<Vec<ParticleCorner>> = self.parts.iter().map(|part| part.corners(view, state.time)).collect();
        state.drawn = built.iter().map(Vec::len).collect();
        state.parts = built.iter().map(|corners| StorageData::new(Arc::from(pack_corners(corners)))).collect();
        state.view = Some(*view);
    }

    /// Draw at the level's live clock `time` (`advance_level`), dropping
    /// the corners kept for another moment: an effect part's volume fades
    /// over its event, a liquid's noise moves.
    pub fn advance_to(&self, time: f32) {
        let mut state = self.lock();
        if state.time != Some(time) {
            state.time = Some(time);
            state.view = None;
        }
    }

    /// Each part's object's origin in the world, in part order.
    #[cfg(test)]
    pub fn origins(&self) -> Vec<[f32; 3]> {
        self.parts.iter().map(|part| transform_point(&part.source().to_world, [0.0; 3])).collect()
    }

    /// Each part's corners seen from `view` (worked now, for tests).
    #[cfg(test)]
    pub fn corners_from(&self, view: &View) -> Vec<Vec<ParticleCorner>> {
        self.parts.iter().map(|part| part.corners(view, None)).collect()
    }
}

impl CornerFeed for LevelSpriteFeed {
    fn corners(&self, part: usize, view: &View) -> StorageData {
        let mut state = self.lock();
        self.refresh(&mut state, view);
        state.parts.get(part).cloned().unwrap_or_else(|| StorageData::new(Arc::from(Vec::new())))
    }
}

/// A level's light volumes and liquids in its scene (module doc).
pub struct Halo2LevelSprites {
    pub feed: Arc<LevelSpriteFeed>,
    /// Each part's scene instance, in part order.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub instances: Vec<u32>,
    /// Volumes and liquid arcs drawn.
    pub volumes: usize,
    pub liquids: usize,
    pub antennas: usize,
}

impl Halo2LevelSprites {
    /// Every volume and liquid arc of `sources` (each with the object's
    /// volumes and liquids) that has a map, as its own part of `scene`;
    /// none when none draws.
    #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
    pub fn attach(sources: Vec<(Arc<LevelSpriteSource>, Vec<H2LightVolume>, Vec<H2LiquidAt>, Vec<Antenna>)>, scene: &mut Scene) -> Option<Self> {
        let mut parts = Vec::new();
        for (source, volumes, liquids, antennas) in sources {
            for antenna in antennas {
                parts.push(LevelSprite::Antenna { source: Arc::clone(&source), antenna });
            }
            for at in volumes {
                for volume in 0..at.volumes().len() {
                    parts.push(LevelSprite::Volume { source: Arc::clone(&source), at: at.clone(), volume });
                }
            }
            for at in liquids {
                for arc in 0..at.arcs().len() {
                    parts.push(LevelSprite::Liquid { source: Arc::clone(&source), at: at.clone(), arc });
                }
            }
        }
        let mut kept = Vec::new();
        let mut looks = Vec::new();
        for part in parts {
            let Some((map, blend)) = part.look() else { continue };
            let mut look = SpriteShader::plain(blend);
            // Halo 2's maps are sampled as stored (no sRGB curve).
            look.base_map = Some((map, ImageTexels::Linear, None));
            looks.push(Arc::new(look));
            kept.push(part);
        }
        if kept.is_empty() {
            return None;
        }
        let volumes = kept.iter().filter(|part| matches!(part, LevelSprite::Volume { .. })).count();
        let antennas = kept.iter().filter(|part| matches!(part, LevelSprite::Antenna { .. })).count();
        let liquids = kept.len() - volumes - antennas;
        #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
        let places: Vec<([f32; 3], Option<(u8, u16)>)> = kept.iter().map(|part| (transform_point(&part.source().to_world, [0.0; 3]), part.source().cluster)).collect();
        let feed = Arc::new(LevelSpriteFeed { parts: kept, state: Mutex::new(FeedState::default()) });
        let mut instances = Vec::with_capacity(looks.len());
        for (part, (look, (origin, cluster))) in looks.into_iter().zip(places).enumerate() {
            // No depth copy in Halo 2's frame: no soft fade.
            let material = ParticleMaterial::new(look, [[0.0; 4]; 10], 0.0, None, MaterialFeed { feed: feed.clone(), part, sort_offset: 0.0 });
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: Arc::new(material) });
            let mesh = placeholder_mesh(CORNERS, id, origin, Aabb { min: [-REACH; 3], max: [REACH; 3] });
            instances.push(add_part(scene, mesh, cluster));
        }
        Some(Self { feed, instances, volumes, liquids, antennas })
    }
}

#[cfg(test)]
mod tests {
    use blam_sim::camera::flying_camera::FlyingCamera;
    use crate::app::model_preview::next::level::halo2_compose::build_halo2_level_scene;

    /// H2-FX-AUDIT (kit): the warthog's antenna, placed 100 units east,
    /// is a part of the level drawn where the object view draws it, carried
    /// to the placement (its corners 100 units east of the object view's,
    /// from the same view taken along). Control: an object with no antenna
    /// brings no part.
    #[test]
    fn halo2_level_antennas_draw_at_their_placement() {
        use std::sync::Arc;
        use blam_tags::game::GameId;
        use crate::app::model_preview::harness::kit::{kit_preview, kit_root};
        use blam_render::render::render_scene::Scene;
        use super::{Halo2LevelSprites, LevelSpriteSource};
        let Some(root) = kit_root(GameId::Halo2) else { return };
        let warthog = kit_preview(&root, GameId::Halo2, "objects\\vehicles\\warthog\\warthog", "vehicle", *b"vehi");
        let antennas = warthog.model.antennas.clone();
        assert!(!antennas.is_empty(), "the warthog has an antenna");
        let mut to_world = blam_sim::math::bounds::IDENTITY_TRANSFORM;
        to_world[9] = 100.0;
        let source = |to_world: [f32; 12]| Arc::new(LevelSpriteSource { to_world, values: None, change_colors: [[1.0; 3]; 4], rows: None, time: 0.0, cluster: None });
        let mut scene = Scene::default();
        let placed = Halo2LevelSprites::attach(vec![(source(to_world), Vec::new(), Vec::new(), antennas.clone())], &mut scene).expect("the antenna draws");
        assert_eq!(placed.antennas, antennas.len());
        let camera = |x: f32| FlyingCamera { position: blam_tags::math::RealPoint3d { x, y: -6.0, z: 1.5 }, yaw: std::f32::consts::FRAC_PI_2, pitch: 0.0, fov_y: 1.2, speed: 1.0 };
        let moved = placed.feed.corners_from(&camera(100.0).view([640, 360]));
        let mut own_scene = Scene::default();
        let own = Halo2LevelSprites::attach(vec![(source(blam_sim::math::bounds::IDENTITY_TRANSFORM), Vec::new(), Vec::new(), antennas)], &mut own_scene).expect("the antenna draws");
        let at_origin = own.feed.corners_from(&camera(0.0).view([640, 360]));
        assert!(!moved[0].is_empty() && moved[0].len() == at_origin[0].len());
        for (a, b) in moved[0].iter().zip(&at_origin[0]) {
            assert!((a.place[0] - b.place[0] - 100.0).abs() < 1e-3 && (a.place[1] - b.place[1]).abs() < 1e-3, "carried to the placement");
        }
        let mut empty = Scene::default();
        assert!(Halo2LevelSprites::attach(vec![(source(to_world), Vec::new(), Vec::new(), Vec::new())], &mut empty).is_none(), "control: nothing to draw");
    }

    /// H2-FX-AUDIT (kit): ascension's `distortion_ripple` system carries
    /// `expensive visibility`, so its parts stand in no cluster and every
    /// view draws them (`sub_815E80` tests them against the whole view, not
    /// their cluster). Control: the level's other effect parts keep their
    /// object's cluster.
    #[test]
    fn halo2_expensive_systems_leave_the_cluster_cull() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        use blam_render::render::views::render_player_view::LevelSource;
        let scenario = "scenarios\\multi\\ascension\\ascension";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("ascension loads");
        let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
        let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        println!("ascension: {} effect instances, expensive {:?}", part.effects.len(), part.expensive_effects);
        assert!(!part.expensive_effects.is_empty(), "the distortion ripple is expensive");
        assert!(part.expensive_effects.iter().all(|&i| scene.scene.instances[i as usize].cluster.is_none()));
        let others: Vec<u32> = part.effects.clone().filter(|i| !part.expensive_effects.contains(i)).collect();
        assert!(!others.is_empty() && others.iter().any(|&i| scene.scene.instances[i as usize].cluster.is_some()), "control: the rest keep their clusters");
    }

    /// 06a (kit): the sentinel conduits' and constructor emitters' light
    /// volumes, attachments of scenery placed at load, are parts of the
    /// level, and a conduit's draws from a view beside it. Control: the two
    /// phantoms (placed `not automatically`, made by the script) bring no
    /// part though their `antigrav` volumes read the same way.
    #[test]
    fn halo2_level_objects_draw_their_light_volumes() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        use blam_render::render::views::render_player_view::LevelSource;
        let scenario = "scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
        // Sapien's `not automatically` option, so the script's phantoms are
        // among the level's objects (and the control can tell).
        let options = CreationOptions { not_automatically: true, ..CreationOptions::default() };
        let level = level_load(&provider, scenario, None, &options).expect("06a loads");
        let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
        let source = LevelSource { tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        let sprites = part.sprites.as_ref().expect("06a's objects bring light volumes");
        println!("06a: {} volumes, {} liquid arcs", sprites.volumes, sprites.liquids);
        let origins = sprites.feed.origins();
        let near = |at: [f32; 3], p: [f32; 3]| (0..3).all(|k| (at[k] - p[k]).abs() < 0.01);
        // A conduit (scenery 344, `conduit_long`) and its view from 12 units
        // along -x, level with it.
        let conduit = [-422.3052, 95.10681, 15.25];
        let at = origins.iter().position(|&o| near(o, conduit)).expect("the conduit's volume is a part");
        let camera = FlyingCamera { position: blam_tags::math::RealPoint3d { x: conduit[0] - 12.0, y: conduit[1], z: conduit[2] }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 };
        let view = camera.view([640, 360]);
        let corners = sprites.feed.corners_from(&view);
        println!("conduit: {} corners", corners[at].len());
        assert!(!corners[at].is_empty(), "the conduit's volume draws from beside it");
        // In the one transparent list: its material answers the transparent
        // stage's entry, and no longer the particle stage's (the control: it
        // would draw twice).
        {
            use blam_render::render_methods::render_method_submit::VertexKind;
            let instance = &scene.scene.instances[sprites.instances[at] as usize];
            let mesh = &scene.scene.meshes[instance.mesh.0 as usize];
            let material = &scene.scene.materials[mesh.desc.parts[0].material.0 as usize].passes;
            let transparent = crate::app::model_preview::next::games::halo2::level_frame::transparent_entry();
            assert!(material.pass(transparent, VertexKind::World).is_some(), "sorted with the transparents");
            assert!(material.pass(blam_render::effects::particle_emitter::PARTICLE_ENTRY, VertexKind::World).is_none(), "control: not drawn again in a stage of its own");
        }
        // The control: the script's phantoms.
        let phantoms = [[-480.69003, 26.055235, 54.243134], [-480.84216, 21.950102, 54.243423]];
        let waiting = level.scenario.placements.iter().filter(|p| phantoms.iter().any(|&q| near(q, [p.position.x, p.position.y, p.position.z]))).collect::<Vec<_>>();
        assert!(!waiting.is_empty() && waiting.iter().all(|p| p.flags.not_automatically), "06a places its phantoms for the script");
        let made = level.objects.iter().filter(|o| phantoms.iter().any(|&q| { let p = &level.scenario.placements[o.placement as usize]; near(q, [p.position.x, p.position.y, p.position.z]) })).count();
        assert!(made > 0, "the option makes the phantoms objects");
        assert!(origins.iter().all(|&o| phantoms.iter().all(|&q| !near(o, q))), "a script's phantom brings no volume at rest");
    }
}

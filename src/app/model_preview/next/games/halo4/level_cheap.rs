//! Halo 4's cheap particles in a level (H4-FX-2): what the started effects'
//! `cpem` parts emit, through Reach's level cheap particles
//! ([`crate::app::model_preview::next::games::reach::level_cheap`]).
//!
//! `EffectsSubmitCheapParts` (MCC 0x14037A7B0) walks every live effect's
//! running events each frame; the `cpem` case of
//! `EffectsSubmitCheapAttachment` (MCC 0x14036B960) adds an active emitter
//! (MCC 0x1403829C0) at every location instance of the part, at the effect's
//! scale A × B where the part's flags (0x20) take them, with its lightprobe's
//! intensity (`s_lightmap_sample::get_intensity`, MCC 0x1408E71A0; 1 when
//! the effect has none). Unlike the `gldf` and `ligh` cases it asks nothing
//! of the event's duration (`cheap_needs_event_duration`). The one global
//! `s_cheap_particle_system` draws them in `c_player_view::render` (MCC
//! 0x1408B63C0) right after `render_transparents` (MCC 0x140383510, "cheap
//! particles render"), as Reach's does.
//!
//! The hosts are each object's started attachments (lit by its root
//! object's sample, as `effect_lightprobe_update_from_effect` adopts it) and
//! each `structure_meta` flag's effect, on its spawn's stand-in object at
//! the flag and lit by the flag's own sample. An effect at a flag has no
//! object: its emitters' spawn reads the render time and the roll (MCC
//! 0x1403839A0). The particle render is H4EK's `cheap_particles_render.fx`
//! (the kit's `cheap_particles_render` material shader source): Reach's,
//! with the size from the type's `TYPE_DATA_SIZE` row and the exposures
//! `lerp(ps_view_exposure.x, ps_view_self_illum_exposure.y, a)`
//! ([`CheapExposure::Halo4`]).

use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4AttachedAtFlag, Halo4LevelAssembly};

use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use blam_sim::effects::cheap_attachments_reach::{CheapHost, object_hosts};
use crate::core::source::TagSource;

pub use crate::app::model_preview::next::games::reach::level_cheap::CheapExposure;

/// Every object of `objects` and every spawned flag effect of `flags` as a
/// cheap particle host (module doc).
pub(in crate::app::model_preview) fn h4_cheap_hosts(
    objects: &Halo3LevelObjects,
    assembly: &Halo4LevelAssembly,
    flags: &[&Halo4AttachedAtFlag],
    source: &TagSource,
    definitions: &std::path::Path,
) -> Vec<CheapHost> {
    use blam_sim::render::render_exposure::effect_probe_intensity;
    // An attachment's lightprobe is its root object's cached lighting.
    let intensity_of = |index: usize| {
        let object = objects.objects.get(index)?;
        let root = objects.objects.get(object.root as usize).map_or(object.created, |root| root.created);
        let sample = assembly.object_lights.get(root as usize).and_then(|light| light.sample.as_ref());
        Some(effect_probe_intensity(sample))
    };
    let reader = crate::app::model_preview::load::TagReader::new(source);
    let mut hosts = object_hosts(objects, &reader, &intensity_of);
    for flag in flags {
        let sample = assembly.effects.iter().position(|known| std::ptr::eq(known, *flag)).and_then(|at| assembly.effect_samples.get(at)).and_then(Option::as_ref);
        hosts.extend(flag_host(&reader, flag, effect_probe_intensity(sample), definitions));
    }
    hosts
}

/// A flag's effect as a host: its spawn's stand-in object at the flag, lit
/// at `intensity`, with no object.
fn flag_host(reader: &crate::app::model_preview::load::TagReader, flag: &Halo4AttachedAtFlag, intensity: f32, definitions: &std::path::Path) -> Option<CheapHost> {
    let path = flag.tag.path.as_str();
    let object = crate::app::model_preview::next::effects::weather::stand_in_object(definitions, crate::app::model_preview::next::games::halo4::engine_game(reader.source().game()), path).ok()?;
    let effect = reader.load(path, "effect", *b"effe").ok()?;
    let names: Vec<String> = std::iter::once(String::new())
        .chain(blam_sim::tag_files::tag_fields::elements(effect.root(), "locations").into_iter().map(|location| blam_sim::effects::effects::marker_name(location, "marker name")))
        .collect();
    Some(CheapHost {
        tag: Arc::new(object),
        markers: flag_world_markers(&names, flag.position, flag.facing),
        origin: flag.position,
        cluster: None,
        intensity: Some(intensity),
        object: None,
    })
}

/// [`blam_sim::scenario::structure_meta_halo4::flag_markers`] placed at the flag: each at the flag's
/// frame (`flag_transform`).
fn flag_world_markers(names: &[String], position: [f32; 3], facing: [f32; 3]) -> Vec<RenderModelPreviewMarker> {
    let m = blam_sim::scenario::structure_meta_halo4::flag_transform(position, facing);
    let axes = [[m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]];
    blam_sim::scenario::structure_meta_halo4::flag_markers(names)
        .into_iter()
        .map(|marker| RenderModelPreviewMarker { position, axes, ..marker })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flag's markers stand at the flag, turned by its facing (the
    /// control: no facing keeps the unturned frame).
    #[test]
    fn flag_markers_stand_at_the_flag() {
        let names = vec![String::new(), "marker".to_owned()];
        let still = flag_world_markers(&names, [1.0, 2.0, 3.0], [0.0; 3]);
        assert_eq!(still.len(), 2);
        assert!(still.iter().all(|m| m.position == [1.0, 2.0, 3.0]));
        assert_eq!(still[0].axes[0], [1.0, 0.0, 0.0]);
        let turned = flag_world_markers(&names, [0.0; 3], [std::f32::consts::FRAC_PI_2, 0.0, 0.0]);
        assert!(turned[0].axes[0][0].abs() < 1e-6 && (turned[0].axes[0][1] - 1.0).abs() < 1e-6, "{:?}", turned[0].axes);
    }

    /// With the Halo 4 kit: z05_cliffside's spark burst (a `structure_meta`
    /// flag's effect) brings its `cpem` emitters into the level's cheap
    /// particles, one part for the flag and no object. The controls: the
    /// warhouse grav lift (cheap light and particles, no `cpem`) and no host
    /// make none.
    #[test]
    fn cliffside_spark_burst_flag_emits_cheap_particles() {
        use crate::app::model_preview::next::games::reach::level_cheap::ReachLevelCheap;
        use blam_sim::tag_files::TagRef;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo4) else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let objects = Halo3LevelObjects::default();
        let flag = |path: &str| Halo4AttachedAtFlag { bsp: 0, position: [1.0, 2.0, 3.0], facing: [0.0; 3], tag: TagRef { group: "effect".to_owned(), path: path.to_owned() } };
        let attach = |hosts: Vec<CheapHost>| {
            let mut scene = crate::app::model_preview::next::scene::Scene::default();
            let exposure = CheapExposure::Halo4(Arc::new(crate::app::model_preview::next::games::halo4::level_frame::H4Exposure::preview()));
            ReachLevelCheap::attach_hosts(&objects, hosts, &source, &mut scene, 0.0, blam_sim::game::game_time::STILL_TIME, exposure)
        };
        let sparks = flag("levels\\multi\\z05_cliffside\\fx\\sparks\\spark_burst");
        let host = flag_host(&reader, &sparks, 1.0, &definitions).expect("the flag's stand-in");
        assert!(host.object.is_none() && host.markers.iter().all(|m| m.position == sparks.position));
        let cheap = attach(vec![host]).expect("the spark burst's cheap particles");
        println!("spark burst: {:?}", cheap.notes);
        assert!(cheap.emitters >= 1, "its cpem part is read");
        assert_eq!(cheap.instances.len(), 1);
        assert!(cheap.objects.is_empty(), "a flag's effect has no object");
        let lift = flag("levels\\multi\\ca_warhouse\\fx\\ca_gravlift_warhouse_01a");
        let lift = flag_host(&reader, &lift, 1.0, &definitions).expect("the grav lift's stand-in");
        assert!(attach(vec![lift]).is_none(), "the control: no cpem, no cheap particles");
        assert!(attach(Vec::new()).is_none(), "the control: no host");
    }
}

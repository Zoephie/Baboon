//! Render models and particle models as preview geometry are the engine's
//! (`models::render_models`: `render_model_object`, `particle_model_object`);
//! the `.model` an object stands for is found here.

use crate::app::TagSource;
use crate::app::editor::is_object_family_group;
use crate::app::editor::object_reference;
use crate::app::export::load_referenced_tag_from_source;
use blam_tags::TagFile;

/// The `.model` an object stands for. `None` for any other tag, which is its
/// own model, and for a Halo CE object, which has no `.model` to name.
pub(in crate::app::model_preview) fn preview_model_tag(
    source: &TagSource,
    tag: &TagFile,
) -> Result<Option<TagFile>, String> {
    if !is_object_family_group(tag.header.group_tag, source.game())
        || blam_tags::game::Game::of(tag) == blam_tags::game::Game::Halo1
    {
        return Ok(None);
    }
    let reference = object_reference(tag, "model").ok_or("This object references no model.")?;
    load_referenced_tag_from_source(source, &reference, "model", *b"hlmt")
        .map(Some)
        .map_err(|error| format!("Could not load {reference}.model: {error}"))
}

// A render model's and a particle model's geometry, its part rules and sort,
// its skeleton and markers are the engine's (`models::render_models`).
pub(in crate::app::model_preview) use blam_sim::models::render_models::{
    PartRule, PartSort, node_world_transforms as preview_node_world_transforms,
    render_model_geometry_at as build_render_preview_at,
    render_model_to_loaded as render_model_to_preview, skeleton_nodes as preview_skeleton_nodes,
};
#[allow(unused_imports)]
pub(in crate::app::model_preview) use blam_sim::models::render_models::part_draws;
pub(in crate::app) use blam_sim::models::render_models::render_model_geometry as build_render_preview;

/// Kit tests of the engine's render model geometry, read through the
/// preview's kit sources.
#[cfg(test)]
mod kit_tests {
    use super::*;
    use blam_tags::RenderModel;


    /// Halo 3 parts follow `part_is_renderable`; a Reach render model, whose
    /// parts carry `specialized render`, keeps every part, since Reach's rule
    /// differs and those parts have renderers of their own.
    #[test]
    fn the_halo_3_part_rule_stays_with_halo_3_render_models() {
        use blam_tags::game::GameId;
        let mode = u32::from_be_bytes(*b"mode");
        let cases = [
            (crate::core::test_kits::h3ek_tags(), GameId::Halo3, r"objects\vehicles\warthog\warthog", PartRule::Renderable),
            (crate::core::test_kits::hrek_tags(), GameId::HaloReach, r"objects\vehicles\human\warthog\warthog", PartRule::Every),
        ];
        let mut ran = 0;
        for (tags, game, path, expected) in cases {
            let file = tags.join(path.replace('\\', "/")).with_extension("render_model");
            if !file.is_file() {
                eprintln!("skipping {game:?}: {} not found", file.display());
                continue;
            }
            let tag = crate::core::source::read_tag_at_path(&file, Some(game), None, mode).expect("read the render model");
            assert_eq!(PartRule::of_tag(&tag), expected, "{game:?}");
            ran += 1;
        }
        eprintln!("ran {ran}");
    }

    /// A Reach kit's render model sorts its transparent parts as Halo 3's
    /// do (the region rule), while the same tag with no known game, or a
    /// Halo 4 kit's, stays on the posed-middle rule (h3sort: Reach matches
    /// Halo 3 per IDA; Halo 4 adds a material offset not carried).
    #[test]
    fn a_reach_render_model_sorts_by_region_and_halo_4s_does_not() {
        use blam_tags::game::GameId;
        let mode = u32::from_be_bytes(*b"mode");
        let cases = [
            (crate::core::test_kits::hrek_tags(), GameId::HaloReach, r"objects\vehicles\human\warthog\warthog"),
            (crate::core::test_kits::kit_tags(GameId::Halo4), GameId::Halo4, r"objects\vehicles\human\warthog\warthog"),
        ];
        let mut ran = 0;
        for (tags, game, path) in cases {
            let file = tags.join(path.replace('\\', "/")).with_extension("render_model");
            if !file.is_file() {
                eprintln!("skipping {game:?}: {} not found", file.display());
                continue;
            }
            let tag = crate::core::source::read_tag_at_path(&file, Some(game), None, mode).expect("read the render model");
            let meshes = RenderModel::derive_render_meshes(&tag).expect("derive the meshes");
            let region = matches!(PartSort::of_tag(&tag, &meshes, Some(game)), PartSort::Region(_));
            assert_eq!(region, game == GameId::HaloReach, "{game:?}");
            assert_eq!(PartSort::of_tag(&tag, &meshes, None), PartSort::Unsorted, "{game:?} with no game");
            ran += 1;
        }
        eprintln!("ran {ran}");
    }

}

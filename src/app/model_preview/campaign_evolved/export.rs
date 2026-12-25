//! A Campaign Evolved model's Unreal meshes: for a load of the preview
//! ([`UnrealMeshes`]), and as the JMS the export writes.

use blam_render::main::preview_load::ForeignModel;
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::models_campaign_evolved::load_campaign_evolved;
use blam_sim::tag_files::{LoadedTag, Tags};

use crate::app::{TagEntry, TagSource};
use crate::core::source::{TagEntryLocation, intern_group_name};

pub(in crate::app) use blam_sim::models::models_campaign_evolved::campaign_evolved_render_jms;

/// The meshes a Campaign Evolved `.model` names through its skeleton model,
/// from the mounted containers of `source`.
pub(in crate::app::model_preview) struct UnrealMeshes {
    pub(in crate::app::model_preview) source: TagSource,
    /// Nanite's full detail, else Unreal's coarse fallback mesh.
    pub(in crate::app::model_preview) high_detail: bool,
}

impl ForeignModel for UnrealMeshes {
    /// `None` for a `.model` with a render model of its own, whose tags are
    /// drawn as any other game's.
    fn load(&self, tags: &Tags, model: &LoadedTag) -> Result<Option<LoadedRenderModel>, String> {
        load_campaign_evolved(model, &entry_of(model, &self.source), &self.source, self.high_detail, tags)
    }
}

/// The entry of the container payload that `model` was read from: what the
/// meshes are looked up by is where its package lies. A tag that is in no
/// container yet has no package, and none of its meshes can be found.
fn entry_of(model: &LoadedTag, source: &TagSource) -> TagEntry {
    let key = model.key();
    let name = key.name.as_str();
    let payload = match source {
        TagSource::IoStoreContainerSet { index, .. } => index.lookup(key.group, name),
        TagSource::SingleFile { .. } | TagSource::LooseFolder { .. } | TagSource::MonolithicCache { .. } => None,
    };
    let location = match payload {
        Some((container, rel_path)) => TagEntryLocation::Container { container, rel_path: rel_path.to_owned() },
        None => TagEntryLocation::Monolithic { name: name.to_owned(), group_tag: key.group },
    };
    let display_path = format!("{name}.model");
    TagEntry { key: display_path.clone(), display_path, group_tag: key.group, group_name: Some(intern_group_name("model")), location }
}

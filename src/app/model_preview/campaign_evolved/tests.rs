//! Mesh lookup and preview loading through a mounted Campaign Evolved source.

use std::sync::Arc;

use blam_render::main::load_pool::LoadPool;
use blam_render::main::preview_load::{LoadServices, PreviewLoad};
use blam_sim::models::models_campaign_evolved::is_campaign_evolved_model;
use blam_tags::iostore::world::packages::{CevMount, cev_package_entry};

use crate::app::model_preview::load::settings::ObjectChoices;
use crate::app::model_preview::state::ModelPreviewState;
use crate::core::format::TagNameIndex;
use crate::core::source::{LoadedSourceData, container_package_name, load_iostore_container_set, read_entry, store::tag_key};
use crate::core::test_kits::{ce_paks_var, definitions};

fn mount() -> Option<LoadedSourceData> {
    Some(load_iostore_container_set(ce_paks_var()?, &TagNameIndex::default(), definitions()).expect("mount Campaign Evolved"))
}

#[test]
fn package_lookups_read_the_package_they_name() {
    let Some(loaded) = mount() else { return };
    let mount = CevMount::of(&loaded.source).expect("a container set");
    let assets = mount.containers.iter().flat_map(|container| container.archive.entries()).filter(|entry| {
        entry.path.to_ascii_lowercase().ends_with(".uasset")
    });
    let mut compared = 0;
    for entry in assets.step_by(500) {
        let Some(package) = container_package_name(&entry.path) else { continue };
        let (_, rel) = cev_package_entry(mount, &package).expect("a mounted package resolves");
        assert_eq!(container_package_name(rel).as_deref(), Some(package.as_str()));
        compared += 1;
    }
    assert!(compared > 50, "compared only {compared} packages");
}

#[test]
fn cev_model_loads_through_the_foreign_mesh_hook() {
    let Some(loaded) = mount() else { return };
    let wanted = std::env::var("CE_MODEL").unwrap_or_else(|_| "pelican/pelican".to_owned()).replace('\\', "/");
    let entry = loaded.entries.iter().chain(loaded.all_entries.iter()).find(|entry| {
        entry.group_tag == u32::from_be_bytes(*b"hlmt")
            && entry.display_path.to_ascii_lowercase().replace('\\', "/").contains(&wanted)
            && read_entry(&loaded.source, entry).is_ok_and(|tag| is_campaign_evolved_model(&tag))
    }).expect("a Campaign Evolved model entry");
    let key = tag_key(&loaded.tags, entry);
    let mut state = ModelPreviewState::default();
    state.campaign_evolved.high_detail = std::env::var_os("CE_HD").is_some();
    let request = ObjectChoices::of(&state).request(&key, &loaded.source);
    let services = LoadServices {
        kit: loaded.tags,
        shaders: blam_shade::shader_library::ShaderLibrary::new(Default::default()),
        sink: None,
        cancel: Default::default(),
        progress: Arc::default(),
        pool: LoadPool::single(),
    };
    let preview = PreviewLoad::new(services).object(request).expect("the foreign model loads");
    let mesh = preview.object.as_ref().and_then(|object| object.mesh.as_ref()).expect("the preview uses Unreal geometry");
    assert!(!mesh.batches.is_empty());
    assert!(mesh.indices.len() >= 3);
    assert!(mesh.indices.iter().all(|&index| (index as usize) < mesh.vertices.len()));
    assert!((0..3).all(|axis| {
        mesh.bounds_min[axis].is_finite() && mesh.bounds_max[axis].is_finite() && mesh.bounds_min[axis] <= mesh.bounds_max[axis]
    }));
    assert!(preview.reads.get(&key).is_some());
}

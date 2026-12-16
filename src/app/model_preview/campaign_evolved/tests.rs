//! Campaign Evolved over a real install (`BLAM_TEST_CE`): the package lookup
//! and the preview's exact load path. The pure tests are blam-tags'
//! (`iostore::world::campaign_evolved_tests`).

use crate::app::read_entry;
use blam_tags::iostore::world::packages::{CevMount, cev_package_entry};
use crate::core::source::container_package_name;
use super::*;
use crate::core::format::TagNameIndex;
use blam_tags::paths::tag_ref_path;

/// The package lookup reads, for a sample of a real install's packages, a
/// copy of that very package.
#[test]
fn package_lookups_read_the_package_they_name() {
    let paks = crate::core::test_kits::ce_paks();
    if !paks.is_dir() {
        eprintln!(
            "skipping: Campaign Evolved not present at {}",
            paks.display()
        );
        return;
    }
    let loaded = crate::core::source::load_iostore_container_set(
        paks,
        &TagNameIndex::default(),
        crate::core::test_kits::definitions(),
    )
    .expect("mount Campaign Evolved");
    let mount = CevMount::of(&loaded.source).expect("a container set");
    let assets: Vec<String> = mount
        .containers
        .iter()
        .flat_map(|c| c.archive.entries().iter().map(|e| e.path.clone()))
        .filter(|path| path.to_ascii_lowercase().ends_with(".uasset"))
        .collect();
    let mut compared = 0;
    for path in assets.iter().step_by(500) {
        let Some(package) = container_package_name(path) else {
            continue;
        };
        let (_, rel) = cev_package_entry(mount, &package).expect("a mounted package resolves");
        assert_eq!(container_package_name(rel).as_deref(), Some(package.as_str()));
        compared += 1;
    }
    assert!(compared > 50, "compared only {compared} packages");
}

/// The Campaign Evolved install `BLAM_TEST_CE` names, mounted, with the
/// model `CE_MODEL` selects (a tag path fragment, the pelican by default)
/// read and previewed through the exact app path; `CE_HD` enables Nanite
/// detail. `None`, saying why, when the install is not there.
fn real_ce_model() -> Option<(
    crate::core::source::LoadedSourceData,
    crate::core::source::TagEntry,
    blam_tags::TagFile,
    crate::app::model_preview::data::ModelPreviewData,
)> {
    let paks = crate::core::test_kits::ce_paks();
    if !paks.is_dir() {
        eprintln!("skipping: Campaign Evolved not present at {}", paks.display());
        return None;
    }
    let loaded = crate::core::source::load_iostore_container_set(
        paks,
        &TagNameIndex::default(),
        crate::core::test_kits::definitions(),
    )
    .expect("mount CE container set");
    let hlmt = u32::from_be_bytes(*b"hlmt");
    let wanted = std::env::var("CE_MODEL").unwrap_or_else(|_| "pelican/pelican".into());
    let entry = loaded
        .entries
        .iter()
        .chain(loaded.all_entries.iter())
        .find(|e| e.group_tag == hlmt && e.display_path.to_ascii_lowercase().contains(&wanted))
        .expect("Campaign Evolved model entry")
        .clone();
    let tag = read_entry(&loaded.source, &entry).expect("read Campaign Evolved model");
    let data = load_campaign_evolved_preview(
        &tag,
        &entry,
        Some(&crate::app::model_preview::load::TagReader::new(&loaded.source)),
        std::env::var("CE_HD").is_ok(),
    )
    .expect("recognized as CE model")
    .expect("CE preview built");
    Some((loaded, entry, tag, data))
}

/// Runs the exact app CE-preview path against a real model (see
/// [`real_ce_model`]) and checks the preview it builds.
#[test]
fn cev_model_real_path() {
    let Some((_, entry, _, data)) = real_ce_model() else {
        return;
    };
    let preview = &data.model;
    assert!(!preview.batches.is_empty(), "{}: no batches", entry.display_path);
    assert!(
        preview.indices.len() >= 3 && preview.indices.len() % 3 == 0,
        "{}: {} indices",
        entry.display_path,
        preview.indices.len()
    );
    assert!(
        preview.indices.iter().all(|&index| (index as usize) < preview.vertices.len()),
        "{}: an index past the vertices",
        entry.display_path
    );
    assert!(
        (0..3).all(|axis| preview.bounds_min[axis].is_finite()
            && preview.bounds_max[axis].is_finite()
            && preview.bounds_min[axis] <= preview.bounds_max[axis]),
        "{}: bounds {:?}..{:?}",
        entry.display_path,
        preview.bounds_min,
        preview.bounds_max
    );
}

/// A debugging aid, not a check: writes the real model's Chimp JMS export
/// summary and an OBJ of its exact preview geometry to the temp folder.
/// Run by hand with `--ignored`.
#[test]
#[ignore = "debug dump of a real Campaign Evolved model; run by hand"]
fn cev_model_real_path_dump() {
    use std::io::Write;
    let Some((loaded, entry, tag, data)) = real_ce_model() else {
        return;
    };
    let skeleton = tag_ref_path(&tag.root(), "skeleton model")
        .expect("Campaign Evolved model has a skeleton model");
    let (jms, missing) = campaign_evolved_render_jms(&tag, &entry, &loaded.source, &skeleton)
        .expect("Campaign Evolved Chimp JMS export");
    for why in &missing {
        eprintln!("[DUMP] {why}");
    }
    eprintln!(
        "[DUMP] Chimp JMS export: {} vertices, {} triangles",
        jms.vertices.len(),
        jms.triangles.len()
    );
    let out = crate::core::test_kits::unique_temp_path("ce-preview").with_extension("obj");
    let mut f = std::fs::File::create(&out).unwrap();
    for vertex in &data.model.vertices {
        let pos = vertex.position;
        writeln!(f, "v {} {} {}", pos[0], pos[1], pos[2]).unwrap();
    }
    for triangle in data.model.indices.as_chunks::<3>().0.iter() {
        writeln!(f, "f {} {} {}", triangle[0] + 1, triangle[1] + 1, triangle[2] + 1).unwrap();
    }
    eprintln!(
        "[DUMP] wrote {} ({} tris)",
        out.display(),
        data.model.indices.len() / 3
    );
}

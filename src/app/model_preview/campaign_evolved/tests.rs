use super::super::super::read_entry;
use super::packages::{cev_package_entries, cev_package_file_name_and_suffix};
use super::*;
use crate::core::format::TagNameIndex;
use crate::core::source::TagSource;
use blam_tags::paths::tag_ref_path;
use std::path::PathBuf;

/// The index narrows a package lookup to entries with its file name, then
/// keeps the linear scan's rule and order. Checked against that scan over
/// paths built to trip it: case, backslashes, a plugin's copy of the same
/// file, a longer name sharing the tail, and a `.ubulk` beside the asset.
#[test]
fn a_package_lookup_through_the_index_finds_what_a_scan_found() {
    let paths = [
        (0, 0, "Meteorite/Content/A/SK_Foo.ubulk"),
        (0, 1, "Meteorite/Plugins/P/Content/A/SK_Foo.uasset"),
        (0, 2, "Meteorite/Content/A/SK_Foo.uasset"),
        (1, 0, "Meteorite\\Content\\B\\sk_foo.uasset"),
        (1, 1, "Meteorite/Content/B/XSK_Foo.uasset"),
        (1, 2, "Meteorite/Content/MeshSync/DA_Foo.uasset"),
    ];
    let index = index_ce_paths(paths.iter().copied());
    let normalized = |path: &str| path.to_ascii_lowercase().replace('\\', "/");
    for package in [
        "/Game/A/SK_Foo",
        "/Game/B/SK_FOO",
        "/Game/SK_Foo",
        "/Game/Nope",
        "/Game/B/Foo",
    ] {
        let (file_name, suffix) = cev_package_file_name_and_suffix(package);
        let indexed = index
            .by_file_name
            .get(&file_name)
            .into_iter()
            .flatten()
            .find(|&&(c, e)| {
                let path = paths.iter().find(|p| (p.0, p.1) == (c, e)).unwrap().2;
                normalized(path).ends_with(&suffix)
            })
            .copied();
        let scanned = paths
            .iter()
            .find(|p| normalized(p.2).ends_with(&suffix))
            .map(|p| (p.0, p.1));
        assert_eq!(indexed, scanned, "{package}");
    }
    assert_eq!(index.mesh_sync.len(), 1);
}

/// The indexed package lookups find exactly the entry the linear scans
/// they replaced did, sampled across a real install.
#[test]
fn indexed_package_lookups_match_a_linear_scan() {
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
    let TagSource::IoStoreContainerSet { containers, .. } = &loaded.source else {
        panic!("not a container set");
    };
    // What `cev_read_uasset_by_package` did before the index.
    let scan = |package: &str| {
        let tail = package.to_ascii_lowercase().replace('\\', "/");
        let tail = tail.strip_prefix("/game/").unwrap_or(&tail).to_owned();
        let suffix = format!("/{tail}.uasset");
        containers.iter().find_map(|c| {
            c.archive
                .entries()
                .iter()
                .find(|e| {
                    e.path
                        .to_ascii_lowercase()
                        .replace('\\', "/")
                        .ends_with(&suffix)
                })
                .map(|e| e.path.clone())
        })
    };
    let assets: Vec<String> = containers
        .iter()
        .flat_map(|c| c.archive.entries().iter().map(|e| e.path.clone()))
        .filter(|path| path.to_ascii_lowercase().ends_with(".uasset"))
        .collect();
    let mut compared = 0;
    for path in assets.iter().step_by(500) {
        let Some((_, rest)) = path.split_once("/Content/") else {
            continue;
        };
        let package = format!("/Game/{}", rest.trim_end_matches(".uasset"));
        let found = cev_package_entries(containers, &package)
            .next()
            .map(|(_, e)| e.path.clone());
        assert_eq!(found, scan(&package), "{package}");
        compared += 1;
    }
    assert!(compared > 50, "compared only {compared} packages");
}

/// Runs the exact app CE-preview path against the optional `CE_PAKS`
/// installation. `CE_MODEL` selects the tag path fragment and `CE_HD`
/// enables Nanite detail. Skips when `CE_PAKS` is not configured.
#[test]
fn cev_model_real_path() {
    let Some(paks) = std::env::var_os("CE_PAKS").map(PathBuf::from) else {
        eprintln!("skip: set CE_PAKS to a Campaign Evolved Paks directory");
        return;
    };
    if !paks.exists() {
        eprintln!("skip: CE_PAKS does not exist: {}", paks.display());
        return;
    }
    let defs = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("definitions");
    let loaded =
        crate::core::source::load_iostore_container_set(paks, &TagNameIndex::default(), &defs)
            .expect("mount CE container set");
    let source = &loaded.source;
    let hlmt = u32::from_be_bytes(*b"hlmt");
    let entry = loaded
        .entries
        .iter()
        .chain(loaded.all_entries.iter())
        .find(|e| {
            e.group_tag == hlmt
                && e.display_path.to_ascii_lowercase().contains(
                    &std::env::var("CE_MODEL").unwrap_or_else(|_| "pelican/pelican".into()),
                )
        })
        .expect("Campaign Evolved model entry")
        .clone();
    eprintln!(
        "[TEST] entry: {} loc={:?}",
        entry.display_path,
        std::mem::discriminant(&entry.location)
    );
    let tag = read_entry(source, &entry).expect("read Campaign Evolved model");
    let data = load_campaign_evolved_preview(
        &tag,
        &entry,
        Some(&crate::app::model_preview::load::TagReader::new(source)),
        std::env::var("CE_HD").is_ok(),
    )
    .expect("recognized as CE model")
    .expect("CE preview built");
    eprintln!(
        "[TEST] preview bounds min{:?} max{:?}  ({} draw tris)",
        data.preview.bounds_min,
        data.preview.bounds_max,
        data.preview.indices.len() / 3
    );
    if std::env::var("CE_JMS").is_ok() {
        let skeleton = tag_ref_path(&tag.root(), "skeleton model")
            .expect("Campaign Evolved model has a skeleton model");
        let jms = campaign_evolved_render_jms(&tag, &entry, source, &skeleton)
            .expect("Campaign Evolved Chimp JMS export");
        assert!(!jms.vertices.is_empty());
        assert!(!jms.triangles.is_empty());
        assert!(jms.vertices.iter().all(|vertex| {
            vertex
                .uvs
                .iter()
                .all(|uv| uv.x.is_finite() && uv.y.is_finite())
        }));
        eprintln!(
            "[TEST] Chimp JMS export: {} vertices, {} triangles",
            jms.vertices.len(),
            jms.triangles.len()
        );
    }
    // Optional OBJ export of the exact preview geometry (set CE_OBJ).
    if std::env::var("CE_OBJ").is_ok() {
        use std::io::Write;
        let out = std::env::temp_dir().join(format!(
            "baboon-ce-preview-{}.obj",
            std::env::var("CE_MODEL")
                .unwrap_or_else(|_| "pelican".into())
                .replace(['/', '\\'], "_")
        ));
        let mut f = std::fs::File::create(&out).unwrap();
        for vertex in &data.preview.vertices {
            let pos = vertex.position;
            writeln!(f, "v {} {} {}", pos[0], pos[1], pos[2]).unwrap();
        }
        for triangle in data.preview.indices.chunks_exact(3) {
            writeln!(
                f,
                "f {} {} {}",
                triangle[0] + 1,
                triangle[1] + 1,
                triangle[2] + 1
            )
            .unwrap();
        }
        eprintln!(
            "[TEST] wrote {} ({} tris)",
            out.display(),
            data.preview.indices.len() / 3
        );
    }
}

/// A rewritten container (a game update) keys a new set, so its indices
/// are built afresh rather than reused.
#[test]
fn a_rewritten_container_keys_a_new_set() {
    let path = std::env::temp_dir().join(format!("baboon-utoc-key-{}", std::process::id()));
    std::fs::write(&path, b"before").unwrap();
    let before = files_key(std::iter::once(path.as_path()));
    assert_eq!(
        before,
        files_key(std::iter::once(path.as_path())),
        "an unchanged file keys the same"
    );
    std::fs::write(&path, b"after the update").unwrap();
    let after = files_key(std::iter::once(path.as_path()));
    std::fs::remove_file(&path).ok();
    assert_ne!(before, after);
}

/// A region with two permutations loads both, though a variant names only
/// the likelier: the variants pick what shows, not what is loaded.
#[test]
fn every_meshsync_permutation_is_loaded_not_only_the_likeliest() {
    use blam_tags::iostore::unversioned::{MeshSyncRegions, Permutation, Region};
    let permutation = |name: &str| Permutation {
        name: name.to_owned(),
        skeletal_meshes: Vec::new(),
        static_meshes: Vec::new(),
    };
    let regions = MeshSyncRegions {
        regions: vec![Region {
            name: "Head".to_owned(),
            permutations: vec![permutation("Base"), permutation("Damaged")],
        }],
        ..Default::default()
    };
    let loaded = super::meshes::meshsync_permutations(&regions);
    assert!(loaded.contains(&("head".to_owned(), "base".to_owned())));
    assert!(loaded.contains(&("head".to_owned(), "damaged".to_owned())));
}

/// Every path names a material the way the mesh-sync path does: without its
/// `MI_`/`M_` prefix, overrides applied by slot name.
#[test]
fn material_names_are_prefix_stripped_on_every_path() {
    let defaults = ["MI_Elite_Body".to_owned(), "M_Glass".to_owned(), "Plain".to_owned()];
    assert_eq!(
        super::meshes::cev_effective_materials(&defaults, &[]),
        ["Elite_Body", "Glass", "Plain"]
    );
    assert_eq!(
        super::meshes::cev_effective_materials(&defaults, &[("MI_Elite_Body".to_owned(), "MIP_Elite_Gold".to_owned())]),
        ["Elite_Gold", "Glass", "Plain"]
    );
}

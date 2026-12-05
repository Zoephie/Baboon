//! Reading a package's assets and its variant meshes.

use super::MountedContainer;
use super::export::{CEV_CV, CEV_HV};
use crate::core::source::{ContainerPackageIndex, TagSource};
use blam_tags::iostore::skeletal_mesh::SkeletalMesh;
use blam_tags::iostore::zen::FZenPackageHeader;
use std::io::Cursor;

/// A mounted container set with its exact package-name lookup: what every
/// Unreal package read here goes through.
#[derive(Clone, Copy)]
pub(super) struct CevMount<'a> {
    pub(super) containers: &'a [MountedContainer],
    pub(super) packages: &'a ContainerPackageIndex,
}

impl<'a> CevMount<'a> {
    /// The mount of a container source; `None` for any other source.
    pub(super) fn of(source: &'a TagSource) -> Option<Self> {
        match source {
            TagSource::IoStoreContainerSet {
                containers,
                packages,
                ..
            } => Some(Self {
                containers,
                packages,
            }),
            _ => None,
        }
    }
}

/// Where a UE package (`/Game/Characters/.../SK_Foo`, `/MetaHuman/...`, any
/// plugin's) lives: the container and container-relative path.
///
/// Resolved by exact package name through the source's package index, which
/// names packages the way the engine does (a plugin's content mounts under
/// its own root, not `/Game/`) and keeps the last-mounted copy. So a mod that
/// overrides a mesh is what the preview and the export read, as it is for
/// tags, and a plugin's same-named asset is never taken for the game's.
pub(super) fn cev_package_location<'p>(
    packages: &'p ContainerPackageIndex,
    package: &str,
) -> Result<(usize, &'p str), String> {
    packages
        .lookup(package)
        .ok_or_else(|| format!("{package}: no mounted container provides it"))
}

/// The container and path that provide a package; see [`cev_package_location`].
pub(super) fn cev_package_entry<'a>(
    mount: CevMount<'a>,
    package: &str,
) -> Result<(&'a MountedContainer, &'a str), String> {
    let (container, rel) = cev_package_location(mount.packages, package)?;
    let mounted = mount
        .containers
        .get(container)
        .ok_or_else(|| format!("{package}: container {container} is not mounted"))?;
    Ok((mounted, rel))
}

/// Read a `.uasset` by its UE package path; see [`cev_package_location`].
pub(super) fn cev_read_uasset_by_package(
    mount: CevMount<'_>,
    package: &str,
) -> Result<Vec<u8>, String> {
    let (mounted, rel) = cev_package_entry(mount, package)?;
    mounted
        .archive
        .read(rel)
        .map_err(|error| format!("{package}: {error}"))
}

/// Read the sibling `.ubulk` (Nanite streaming pages) for a package, from the
/// same container [`cev_read_uasset_by_package`] reads the asset from. Bulk
/// data isn't in the directory index — it shares the package's chunk id with
/// the BulkData type, fetched via [`IoStoreArchive::read_bulk_for`].
pub(super) fn cev_read_bulk_by_package(
    mount: CevMount<'_>,
    package: &str,
) -> Result<Vec<u8>, String> {
    let (mounted, rel) = cev_package_entry(mount, package)?;
    let chunk = mounted
        .archive
        .chunk_index_for(rel)
        .map_err(|error| format!("{package}: {error}"))?;
    mounted
        .archive
        .read_bulk_for(chunk, 0)
        .map_err(|error| format!("{package} bulk data: {error}"))
}

/// Variant-driven mesh loading: for each `(region, permutation)` the hlmt's
/// variants reference, locate the exact UE `SK_` mesh by name and load it,
/// bound to that authoritative region/permutation. The mesh naming encodes
/// the permutation (`SK_Marine_Torso_01` = region `body`, perm `torso_01`);
/// the head's `default` face/skin lives in the character's `anatomy` mesh.
/// Meshes the game keeps as `SM_` static (helmets/armor) or MetaHuman (faces)
/// aren't `SK_` and simply don't resolve here (a known gap). A mesh found but
/// not read goes into `skipped` with why.
/// The mesh stem a variant's `(region, perm)` loads, among `stems` (the
/// character's `sk_` meshes by lowercase stem): the head's `default` is the
/// character's `anatomy` mesh; otherwise `sk_<character>_<perm>` exactly, or,
/// for a multi-token perm (`torso_01`, region-specific), the shortest stem
/// ending in `_<perm>`. A single-token generic perm (`default`, `pilot`)
/// matches only the exact form, so `armor=default` stays empty.
pub(super) fn cev_resolve_variant_stem<V>(
    stems: &std::collections::BTreeMap<String, V>,
    anatomy: Option<&str>,
    char_name: &str,
    region: &str,
    perm: &str,
) -> Option<String> {
    if region == "head" && perm == "default" {
        return anatomy.map(str::to_owned);
    }
    let exact = format!("sk_{char_name}_{perm}");
    if stems.contains_key(&exact) {
        return Some(exact);
    }
    if perm.contains('_') {
        let want = format!("_{perm}");
        return stems
            .keys()
            .filter(|stem| stem.ends_with(&want))
            .min_by_key(|stem| stem.len())
            .cloned();
    }
    None
}

pub(super) fn cev_load_variant_meshes(
    containers: &[MountedContainer],
    char_root: &str,
    needed: &std::collections::BTreeSet<(String, String)>,
    skipped: &mut Vec<String>,
) -> Vec<super::meshes::SkeletalPart> {
    use std::collections::BTreeMap;
    let root_slash = format!("{char_root}/");
    let char_name = char_root.rsplit('/').next().unwrap_or("").to_string();

    // Index SK_ meshes under char_root by stem (excluding female/overlay/etc).
    let mut sk: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut anatomy: Option<String> = None;
    for (ci, c) in containers.iter().enumerate() {
        for e in c.archive.entries() {
            let norm = e.path.to_ascii_lowercase().replace('\\', "/");
            if !norm.contains(&root_slash) || !norm.ends_with(".uasset") {
                continue;
            }
            let base = norm.rsplit('/').next().unwrap_or("");
            if !base.starts_with("sk_") || cev_is_excluded(&norm, base) || cev_is_other_sex(base, &char_name) {
                continue;
            }
            let stem = base.strip_suffix(".uasset").unwrap_or(base).to_string();
            if stem.contains("anatomy") && anatomy.is_none() {
                anatomy = Some(stem.clone());
            }
            // Containers are met in mount order, so the last copy is the
            // highest-priority one, a mod's over the game's.
            sk.insert(stem, (ci, e.path.clone()));
        }
    }

    let mut out = Vec::new();
    for (region, perm) in needed {
        let Some(stem) =
            cev_resolve_variant_stem(&sk, anatomy.as_deref(), &char_name, region, perm)
        else {
            continue;
        };
        let Some((ci, path)) = sk.get(&stem).cloned() else {
            continue;
        };
        let bytes = match containers[ci].archive.read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                skipped.push(format!("{path}: {error}"));
                continue;
            }
        };
        let hdr = match FZenPackageHeader::deserialize(
            &mut Cursor::new(&bytes[..]),
            None,
            CEV_CV,
            CEV_HV,
            None,
        ) {
            Ok(hdr) => hdr,
            Err(error) => {
                skipped.push(format!("{path}: {error}"));
                continue;
            }
        };
        let names = hdr.name_map.copy_raw_names();
        let mesh = match SkeletalMesh::from_package(&bytes, &names, hdr.summary.header_size as usize)
        {
            Ok(mesh) => mesh,
            Err(error) => {
                skipped.push(format!("{path}: {error}"));
                continue;
            }
        };
        let mats = super::meshes::cev_mesh_materials(&hdr, &[]);
        out.push((
            region.clone(),
            perm.clone(),
            stem,
            std::sync::Arc::new(mesh),
            mats,
        ));
    }
    out
}

/// Whether the mesh `base` is a female variant kept beside a male character's
/// meshes. A female character's own meshes all carry `female` in their names
/// (`sk_marine_female_...`), so the token only marks a variant when the
/// character's folder name lacks it.
pub(super) fn cev_is_other_sex(base: &str, char_name: &str) -> bool {
    base.contains("female") && !char_name.contains("female")
}

/// Non-renderable / overlay meshes to skip (skeleton bind mesh, shield/shadow
/// proxies, cloth AnimDynamics, damage states, collision/physics/imposters).
pub(super) fn cev_is_excluded(norm: &str, base: &str) -> bool {
    norm.contains("/skeleton/")
        || [
            "shield",
            "shadow",
            "animdynamics",
            "destroyed",
            "_dmg",
            "damage",
            "collision",
            "physics",
            "imposter",
        ]
        .iter()
        .any(|k| base.contains(k))
}

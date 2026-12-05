//! A model's meshes: skeletal and static meshes, their regions, materials and parts.

use super::super::super::{TagEntry, TagEntryLocation};
use super::super::{ModelVariantPreview, TagReader, read_model_variants};
use super::MountedContainer;
use super::export::{CEV_CV, CEV_HV};
use super::index::{
    CEV_CLASSES, cev_find_character_root, cev_mesh_sync_index, is_first_person_model,
};
use super::metahuman::{cev_add_metahuman_head, cev_head_node_name};
use super::packages::{
    CevMount, cev_load_variant_meshes, cev_read_bulk_by_package, cev_read_uasset_by_package,
};
use blam_tags::TagFile;
use blam_tags::iostore::skeletal_mesh::SkeletalMesh;
use blam_tags::iostore::static_mesh::StaticMesh;
use blam_tags::iostore::unversioned::{MeshRef, MeshSyncRegions, Permutation, Region};
use blam_tags::iostore::usmap::Usmap;
use blam_tags::iostore::zen::FZenPackageHeader;
use blam_tags::jms::{UeMeshPart, UeStaticPart, UeWorldPart};
use std::io::Cursor;
use std::sync::Arc;
use std::fmt::Write as _;

/// A model package's key below its `tags/` folder, from its lowercased,
/// `/`-separated path: cut at the first whole `tags` segment, so a folder
/// that only ends in `tags` (`dogtags/`) does not shorten the key, which is
/// matched as a suffix and would then match other models.
pub(super) fn cev_model_key(stem: &str) -> &str {
    stem.match_indices("tags/")
        .find(|&(at, _)| at == 0 || stem[..at].ends_with('/'))
        .map_or(stem, |(at, matched)| &stem[at + matched.len()..])
}

/// A Campaign Evolved model's skeleton and Unreal render geometry, resolved
/// the one way both its preview and its JMS export need.
pub(super) struct CevModelMeshes {
    pub(super) skel: TagFile,
    pub(super) variants: Vec<ModelVariantPreview>,
    pub(super) meshes: CevMeshes,
    /// Where the geometry came from, for the preview's label.
    pub(super) render_path: String,
}

pub(super) fn resolve_ce_model_meshes(
    model_tag: &TagFile,
    entry: &TagEntry,
    reader: &TagReader,
    mount: CevMount<'_>,
    skel_ref: &str,
    high_detail: bool,
) -> Result<CevModelMeshes, String> {
    let containers = mount.containers;
    // 1. Resolve the skeleton_model (node skeleton + markers + regions) through
    //    the container tag index — the same read the browser tree performs.
    let skel = reader
        .source
        .read_container_tag_by_ref(u32::from_be_bytes(*b"skel"), skel_ref)
        .map_err(|e| e.to_string())?;

    // 2. This model's package key, as DA_MeshSynchronization imports it
    //    (e.g. `objects/characters/elite_ai/elite_ai-model`).
    let TagEntryLocation::Container { rel_path, .. } = &entry.location else {
        return Err("A Campaign Evolved model needs a container entry.".to_owned());
    };
    let stem = rel_path.to_ascii_lowercase().replace('\\', "/");
    let stem = stem.strip_suffix(".ubulk").unwrap_or(&stem);
    let model_key = cev_model_key(stem).to_owned();

    // 3. Read the hlmt variants (region→permutation): the set of
    //    (region, perm) pairs any variant activates.
    let variants = read_model_variants(model_tag);
    let mut needed: std::collections::BTreeSet<(String, String)> =
        std::collections::BTreeSet::new();
    for v in &variants {
        for (region, perm) in &v.regions {
            if !perm.is_empty() {
                needed.insert((region.to_ascii_lowercase(), perm.to_ascii_lowercase()));
            }
        }
    }

    // 4. Authoritative path: the character/vehicle/weapon Blueprint bakes the
    //    exact region→perm→mesh binding into its mesh-sync RuntimeRegions —
    //    skeletal body + bone-attached static pieces. Fall back to the
    //    folder-scan heuristic (skeletal only) if that can't be found.
    let mut skipped = Vec::new();
    let found = cev_load_meshsync_regions(containers, &model_key, &mut skipped);
    // Actors import the model only as a first-person representation: the
    // folder scan must not stand in, as it would load that folder's meshes
    // into the world preview, the very leak the world filter keeps out.
    let non_world_only = matches!(found, MeshSyncFound::NonWorldOnly);
    let (meshes, render_path) = match found {
        MeshSyncFound::World(regions) => {
            // The variants only pick what shows first; the geometry loaded is
            // every permutation the mesh-sync data binds, so the picker's
            // other permutations draw and an extraction carries them all.
            needed.extend(meshsync_permutations(&regions));
            // `high_detail` decodes the full-resolution Nanite geometry (slow,
            // millions of tris); otherwise the coarse LOD fallback (fast).
            (
                cev_collect_parts_from_regions(mount, &regions, &needed, high_detail),
                format!("meshsync:{model_key}"),
            )
        }
        MeshSyncFound::NonWorldOnly | MeshSyncFound::Nothing => (CevMeshes::default(), String::new()),
    };
    let (mut meshes, render_path) = if meshes.is_empty() {
        if non_world_only {
            return Err(FIRST_PERSON_MODEL.to_owned());
        }
        let char_root = cev_find_character_root(containers, &model_key).ok_or_else(|| {
            // First-person hand/body models (GameGlobals FirstPersonHands /
            // FirstPersonBody) are a separate representation: no world
            // DA_MeshSynchronization imports them, and their geometry is
            // sourced through the FirstPerson weapon/equipment actors — which
            // this world-model reconstruction doesn't rebuild.
            if is_first_person_model(&model_key) {
                FIRST_PERSON_MODEL.to_owned()
            } else {
                "No MeshSynchronization data asset references this model — cannot locate its UE meshes."
                    .to_owned()
            }
        })?;
        let mut fallback_skipped = Vec::new();
        let skeletal =
            cev_load_variant_meshes(containers, &char_root, &needed, &mut fallback_skipped);
        // What the mesh-sync path could not read still went unshown.
        fallback_skipped.extend(meshes.skipped.iter().cloned());
        (
            CevMeshes {
                skeletal,
                skipped: fallback_skipped,
                ..Default::default()
            },
            char_root,
        )
    } else {
        (meshes, render_path)
    };
    // The mesh-sync actors that would not read come first.
    skipped.append(&mut meshes.skipped);
    meshes.skipped = skipped;
    // Human characters' heads come from a separate MetaHuman `Face` component
    // (DT_MetaHumanHeads), not the mesh-sync path — resolve and fuse it in.
    let head_node = cev_head_node_name(&skel);
    cev_add_metahuman_head(
        mount,
        &model_key,
        &needed,
        &head_node,
        high_detail,
        &mut meshes,
    );
    if meshes.is_empty() {
        // Say why when meshes were found but none would read.
        let mut error = "No UE meshes resolved for this model.".to_owned();
        for why in &meshes.skipped {
            let _ = write!(error, "\n{why}");
        }
        return Err(error);
    }
    Ok(CevModelMeshes {
        skel,
        variants,
        meshes,
        render_path,
    })
}

/// The resolved meshes as the part lists the cross-game builders take.
pub(super) fn cev_mesh_parts(
    meshes: &CevMeshes,
) -> (
    Vec<UeMeshPart<'_>>,
    Vec<UeStaticPart<'_>>,
    Vec<UeWorldPart<'_>>,
) {
    let parts = meshes
        .skeletal
        .iter()
        .map(|(region, perm, name, mesh, mats)| UeMeshPart {
            mesh,
            region: region.clone(),
            permutation: perm.clone(),
            name: name.clone(),
            material_names: mats.clone(),
        })
        .collect();
    let static_parts = meshes
        .statics
        .iter()
        .map(
            |(region, perm, name, mesh, bone, mats, xf, wa)| UeStaticPart {
                mesh,
                bone_name: bone.clone(),
                region: region.clone(),
                permutation: perm.clone(),
                name: name.clone(),
                material_names: mats.clone(),
                rel_transform: *xf,
                world_anchor: *wa,
            },
        )
        .collect();
    let world_parts = meshes
        .world
        .iter()
        .map(
            |(region, perm, name, mesh, node, mats, anchor)| UeWorldPart {
                mesh,
                node_name: node.clone(),
                head_anchor: *anchor,
                region: region.clone(),
                permutation: perm.clone(),
                name: name.clone(),
                material_names: mats.clone(),
            },
        )
        .collect();
    (parts, static_parts, world_parts)
}

/// Read + decode a `USkeletalMesh` by package path, or why it would not.
pub(super) fn cev_read_skeletal_mesh(
    mount: CevMount<'_>,
    pkg: &str,
) -> Result<Arc<SkeletalMesh>, String> {
    let bytes = cev_read_uasset_by_package(mount, pkg)?;
    let hdr =
        FZenPackageHeader::deserialize(&mut Cursor::new(&bytes[..]), None, CEV_CV, CEV_HV, None)
            .map_err(|error| format!("{pkg}: {error}"))?;
    let names = hdr.name_map.copy_raw_names();
    SkeletalMesh::from_package(&bytes, &names, hdr.summary.header_size as usize)
        .map(Arc::new)
        .map_err(|error| format!("{pkg}: {error}"))
}

/// Read + decode a `UStaticMesh` by package, preferring Nanite bulk data when
/// `high_detail` is enabled and falling back to the coarse cooked LOD. A
/// bulk read that fails is noted in `skipped` (the coarse LOD still draws).
pub(super) fn cev_read_static_mesh(
    mount: CevMount<'_>,
    pkg: &str,
    high_detail: bool,
    skipped: &mut Vec<String>,
) -> Result<Arc<StaticMesh>, String> {
    let bytes = cev_read_uasset_by_package(mount, pkg)?;
    let hdr =
        FZenPackageHeader::deserialize(&mut Cursor::new(&bytes[..]), None, CEV_CV, CEV_HV, None)
            .map_err(|error| format!("{pkg}: {error}"))?;
    let bulk = if high_detail {
        cev_read_bulk_by_package(mount, pkg)
            .map_err(|error| skipped.push(format!("full detail of {error}")))
            .ok()
    } else {
        None
    };
    StaticMesh::from_package_preferring_nanite(
        &bytes,
        hdr.summary.header_size as usize,
        bulk.as_deref(),
    )
    .map(Arc::new)
    .map_err(|error| format!("{pkg}: {error}"))
}

/// The default per-slot materials of a mesh package (its `MI_`/`M_` imports),
/// prefix-stripped as every path's material names are.
pub(super) fn cev_read_default_materials(mount: CevMount<'_>, pkg: &str) -> Vec<String> {
    let Ok(bytes) = cev_read_uasset_by_package(mount, pkg) else {
        return Vec::new();
    };
    let Ok(hdr) =
        FZenPackageHeader::deserialize(&mut Cursor::new(&bytes[..]), None, CEV_CV, CEV_HV, None)
    else {
        return Vec::new();
    };
    cev_mesh_materials(&hdr, &[])
}

/// A mesh package's per-slot material names with an instance's `overrides`
/// applied, prefix-stripped: the one way every path (mesh-sync, MetaHuman
/// heads, hair and helmets, the folder fallback) names a JMS material, so
/// the same shader reads the same everywhere.
pub(super) fn cev_mesh_materials(hdr: &FZenPackageHeader, overrides: &[(String, String)]) -> Vec<String> {
    cev_effective_materials(&cev_default_materials(hdr), overrides)
}

/// Decode the authoritative region→permutation→mesh mapping for a model from
/// the actor Blueprint(s) that render it. Chain: this model's package is
/// imported by a `BlamMeshSynchronizationDataAsset` (identified by class), which
/// is imported by the actor Blueprint whose `BlamMeshSynchronizationComponent`
/// (also by class) bakes the `RuntimeRegions` map. Actors and their bindings are
/// resolved once into a cached [`CevMeshSyncIndex`]; this just decodes the few
/// relevant actors' world regions and merges them.
/// An actor that would not read or decode goes into `skipped` with why.
/// Why a first-person model has no world preview.
const FIRST_PERSON_MODEL: &str = "First-person hand/body models can't be rebuilt here — their geometry is \
     provided by the first-person weapon actors, not the world mesh-sync path.";

/// What the mesh-sync lookup found for a model.
enum MeshSyncFound {
    /// The world actors' regions, merged.
    World(MeshSyncRegions),
    /// Actors import the model, but every component read is a first-person
    /// (non-world) one.
    NonWorldOnly,
    /// No actor imports it, or none could be read.
    Nothing,
}

fn cev_load_meshsync_regions(
    containers: &[MountedContainer],
    model_key: &str,
    skipped: &mut Vec<String>,
) -> MeshSyncFound {
    let index = cev_mesh_sync_index(containers);
    // The actors whose DA's ModelTag is this model (suffix match, preserving the
    // resolver's long-standing `ends_with` semantics). Several DAs can name the
    // same model (a world biped's DA plus the first-person arms/legs DAs), so
    // gather all their actors and let the `is_world` filter below select.
    let refs = index.actors_for(model_key);
    if refs.is_empty() {
        return MeshSyncFound::Nothing;
    }

    let (_, comp_class, comp_base_class) = *CEV_CLASSES;
    // Parsed once for the process: the bundled mappings are 2.4 MB.
    let Some(usmap) = Usmap::meteorite_shared() else {
        return MeshSyncFound::Nothing;
    };
    let mut merged = MeshSyncRegions::default();
    let (mut world, mut non_world) = (false, false);
    for r in refs {
        let Some(c) = containers.get(r.container) else {
            continue;
        };
        let bytes = match c.archive.read(&r.path) {
            Ok(bytes) => bytes,
            Err(error) => {
                skipped.push(format!("{}: {error}", r.path));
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
                skipped.push(format!("{}: {error}", r.path));
                continue;
            }
        };
        // The mesh-sync component export, by class.
        let Some(comp) = hdr
            .find_export_of_class(comp_class)
            .or_else(|| hdr.find_export_of_class(comp_base_class))
        else {
            continue;
        };
        let Some(export) = hdr.export_bytes(&bytes, comp) else {
            skipped.push(format!("{}: its mesh-sync component runs past the package", r.path));
            continue;
        };
        let names = hdr.name_map.copy_raw_names();
        match MeshSyncRegions::from_component_export(export, &names, usmap) {
            // Only world representation — the first-person pawn's arms/legs
            // components (`is_world() == false`) also reference the same model
            // and must not leak into the world preview.
            Ok(regions) if regions.is_world() => {
                world = true;
                cev_merge_regions(&mut merged, regions);
            }
            Ok(_) => non_world = true,
            Err(error) => skipped.push(format!("{}: {error}", r.path)),
        }
    }
    if !merged.regions.is_empty() {
        MeshSyncFound::World(merged)
    } else if non_world && !world {
        MeshSyncFound::NonWorldOnly
    } else {
        MeshSyncFound::Nothing
    }
}

/// Merge one actor's world `RuntimeRegions` into the accumulator, deduping
/// meshes by `(package, parent_bone)` so overlapping actors (or world variants
/// of the same actor) don't double-emit the same piece.
pub(super) fn cev_merge_regions(dst: &mut MeshSyncRegions, src: MeshSyncRegions) {
    fn add(dst: &mut Vec<MeshRef>, m: MeshRef) {
        if !dst.iter().any(|x| {
            x.package.eq_ignore_ascii_case(&m.package)
                && x.parent_bone.eq_ignore_ascii_case(&m.parent_bone)
        }) {
            dst.push(m);
        }
    }
    for sr in src.regions {
        let ri = match dst
            .regions
            .iter()
            .position(|r| r.name.eq_ignore_ascii_case(&sr.name))
        {
            Some(i) => i,
            None => {
                dst.regions.push(Region {
                    name: sr.name.clone(),
                    permutations: Vec::new(),
                });
                dst.regions.len() - 1
            }
        };
        for sp in sr.permutations {
            let perms = &mut dst.regions[ri].permutations;
            let pi = match perms
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(&sp.name))
            {
                Some(i) => i,
                None => {
                    perms.push(Permutation {
                        name: sp.name.clone(),
                        skeletal_meshes: Vec::new(),
                        static_meshes: Vec::new(),
                    });
                    perms.len() - 1
                }
            };
            for m in sp.skeletal_meshes {
                add(&mut perms[pi].skeletal_meshes, m);
            }
            for m in sp.static_meshes {
                add(&mut perms[pi].static_meshes, m);
            }
        }
    }
}

/// A skinned mesh of a variant: `(region, perm, asset name, mesh, material names)`.
pub(super) type SkeletalPart = (String, String, String, std::sync::Arc<SkeletalMesh>, Vec<String>);

/// A rigid mesh of a variant: `(region, perm, asset name, mesh, parent bone, material
/// names, xform, world_anchor)`.
pub(super) type StaticPart = (
    String,
    String,
    String,
    std::sync::Arc<StaticMesh>,
    String,
    Vec<String>,
    blam_tags::iostore::unversioned::MeshTransform,
    Option<[f32; 3]>,
);

/// A mesh on a foreign rig: `(region, perm, asset name, mesh, target node, material
/// names, head_anchor)`.
pub(super) type WorldPart = (String, String, String, std::sync::Arc<SkeletalMesh>, String, Vec<String>, [f32; 3]);

/// Loaded meshes by package, with their material names; `None` for a package that
/// would not load.
type MeshCache<M> = std::collections::HashMap<String, Option<(std::sync::Arc<M>, Vec<String>)>>;

/// A model's resolved UE geometry: skinned skeletal meshes + rigid static
/// pieces (each attached to a bone), tagged with their authoritative
/// `(region, permutation)`.
#[derive(Default)]
pub(super) struct CevMeshes {
    /// `(region, perm, asset name, mesh, material names)`. Meshes are shared
    /// (`Arc`) because color variants reference the same geometry — loading and
    /// (Nanite-)decoding each package once, not once per variant.
    pub(super) skeletal: Vec<SkeletalPart>,
    /// `(region, perm, asset name, mesh, parent bone, material names, xform,
    /// world_anchor)`. `world_anchor = Some(pos)` marks a MetaHuman hat baked
    /// world-aligned at the face rig's head-bone position `pos` (UE cm), vs.
    /// `None` for a mesh-sync vehicle part in its bone's local frame.
    pub(super) statics: Vec<StaticPart>,
    /// `(region, perm, asset name, mesh, target node, material names,
    /// head_anchor)` — MetaHuman `Face`/hair meshes on a foreign rig, placed with
    /// their `head` bone (`head_anchor`, UE cm) at `node`'s classic position (see
    /// [`UeWorldPart`]). Sourced from `DT_MetaHumanHeads`, not the mesh-sync
    /// `RuntimeRegions`.
    pub(super) world: Vec<WorldPart>,
    /// The meshes that would not read or decode, each as `<package>: <why>`:
    /// absent from the preview and the export, so both say so.
    pub(super) skipped: Vec<String>,
}

impl CevMeshes {
    fn is_empty(&self) -> bool {
        self.skeletal.is_empty() && self.statics.is_empty() && self.world.is_empty()
    }
}

/// Strip the material-instance/material asset prefix (`MI_`/`MIP_`/`M_`) so the
/// emitted JMS material name is the clean shader name a `tool.exe` shader tag
/// binds to.
pub(super) fn strip_material_prefix(name: &str) -> String {
    for p in ["MIP_", "MI_", "M_"] {
        if let Some(rest) = name.strip_prefix(p) {
            return rest.to_string();
        }
    }
    name.to_string()
}

/// A mesh's default per-slot materials: the material-instance packages it
/// imports (`MI_`/`M_`), in import order — the order a section's
/// `material_index` addresses. UE names each material slot after its default
/// material, so an instance's [`MeshRef::material_overrides`] key (a slot name)
/// matches one of these entries by name.
fn cev_default_materials(hdr: &FZenPackageHeader) -> Vec<String> {
    hdr.imported_package_names
        .iter()
        .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
        .filter(|b| b.starts_with("MI_") || b.starts_with("M_"))
        .collect()
}

/// The effective per-slot material names for one mesh instance: the mesh's
/// default slot materials with this instance's variant overrides applied. An
/// override binds by slot name, which equals the default material's name, so we
/// replace the matching default in place (exact, order-preserving) — no reliance
/// on decoding the mesh's slot array. Names are prefix-stripped for tool.exe.
pub(super) fn cev_effective_materials(
    default_materials: &[String],
    overrides: &[(String, String)],
) -> Vec<String> {
    let mut mats = default_materials.to_vec();
    for (slot, over) in overrides {
        // Slots are named by their default material: looked up among the
        // defaults, not the list being rewritten, so an override that names
        // another slot's default cannot be taken for that slot.
        if let Some(pos) = default_materials.iter().position(|m| m.eq_ignore_ascii_case(slot)) {
            mats[pos].clone_from(over);
        }
        // A slot name that matches no default import means a renamed slot we
        // can't position without the mesh slot array; skip rather than misalign
        // the `material_index → name` mapping.
    }
    mats.iter().map(|m| strip_material_prefix(m)).collect()
}

/// Load the UE meshes the authoritative mapping binds to each needed
/// `(region, permutation)` — skinned `SkeletalMesh`es plus rigid `StaticMesh`
/// pieces (each with its `parent_bone`), including multi-mesh permutations
/// (e.g. arms = anatomy skin + sleeve, or a vehicle body + dozens of parts).
/// Every `(region, permutation)` the mesh-sync regions bind, lowercased as
/// the variant entries are.
pub(super) fn meshsync_permutations(
    regions: &MeshSyncRegions,
) -> std::collections::BTreeSet<(String, String)> {
    regions
        .regions
        .iter()
        .flat_map(|region| {
            region.permutations.iter().map(move |permutation| {
                (
                    region.name.to_ascii_lowercase(),
                    permutation.name.to_ascii_lowercase(),
                )
            })
        })
        .collect()
}

fn cev_collect_parts_from_regions(
    mount: CevMount<'_>,
    regions: &MeshSyncRegions,
    needed: &std::collections::BTreeSet<(String, String)>,
    nanite: bool,
) -> CevMeshes {
    let mut out = CevMeshes::default();
    // Cache loaded+decoded meshes by package, so a mesh referenced by dozens of
    // color-variant permutations is read and (Nanite-)decoded exactly once.
    // `None` marks a package that failed to load (don't retry it per variant);
    // why is noted once, in `out.skipped`.
    let mut sk_cache: MeshCache<SkeletalMesh> = std::collections::HashMap::new();
    let mut sm_cache: MeshCache<StaticMesh> = std::collections::HashMap::new();
    for (region, perm) in needed {
        for mref in regions.skeletal_meshes(region, perm) {
            let entry = sk_cache.entry(mref.package.clone()).or_insert_with(|| {
                let read = || -> Result<_, String> {
                    let bytes = cev_read_uasset_by_package(mount, &mref.package)?;
                    let hdr = FZenPackageHeader::deserialize(
                        &mut Cursor::new(&bytes[..]),
                        None,
                        CEV_CV,
                        CEV_HV,
                        None,
                    )
                    .map_err(|error| format!("{}: {error}", mref.package))?;
                    let names = hdr.name_map.copy_raw_names();
                    let mesh = SkeletalMesh::from_package(
                        &bytes,
                        &names,
                        hdr.summary.header_size as usize,
                    )
                    .map_err(|error| format!("{}: {error}", mref.package))?;
                    Ok((std::sync::Arc::new(mesh), cev_default_materials(&hdr)))
                };
                read().map_err(|error| out.skipped.push(error)).ok()
            });
            if let Some((mesh, default_mats)) = entry {
                out.skeletal.push((
                    region.clone(),
                    perm.clone(),
                    mref.asset.clone(),
                    mesh.clone(),
                    cev_effective_materials(default_mats, &mref.material_overrides),
                ));
            }
        }
        for mref in regions.static_meshes(region, perm) {
            let entry = sm_cache.entry(mref.package.clone()).or_insert_with(|| {
                let skipped = &mut out.skipped;
                let mut read = || -> Result<_, String> {
                    let bytes = cev_read_uasset_by_package(mount, &mref.package)?;
                    let hdr = FZenPackageHeader::deserialize(
                        &mut Cursor::new(&bytes[..]),
                        None,
                        CEV_CV,
                        CEV_HV,
                        None,
                    )
                    .map_err(|error| format!("{}: {error}", mref.package))?;
                    // For extraction (and the preview's high-detail mode) prefer
                    // the full-resolution Nanite geometry from the package's
                    // `.ubulk`; the light preview uses the coarse LOD fallback.
                    // A bulk read that fails still draws the coarse LOD, so it
                    // is noted rather than dropping the mesh.
                    let ubulk = if nanite {
                        cev_read_bulk_by_package(mount, &mref.package)
                            .map_err(|error| skipped.push(format!("full detail of {error}")))
                            .ok()
                    } else {
                        None
                    };
                    let mesh = StaticMesh::from_package_preferring_nanite(
                        &bytes,
                        hdr.summary.header_size as usize,
                        ubulk.as_deref(),
                    )
                    .map_err(|error| format!("{}: {error}", mref.package))?;
                    Ok((std::sync::Arc::new(mesh), cev_default_materials(&hdr)))
                };
                let result = read();
                result.map_err(|error| skipped.push(error)).ok()
            });
            if let Some((mesh, default_mats)) = entry {
                out.statics.push((
                    region.clone(),
                    perm.clone(),
                    mref.asset.clone(),
                    mesh.clone(),
                    mref.parent_bone.clone(),
                    cev_effective_materials(default_mats, &mref.material_overrides),
                    mref.rel_transform,
                    None,
                ));
            }
        }
    }
    out
}

//! MetaHuman heads and helmets: their tables and the head added to a preview.

use super::MountedContainer;
use super::export::{CEV_CV, CEV_HV};
use super::index::{
    CevSetCache, cev_cached_for_set, cev_mesh_sync_index, cev_path_index,
    cev_read_header,
};
use super::meshes::{
    CevMeshes, cev_read_default_materials, cev_read_skeletal_mesh, cev_read_static_mesh,
};
use super::packages::CevMount;
use blam_tags::TagFile;
use blam_tags::iostore::skeletal_mesh::SkeletalMesh;
use blam_tags::iostore::unversioned::{PropValue, PropertyBlock};
use blam_tags::iostore::usmap::Usmap;
use blam_tags::iostore::zen::FZenPackageHeader;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, LazyLock, Mutex};

// ---------------------------------------------------------------------------
// MetaHuman head resolution
//
// Human characters source their head from a separate MetaHuman `Face` component
// driven at runtime by `BPC_MetaHumanCreator` + the `DT_MetaHumanHeads` data
// table — NOT the mesh-sync `RuntimeRegions`. So a human's head never appears in
// the mesh-sync path and must be resolved here: character key (from the actor
// Blueprint's name) → DT row → face + facial-hair skeletal meshes, baked onto
// the classic `head` node. The DataTable's Blueprint row struct is absent from
// the native `.usmap`, so its layout is first recovered from the
// `UUserDefinedStruct` export and registered before decoding.
// ---------------------------------------------------------------------------

/// The Blueprint component class that marks an actor as having a MetaHuman head.
const CEV_MH_COMPONENT: &str = "BPC_MetaHumanCreator";

/// A decoded `DT_MetaHumanHeads` row: the face mesh + optional facial-hair
/// meshes, each as a `(package, asset)` soft reference.
#[derive(Clone, Default)]
struct MetaHumanHeadRow {
    head: Option<(String, String)>,
    hair: Vec<(String, String)>,
    /// The `DT_MetaHumanHeads` `Type` field — `unique` (heroes), `male`, or
    /// `female`. The game groups rows by this (`CreateHeadArrayGroups_*`): heroes
    /// are looked up by name; generics randomize within their gender's group.
    type_: String,
}

/// A decoded `DT_MetaHumanHelmets` row: the helmet/hat mesh `(package, asset)`.
/// Some helmets are static (`SM_*`, head-bone-local), others skeletal (`SK_*`,
/// world-space) — flagged so each takes the right bake path.
#[derive(Clone, Default)]
struct MetaHumanHelmetRow {
    mesh: Option<(String, String)>,
    skeletal: bool,
}

/// The decoded MetaHuman head + helmet tables for a mounted container set (row
/// key, lowercased → meshes).
struct CevMetaHumanTables {
    heads: HashMap<String, MetaHumanHeadRow>,
    helmets: HashMap<String, MetaHumanHelmetRow>,
}

static CEV_MH_CACHE: LazyLock<Mutex<CevSetCache<CevMetaHumanTables>>> =
    LazyLock::new(Default::default);

/// The decoded tables, or why they would not decode. A failure is not cached,
/// so the next preview tries again rather than finding them empty for the
/// rest of the mount.
fn cev_metahuman_tables(containers: &[MountedContainer]) -> Result<Arc<CevMetaHumanTables>, String> {
    fn lower<T>(v: Vec<(String, T)>) -> HashMap<String, T> {
        v.into_iter().map(|(k, r)| (k.to_lowercase(), r)).collect()
    }
    cev_cached_for_set(&CEV_MH_CACHE, containers, || {
        Ok(CevMetaHumanTables {
            heads: lower(cev_decode_head_table(containers)?),
            helmets: lower(cev_decode_helmet_table(containers)?),
        })
    })
}

/// Find a `.uasset` by its exact basename (no extension) and read it. Used for
/// the singleton MetaHuman data tables / row structs. Of several copies, the
/// last-mounted is read, as the game would: a mod's over the game's.
fn cev_find_uasset_by_basename(
    containers: &[MountedContainer],
    basename: &str,
) -> Result<Vec<u8>, String> {
    let index = cev_path_index(containers);
    let candidates = index
        .by_file_name
        .get(&format!("{}.uasset", basename.to_ascii_lowercase()))
        .ok_or_else(|| format!("{basename}: not in the mounted containers"))?;
    let mut last_error = None;
    for &(container, entry) in candidates.iter().rev() {
        // Positions from the stat-keyed cache that no longer fit the mounted
        // archives are skipped rather than indexed past.
        let Some((c, path)) = containers
            .get(container)
            .and_then(|c| Some((c, &c.archive.entries().get(entry)?.path)))
        else {
            continue;
        };
        match c.archive.read(path) {
            Ok(bytes) => return Ok(bytes),
            Err(error) => last_error = Some(format!("{basename}: {error}")),
        }
    }
    Err(last_error.unwrap_or_else(|| format!("{basename}: not in the mounted containers")))
}

/// The first export's serial byte slice within a package.
fn cev_export0_bytes<'a>(bytes: &'a [u8], hdr: &FZenPackageHeader) -> Option<&'a [u8]> {
    hdr.export_bytes(bytes, hdr.export_map.first()?)
}

/// Recover a Blueprint DataTable's row-struct layout from its
/// `UUserDefinedStruct` asset, register it, and decode the table's rows. The
/// `.usmap` is native-reflection only, so the row struct must be recovered
/// first. Shared by the head and helmet tables.
fn cev_decode_metahuman_table(
    containers: &[MountedContainer],
    struct_basename: &str,
    struct_name: &str,
    table_basename: &str,
) -> Result<Vec<(String, PropertyBlock)>, String> {
    let no_export = |name: &str| format!("{name}: no export to read");
    let mut usmap = Usmap::meteorite().map_err(|error| format!("the Unreal mappings: {error}"))?;
    let sbytes = cev_find_uasset_by_basename(containers, struct_basename)?;
    let shdr =
        FZenPackageHeader::deserialize(&mut Cursor::new(&sbytes[..]), None, CEV_CV, CEV_HV, None)
            .map_err(|error| format!("{struct_basename}: {error}"))?;
    let sctx = blam_tags::iostore::unversioned::ExportContext::new(&[]);
    let props = blam_tags::iostore::unversioned::read_userdefined_struct_layout(
        cev_export0_bytes(&sbytes, &shdr).ok_or_else(|| no_export(struct_basename))?,
        &shdr.name_map.copy_raw_names(),
        &usmap,
        shdr.export_map
            .first()
            .ok_or_else(|| no_export(struct_basename))?
            .object_flags,
        &sctx,
    )
    .map_err(|error| format!("{struct_basename}: {error}"))?;
    usmap.register_struct(struct_name, None, props);
    let dbytes = cev_find_uasset_by_basename(containers, table_basename)?;
    let dhdr =
        FZenPackageHeader::deserialize(&mut Cursor::new(&dbytes[..]), None, CEV_CV, CEV_HV, None)
            .map_err(|error| format!("{table_basename}: {error}"))?;
    blam_tags::iostore::unversioned::read_datatable(
        cev_export0_bytes(&dbytes, &dhdr).ok_or_else(|| no_export(table_basename))?,
        &dhdr.name_map.copy_raw_names(),
        &usmap,
        struct_name,
        dhdr.export_map
            .first()
            .ok_or_else(|| no_export(table_basename))?
            .object_flags,
    )
    .map_err(|error| format!("{table_basename}: {error}"))
}

/// A non-empty soft-object path as `(package, asset)`.
fn cev_soft(sp: &blam_tags::iostore::unversioned::SoftObjectPath) -> Option<(String, String)> {
    (!sp.is_empty()).then(|| {
        (
            sp.package.as_str().to_string(),
            sp.asset.as_str().to_string(),
        )
    })
}

/// Decode `DT_MetaHumanHeads` → per-row face + facial-hair mesh references.
fn cev_decode_head_table(
    containers: &[MountedContainer],
) -> Result<Vec<(String, MetaHumanHeadRow)>, String> {
    let rows = cev_decode_metahuman_table(
        containers,
        "S_MetaHumanHeads",
        "S_MetaHumanHeads",
        "DT_MetaHumanHeads",
    )?;
    Ok(
        rows.into_iter()
            .map(|(key, fields)| {
                let mut row = MetaHumanHeadRow::default();
                if let Some(sp) = fields.get("Head").and_then(PropValue::as_soft_object) {
                    row.head = cev_soft(sp);
                }
                if let Some(arr) = fields.get("FacialHair").and_then(PropValue::as_array) {
                    row.hair = arr
                        .iter()
                        .filter_map(PropValue::as_soft_object)
                        .filter_map(cev_soft)
                        .collect();
                }
                row.type_ = fields
                    .get("Type")
                    .and_then(PropValue::as_str)
                    .unwrap_or_default()
                    .to_string();
                (key, row)
            })
            .collect(),
    )
}

/// Decode `DT_MetaHumanHelmets` → per-row helmet/hat mesh reference.
fn cev_decode_helmet_table(
    containers: &[MountedContainer],
) -> Result<Vec<(String, MetaHumanHelmetRow)>, String> {
    let rows = cev_decode_metahuman_table(
        containers,
        "S_MetaHumanHelmets",
        "S_MetaHumanHelmets",
        "DT_MetaHumanHelmets",
    )?;
    Ok(
        rows.into_iter()
            .map(|(key, fields)| {
                let mut row = MetaHumanHelmetRow::default();
                if let Some(m) = fields
                    .get("Mesh")
                    .and_then(PropValue::as_soft_object)
                    .and_then(cev_soft)
                {
                    row.skeletal = m.1.to_ascii_lowercase().starts_with("sk_");
                    row.mesh = Some(m);
                }
                (key, row)
            })
            .collect(),
    )
}

/// The MetaHuman character key for a model (the `DT_MetaHumanHeads` row key),
/// derived from its actor Blueprint's name (`BP_JohnsonBipedActor` → `johnson`),
/// but only when that actor actually mounts a MetaHuman head component
/// (`BPC_MetaHumanCreator`). Non-human actors return `None`.
fn cev_metahuman_character_key(containers: &[MountedContainer], model_key: &str) -> Option<String> {
    let index = cev_mesh_sync_index(containers);
    for r in index.actors_for(model_key) {
        let Some(c) = containers.get(r.container) else {
            continue;
        };
        let Some(hdr) = cev_read_header(&c.archive, &r.path) else {
            continue;
        };
        let is_human = hdr.imported_package_names.iter().any(|p| {
            p.rsplit('/')
                .next()
                .unwrap_or(p)
                .eq_ignore_ascii_case(CEV_MH_COMPONENT)
        });
        if !is_human {
            continue;
        }
        let base = r.path.rsplit('/').next().unwrap_or(&r.path);
        let base = base
            .strip_suffix(".uasset")
            .unwrap_or(base)
            .to_ascii_lowercase();
        // `bp_<key>bipedactor` → `<key>`.
        let key = base.strip_prefix("bp_").unwrap_or(&base);
        let key = key.strip_suffix("bipedactor").unwrap_or(key);
        if !key.is_empty() {
            return Some(key.to_string());
        }
    }
    None
}

/// The skeleton's head node name — CE human rigs use `head_m` (midline `_m`
/// suffix), but resolve it from the skeleton so a differently-named rig still
/// binds. Falls back to `head_m`.
pub(super) fn cev_head_node_name(skel: &TagFile) -> String {
    let names: Vec<String> = skel
        .root()
        .field_path("nodes")
        .and_then(|f| f.as_block())
        .map(|block| {
            (0..block.len())
                .filter_map(|i| block.element(i).and_then(|e| e.read_string_id("name")))
                .collect()
        })
        .unwrap_or_default();
    cev_head_node_name_in(&names)
}

/// [`cev_head_node_name`] among a skeleton's node `names`: `head_m` or
/// `head` exactly, else the first name holding `head`, else `head_m`.
pub(super) fn cev_head_node_name_in(names: &[String]) -> String {
    names
        .iter()
        .find(|n| n.eq_ignore_ascii_case("head_m") || n.eq_ignore_ascii_case("head"))
        .or_else(|| names.iter().find(|n| n.to_ascii_lowercase().contains("head")))
        .cloned()
        .unwrap_or_else(|| "head_m".to_owned())
}

/// Resolve and append a human model's MetaHuman head (face + facial hair) to
/// `out`, bound to the classic `head` node for every needed head-region
/// permutation. A no-op for non-human models (no MetaHuman actor / no matching
/// DT row).
pub(super) fn cev_add_metahuman_head(
    mount: CevMount<'_>,
    model_key: &str,
    needed: &std::collections::BTreeSet<(String, String)>,
    head_node: &str,
    high_detail: bool,
    out: &mut CevMeshes,
) {
    let containers = mount.containers;
    let Some(key) = cev_metahuman_character_key(containers, model_key) else {
        return;
    };
    let tables = match cev_metahuman_tables(containers) {
        Ok(tables) => tables,
        Err(error) => {
            out.skipped.push(format!("the MetaHuman head: {error}"));
            return;
        }
    };

    // The model's permutations for `region` (fall back to every distinct
    // permutation it needs when the region declares none).
    let perms_for = |region: &str| -> Vec<String> {
        let mut p: Vec<String> = needed
            .iter()
            .filter(|(r, _)| r.eq_ignore_ascii_case(region))
            .map(|(_, p)| p.clone())
            .collect();
        if p.is_empty() {
            p = needed.iter().map(|(_, p)| p.clone()).collect();
            p.sort();
            p.dedup();
        }
        p
    };

    // Captured from the face rig while emitting the head; anchors the hat.
    let mut head_anchor: Option<[f32; 3]> = None;

    // Head: the face + facial-hair skeletal meshes, world-space baked to `head`.
    // Mirrors the game's `BPC_MetaHumanCreator`: heroes (johnson/keyes/…) key
    // straight to a `DT_MetaHumanHeads` row (its `GetDataTableRowFromName`);
    // generic humans (crewman/marine, keyed malecrewman/basemarine/…) have no
    // per-character row — the game randomizes within the gender's `Type` group
    // (`CreateHeadArrayGroups_{Male,Female}_Names`). There is no canonical head
    // for a generic, so for a stable preview we pick the first row of the matching
    // `Type` (grouping by the authoritative DT `Type` field, not the row name).
    let head_row = tables.heads.get(&key).or_else(|| {
        // Gender from the character key or the model path (`.../marine_female/...`
        // or `crewman_female`) — the game's `bIsFemale`/`bUseFemaleHeads`. Checking
        // both holds whichever of several actors sharing a model gave the key.
        // Default male.
        let female = key.contains("female") || model_key.to_ascii_lowercase().contains("female");
        let want_type = if female { "female" } else { "male" };
        tables
            .heads
            .iter()
            .filter(|(_, row)| row.type_.eq_ignore_ascii_case(want_type))
            .min_by(|a, b| a.0.cmp(b.0))
            .map(|(_, row)| row)
    });
    if let Some(row) = head_row {
        let head_perms = perms_for("head");
        // The face first, marked as the face: only its anchor seats the hat.
        let mut refs: Vec<(&(String, String), bool)> = Vec::new();
        if let Some(h) = &row.head {
            refs.push((h, true));
        }
        refs.extend(row.hair.iter().map(|hair| (hair, false)));
        for ((pkg, asset), is_face) in refs {
            let mesh = match cev_read_skeletal_mesh(mount, pkg) {
                Ok(mesh) => mesh,
                Err(error) => {
                    out.skipped.push(error);
                    continue;
                }
            };
            // Each mesh's own `head` bone world position anchors it to the classic
            // head node; the face's also marks the hat below. One with no head
            // bone has nowhere to sit, and is left out rather than placed by a
            // made-up origin.
            let Some(anchor) = cev_metahuman_head_anchor(&mesh) else {
                out.skipped.push(format!("{asset}: it has no head bone to seat it on the head node"));
                continue;
            };
            if is_face {
                head_anchor = Some(anchor);
            }
            let mats = cev_read_default_materials(mount, pkg);
            for perm in &head_perms {
                out.world.push((
                    "head".to_string(),
                    perm.clone(),
                    asset.clone(),
                    mesh.clone(),
                    head_node.to_string(),
                    mats.clone(),
                    anchor,
                ));
            }
        }
    }

    // Helmet/hat: `SM_*` are hats authored world-aligned at the MetaHuman head
    // socket (anchored to the face rig's `head` bone); `SK_*` are world-space
    // skeletal helmets. Emit to the `helmet` region on the classic head node.
    if let Some(hrow) = tables.helmets.get(&key)
        && let Some((pkg, asset)) = &hrow.mesh {
            let helmet_perms = perms_for("helmet");
            if hrow.skeletal {
                let mesh = cev_read_skeletal_mesh(mount, pkg)
                    .map_err(|error| out.skipped.push(error))
                    .ok();
                if let Some(mesh) = mesh {
                    let mats = cev_read_default_materials(mount, pkg);
                    let anchor = cev_metahuman_head_anchor(&mesh).unwrap_or([0.0; 3]);
                    for perm in &helmet_perms {
                        out.world.push((
                            "helmet".to_string(),
                            perm.clone(),
                            asset.clone(),
                            mesh.clone(),
                            head_node.to_string(),
                            mats.clone(),
                            anchor,
                        ));
                    }
                }
            } else if head_anchor.is_none() {
                // A hat is authored at the face rig's head socket. With no
                // face to anchor it, it would be placed as a bone-local
                // mesh-sync part instead, somewhere else entirely.
                out.skipped.push(format!(
                    "{asset}: a hat needs the face's head bone to sit on, and there is no face"
                ));
            } else if let Ok(mesh) = cev_read_static_mesh(mount, pkg, high_detail, &mut out.skipped)
                    .map_err(|error| out.skipped.push(error))
            {
                let mats = cev_read_default_materials(mount, pkg);
                for perm in &helmet_perms {
                    out.statics.push((
                        "helmet".to_string(),
                        perm.clone(),
                        asset.clone(),
                        mesh.clone(),
                        head_node.to_string(),
                        mats.clone(),
                        blam_tags::iostore::unversioned::MeshTransform::default(),
                        head_anchor,
                    ));
                }
            }
        }
}

/// The MetaHuman face rig's `head` bone world position (UE cm) — the anchor a
/// hat/helmet is authored relative to. `None` if the mesh has no head bone.
/// Whether a bone name has `head` as one of its `_`-separated words: a
/// substring would also take a face rig's `FACIAL_C_Forehead`.
pub(super) fn names_the_head(name: &str) -> bool {
    name.split('_').any(|word| word.eq_ignore_ascii_case("head"))
}

fn cev_metahuman_head_anchor(face: &SkeletalMesh) -> Option<[f32; 3]> {
    let idx = face
        .bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case("head"))
        .or_else(|| face.bones.iter().position(|b| names_the_head(&b.name)))?;
    let world = blam_tags::jms::ue_bind_world(&face.bones);
    let m = world.get(idx)?;
    Some([m.m[0][3], m.m[1][3], m.m[2][3]])
}

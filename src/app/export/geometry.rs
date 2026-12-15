//! geometry export operations.
//! It owns export transformation and file-output preparation; interactive UI and document lifecycle management belong elsewhere.

use super::*;

use blam_tags::game::Game;
use blam_tags::jms_generation::Halo1Permutation;

/// Write `jms` the way `target`'s tools import it.
///
/// Halo 2 and later take one file, `<dir>/<file_name>`, at the target's JMS
/// version. Halo CE takes a permutation from a file's name, so the JMS is
/// split into one `<halo1_dir>/<permutation>.jms` per permutation, the
/// shader on each material line and the region in the region list. Every
/// JMS that reaches here carries its permutation and region in its material
/// labels, a Halo CE collision JMS included (built that way so the preview
/// can tell its permutations apart), so the split goes by that form and not
/// by the source game: Halo CE tool.exe's collision import makes one
/// permutation per file, named by its lowercased stem (haloce_mcc_tool.exe
/// sub_43BB70), and a merged file would come in as one. Whatever the target
/// cannot hold is added to `notes`.
fn write_jms_for_target(
    jms: &JmsFile,
    target: Game,
    dir: &Path,
    file_name: &str,
    halo1_dir: &Path,
    notes: &mut Vec<String>,
) -> anyhow::Result<Vec<PathBuf>> {
    if target == Game::Halo1 {
        let (permutations, warnings) = jms.split_for_halo1();
        notes.extend(warnings);
        return write_halo1_permutations(&permutations, halo1_dir);
    }
    fs::create_dir_all(dir)?;
    let path = dir.join(file_name);
    write_buffered(&path, |file| {
        jms.write(file, target.jms_version())?;
        Ok(())
    })?;
    Ok(vec![path])
}

/// Create `path` and write it through a buffer, flushed before returning.
///
/// A `BufWriter` dropped unflushed swallows the error of its last write, so a
/// full disk would leave a truncated file that was reported as written.
fn write_buffered(
    path: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<fs::File>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut file = std::io::BufWriter::new(fs::File::create(path)?);
    write(&mut file)?;
    std::io::Write::flush(&mut file)?;
    Ok(())
}

/// One Halo CE JMS per permutation, named for it, in `dir`.
fn write_halo1_permutations(
    permutations: &[Halo1Permutation],
    dir: &Path,
) -> anyhow::Result<Vec<PathBuf>> {
    fs::create_dir_all(dir)?;
    let mut written = Vec::with_capacity(permutations.len());
    for permutation in permutations {
        let path = dir.join(permutation.file_name());
        write_buffered(&path, |file| {
            permutation.jms.write(file, Game::Halo1.jms_version())?;
            Ok(())
        })?;
        written.push(path);
    }
    Ok(written)
}

/// A render model's geometry for `target`. A Halo CE gbxmodel is read one
/// permutation at a time — the form Halo CE tool.exe imports — and, for a
/// later target, merged into one file whose material lines carry each
/// triangle's permutation and region.
fn write_render_geometry(
    tag: &TagFile,
    target: Game,
    dir: &Path,
    stem: &str,
    halo1_dir: &Path,
    notes: &mut Vec<String>,
) -> anyhow::Result<Vec<PathBuf>> {
    let source = Game::of(tag);
    if source != Game::Halo1 {
        let jms = render_jms_for_game(tag)?;
        return write_jms_for_target(
            &jms,
            target,
            dir,
            &format!("{stem}.render.jms"),
            halo1_dir,
            notes,
        );
    }
    let permutations = JmsFile::gbxmodel_permutation_names(tag)
        .into_iter()
        .map(|name| {
            let jms = JmsFile::from_gbxmodel_permutation(tag, Some(&name))?;
            Ok(Halo1Permutation { name, jms })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    if target == Game::Halo1 {
        return write_halo1_permutations(&permutations, halo1_dir);
    }
    let (jms, warnings) = JmsFile::merge_halo1_permutations(&permutations);
    notes.extend(warnings);
    write_jms_for_target(
        &jms,
        target,
        dir,
        &format!("{stem}.render.jms"),
        halo1_dir,
        notes,
    )
}

/// Whether `target`'s tools import render geometry from an ASS: the Halo 3
/// family's do; Halo CE's read no ASS, and Halo 2's take one only for
/// structure.
fn takes_render_ass(target: Game) -> bool {
    target == Game::Halo3
}

/// The ASS version `target` reads, or — Halo CE has no ASS — the source's,
/// with a note saying so.
fn ass_version_for(source: Game, target: Game, notes: &mut Vec<String>) -> u32 {
    match target.ass_version() {
        Some(version) => version as u32,
        None => {
            notes.push(
                "Halo CE has no ASS format, so ASS geometry keeps this game's version".to_owned(),
            );
            source.ass_version().unwrap_or(7) as u32
        }
    }
}

/// `message`, with `notes` after it.
fn with_notes(mut message: String, notes: &[String]) -> String {
    if !notes.is_empty() {
        let _ = write!(message, " — {}", notes.join("; "));
    }
    message
}

/// The file paths written, for a status line.
fn display_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Extract `entry`'s geometry for `target`'s tools: the JMS and ASS versions
/// that game imports, and for Halo CE one JMS per permutation (see
/// [`write_jms_for_target`]). A render model with instance placements is
/// written as an ASS only for the Halo 3 family; Halo CE and Halo 2 get its
/// JMS, which bakes the placements in. Level and particle geometry keep the
/// source game's form.
pub(in crate::app) fn extract_geometry_for_entry(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
    target: Game,
) -> anyhow::Result<String> {
    match &entry.group_tag.to_be_bytes() {
        b"hlmt" => extract_model_geometry(source, entry, output, target),
        b"scnr" => extract_scenario_geometry(source, entry, output, target),
        b"sbsp" => {
            let tag = read_entry(source, entry)?;
            let shaders = kit_shader_collections(source);
            let shaders: &dyn blam_tags::shader_collections::ShaderResolver = match &shaders {
                Some(shaders) => shaders,
                None => &blam_tags::shader_collections::NoShaders,
            };
            extract_bsp_geometry(&tag, &tag_file_stem(entry), output, target, shaders)
        }
        b"mode" | b"mod2" => {
            let tag = read_entry(source, entry)?;
            let stem = tag_file_stem(entry);
            let mut notes = Vec::new();
            let written = write_render_geometry(
                &tag,
                target,
                output,
                &stem,
                &output.join("models"),
                &mut notes,
            )?;
            Ok(with_notes(
                format!(
                    "Extracted render_model geometry {}",
                    display_paths(&written)
                ),
                &notes,
            ))
        }
        // Neither of these tags stores its own bone transforms, so both need the
        // owning model's skeleton to come out anywhere but the origin.
        group @ (b"coll" | b"phmo") => {
            let collision = group == b"coll";
            let tag = read_entry(source, entry)?;
            fs::create_dir_all(output)?;
            let stem = tag_file_stem(entry);
            let skeleton = owning_model_skeleton(source, entry);
            let nodes = skeleton.as_ref().map(ModelSkeleton::nodes);
            let mut jms = if collision {
                collision_jms_for_game(&tag, nodes)?
            } else {
                physics_jms_for_game(&tag, nodes)?
            };
            if let Some(skel) = skeleton.as_ref().and_then(ModelSkeleton::campaign_evolved) {
                jms.reorient_for_campaign_evolved(skel);
            }
            let (group_name, kind) = if collision {
                ("collision_model", "collision")
            } else {
                ("physics_model", "physics")
            };
            let source_game = Game::of(&tag);
            let mut notes = Vec::new();
            if skeleton.is_none() {
                notes.push(
                    "no owning model found, so every bone is at the origin — extract the \
                     .model that references this tag instead"
                        .to_owned(),
                );
            }
            if !collision && target == Game::Halo1 && source_game != Game::Halo1 {
                anyhow::bail!("Halo CE has no physics model, so there is nothing to write for it");
            }
            let written = write_jms_for_target(
                &jms,
                target,
                output,
                &format!("{stem}.{kind}.jms"),
                &output.join("physics"),
                &mut notes,
            )?;
            Ok(with_notes(
                format!(
                    "Extracted {group_name} geometry {}",
                    display_paths(&written)
                ),
                &notes,
            ))
        }
        // A particle_model is the merged geometry of every object in the
        // JMI it was imported from, so it comes back out as that manifest
        // plus one JMS per object — the layout `import particle model`
        // reads. `pmdf` is Halo 3 / Reach / Halo 4; `PRTM` is Halo 2's
        // unrelated tag of the same name, which additionally stores the
        // original object names.
        b"pmdf" | b"PRTM" => {
            let tag = read_entry(source, entry)?;
            let stem = tag_file_stem(entry);
            let summary =
                blam_tags::extract::particle_model::particle_model_to_dir(&tag, output, &stem)?;
            let objects = summary
                .emitted
                .iter()
                .filter(|e| e.object.is_some())
                .count();
            let manifest = summary
                .emitted
                .first()
                .map(|e| e.path.display().to_string())
                .unwrap_or_default();
            Ok(format!(
                "Extracted particle geometry {manifest} ({objects} object{}){}{}",
                if objects == 1 { "" } else { "s" },
                if summary.names_are_authentic {
                    ""
                } else {
                    " — this engine stores no object names, so they are \
                     numbered from the tag name"
                },
                if target == Game::of(&tag) {
                    ""
                } else {
                    " — particle geometry is written in this game's own form"
                },
            ))
        }
        _ => anyhow::bail!(
            "geometry extraction is not available for {}",
            format_group_tag(entry.group_tag)
        ),
    }
}

/// The rest pose a collision or physics JMS is composed against, plus — on
/// Campaign Evolved — the `skeleton model` whose Halo-style armature the
/// finished file is reoriented onto.
pub(in crate::app) struct ModelSkeleton {
    nodes: Vec<blam_tags::JmsNode>,
    campaign_evolved: Option<TagFile>,
}

impl ModelSkeleton {
    pub(in crate::app) fn nodes(&self) -> &[blam_tags::JmsNode] {
        &self.nodes
    }

    fn campaign_evolved(&self) -> Option<&TagFile> {
        self.campaign_evolved.as_ref()
    }
}

/// Collision and physics geometry is stored bone-local, and neither tag carries
/// its own bone transforms — those live in the `render_model` (or, on Campaign
/// Evolved, the `skeleton model`) that the owning `.model` names. Extracting one
/// of those tags on its own therefore had nothing to compose against: every bone
/// came out at the origin and every hull and shape piled up on top of it, which
/// is what a rigged model looks like collapsed to 0,0,0.
///
/// A standalone tag names no skeleton, so the owner is found by the tag's own
/// path: `objects/…/flood_tank.collision_model` belongs to
/// `objects/…/flood_tank.model`. Measured across the 2,486 collision and physics
/// tags in the Halo 3 tag set, that names a render_model one of the tag's real
/// owners uses in 2,479 cases; the 7 remaining have no `.model` beside them and
/// fall through to the render_model at the same path. Anything still unresolved
/// returns `None` and the export degrades to the old unposed output rather than
/// to a wrong pose.
pub(in crate::app) fn owning_model_skeleton(
    source: &TagSource,
    entry: &TagEntry,
) -> Option<ModelSkeleton> {
    let reference = entry_reference_path(source, entry)?;
    if let Ok(model) = load_referenced_tag_from_source(source, &reference, "model", *b"hlmt")
        && let Some(skeleton) = model_skeleton(source, &model) {
            return Some(skeleton);
        }
    // No `.model` beside the tag (or it named no usable skeleton) — a render
    // tag at the same path is the next-best owner. Halo CE has no hlmt wrapper
    // and calls that tag `gbxmodel`; later engines call it `render_model`.
    let render = load_referenced_tag_from_source(source, &reference, "render_model", *b"mode")
        .or_else(|_| load_referenced_tag_from_source(source, &reference, "gbxmodel", *b"mod2"))
        .ok()?;
    Some(ModelSkeleton {
        nodes: render_model_skeleton(&render).ok()?,
        campaign_evolved: None,
    })
}

/// The rest pose a `.model` supplies to its collision and physics geometry:
/// the render_model's bind pose, or the `skeleton model` on Campaign Evolved,
/// which ships no render_model at all.
pub(in crate::app) fn model_skeleton(source: &TagSource, model: &TagFile) -> Option<ModelSkeleton> {
    let root = model.root();
    if let Some(reference) = tag_ref_path(&root, "render model")
        && let Ok(render) =
            load_referenced_tag_from_source(source, &reference, "render_model", *b"mode")
            && let Ok(nodes) = render_model_skeleton(&render) {
                return Some(ModelSkeleton {
                    nodes,
                    campaign_evolved: None,
                });
            }
    let reference = tag_ref_path(&root, "skeleton model")?;
    let skeleton =
        load_referenced_tag_from_source(source, &reference, "skeleton_model", *b"skel").ok()?;
    // Deliberately the raw rest pose — see the note in `extract_model_geometry`
    // on why the reorientation is applied after the geometry is placed.
    let nodes = JmsFile::skeleton_rest_pose(&skeleton).ok()?;
    Some(ModelSkeleton {
        nodes,
        campaign_evolved: Some(skeleton),
    })
}

/// Read the bind pose through the same [`RenderModel`] conversion as the live
/// preview, then compose it to world space in JMS centimetres. This matters on
/// Halo CE: gbxmodel stores the inverse of each parent-relative bind rotation,
/// and `RenderModel::from_tag` corrects that historical on-disk convention.
pub(in crate::app) fn render_model_skeleton(
    tag: &TagFile,
) -> anyhow::Result<Vec<blam_tags::JmsNode>> {
    let model = RenderModel::from_tag(tag)?;
    Ok(render_model_skeleton_nodes(&model))
}

fn render_model_skeleton_nodes(model: &RenderModel) -> Vec<blam_tags::JmsNode> {
    let mut world: Vec<blam_tags::JmsNode> = Vec::with_capacity(model.nodes.len());
    for node in &model.nodes {
        let local_rotation = node.default_rotation.normalized();
        let local_translation = node.default_translation;
        let (rotation, translation) = if node.parent_node >= 0
            && let Some(parent) = world.get(node.parent_node as usize)
        {
            (
                (parent.rotation * local_rotation).normalized(),
                parent.translation
                    + (parent.rotation
                        * blam_tags::math::RealVector3d {
                            i: local_translation.x * 100.0,
                            j: local_translation.y * 100.0,
                            k: local_translation.z * 100.0,
                        }),
            )
        } else {
            (
                local_rotation,
                blam_tags::math::RealPoint3d {
                    x: local_translation.x * 100.0,
                    y: local_translation.y * 100.0,
                    z: local_translation.z * 100.0,
                },
            )
        };
        world.push(blam_tags::JmsNode {
            name: node.name.clone(),
            parent: node.parent_node,
            rotation,
            translation,
        });
    }
    world
}

/// A tag's own reference path, in the backslash form tag references use.
///
/// Taken from where the tag physically lives rather than from its display path
/// where possible: a monolithic cache stores the reference name verbatim, and a
/// loose file's is its path under the tags root. The display path is only a
/// fallback because building it replaces whatever follows the last dot with the
/// group's friendly extension, which truncates the handful of authoring names
/// that contain a literal dot.
fn entry_reference_path(source: &TagSource, entry: &TagEntry) -> Option<String> {
    let extension = entry
        .group_name
        .as_deref()
        .or_else(|| group_tag_to_extension(entry.group_tag))?;
    let strip = |path: &str| -> Option<String> {
        let reference = path
            .strip_suffix(&format!(".{extension}"))
            .unwrap_or_else(|| crate::core::tag_path::without_extension(path));
        (!reference.is_empty()).then(|| reference.to_owned())
    };
    match &entry.location {
        TagEntryLocation::Monolithic { name, .. } if !name.is_empty() => Some(name.clone()),
        TagEntryLocation::LooseFile(path) => {
            let root = match source {
                TagSource::LooseFolder { root, .. } => Some(root.clone()),
                TagSource::SingleFile { path } => derive_tags_root(path),
                _ => None,
            }?;
            strip(&tag_path::relative_tag_path(path.strip_prefix(&root).ok()?))
        }
        _ => strip(&entry.display_path),
    }
}

/// Halo 1 keeps collision geometry in `model_collision_geometry`, which stores
/// its BSPs per node with no region/permutation nesting; every later engine uses
/// `collision_model`. Reading a Halo 1 tag with the later walker found no `bsps`
/// under any permutation and wrote an empty file.
pub(in crate::app) fn collision_jms_for_game(
    tag: &TagFile,
    skeleton: Option<&[blam_tags::JmsNode]>,
) -> anyhow::Result<JmsFile> {
    Ok(match blam_tags::game::Game::of(tag) {
        // CE stores each BSP under a node and indexes it by that node's
        // region/permutation. Keep that hierarchy instead of turning the node
        // name into a JMS material label, and compose the node-local points
        // against the same-path gbxmodel skeleton when one is available.
        blam_tags::game::Game::Halo1 => halo1_collision_jms(tag, skeleton)?,
        _ => match skeleton {
            Some(skeleton) => JmsFile::from_collision_model_with_skeleton(tag, skeleton)?,
            None => JmsFile::from_collision_model(tag)?,
        },
    })
}

#[derive(Clone, Copy)]
struct CeCollisionEdge {
    start_vertex: i32,
    end_vertex: i32,
    forward_edge: i32,
    reverse_edge: i32,
    left_surface: i32,
    right_surface: i32,
}

/// Reconstruct a CE collision JMS while retaining the tag's actual
/// region/permutation cells. `blam-tags`' generic CE exporter labels cells by
/// node name, which is useful for a flat geometry export but is not enough for
/// the preview: Model Setup then mistakes `bip01 pelvis` for a permutation and
/// region, and multiple BSPs on one node lose their permutation identity.
fn halo1_collision_jms(
    tag: &TagFile,
    skeleton: Option<&[blam_tags::JmsNode]>,
) -> anyhow::Result<JmsFile> {
    let root = tag.root();
    let regions = root
        .field_path("regions")
        .and_then(|field| field.as_block())
        .ok_or_else(|| anyhow::anyhow!("model_collision_geometry has no regions block"))?;
    let nodes = root
        .field_path("nodes")
        .and_then(|field| field.as_block())
        .ok_or_else(|| anyhow::anyhow!("model_collision_geometry has no nodes block"))?;
    let collision_materials = root
        .field_path("materials")
        .and_then(|field| field.as_block())
        .ok_or_else(|| anyhow::anyhow!("model_collision_geometry has no materials block"))?;

    // Reuse the shared reader for node names/parents. CE collision tags do not
    // carry bind transforms, so the returned identity transforms are exactly
    // what an unposed standalone export needs.
    let mut out = JmsFile::from_model_collision_geometry(tag)?;
    out.materials.clear();
    out.vertices.clear();
    out.triangles.clear();
    out.regions.clear();
    for region_index in 0..regions.len() {
        let name = regions
            .element(region_index)
            .and_then(|region| region.read_string("name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("region {region_index}"));
        out.regions.push(name);
    }

    let skeleton_map = skeleton.map(|target| {
        out.nodes
            .iter()
            .map(|source| target.iter().position(|node| node.name == source.name))
            .collect::<Vec<_>>()
    });
    if let (Some(skeleton), Some(map)) = (skeleton, skeleton_map.as_ref()) {
        for (node, target_index) in out.nodes.iter_mut().zip(map) {
            let Some(target) = target_index.and_then(|index| skeleton.get(index)) else {
                continue;
            };
            node.rotation = target.rotation;
            node.translation = target.translation;
        }
    }

    for node_index in 0..nodes.len() {
        let Some(node) = nodes.element(node_index) else {
            continue;
        };
        let region_index = node.read_int_any("region").unwrap_or(-1) as i32;
        let region = (region_index >= 0)
            .then(|| regions.element(region_index as usize))
            .flatten();
        let region_name = region
            .as_ref()
            .and_then(|region| region.read_string("name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "default".to_owned());
        let permutations = region
            .as_ref()
            .and_then(|region| region.field("permutations"))
            .and_then(|field| field.as_block());
        let Some(bsps) = node.field("bsps").and_then(|field| field.as_block()) else {
            continue;
        };

        for bsp_index in 0..bsps.len() {
            let permutation_name = permutations
                .as_ref()
                .and_then(|permutations| permutations.element(bsp_index))
                .and_then(|permutation| permutation.read_string("name"))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "default".to_owned());
            let Some(bsp) = bsps.element(bsp_index) else {
                continue;
            };
            append_halo1_collision_bsp(
                &bsp,
                BspPlacement {
                    node_index,
                    region_index,
                    region_name: &region_name,
                    permutation_name: &permutation_name,
                },
                &collision_materials,
                skeleton,
                skeleton_map.as_deref(),
                &mut out,
            );
        }
    }
    Ok(out)
}

/// Where a Halo 1 collision BSP sits in the model: the node it moves with,
/// and the region and permutation its surfaces belong to.
#[derive(Clone, Copy)]
struct BspPlacement<'a> {
    node_index: usize,
    region_index: i32,
    region_name: &'a str,
    permutation_name: &'a str,
}

fn append_halo1_collision_bsp(
    bsp: &TagStruct<'_>,
    placement: BspPlacement<'_>,
    collision_materials: &TagBlock<'_>,
    skeleton: Option<&[blam_tags::JmsNode]>,
    skeleton_map: Option<&[Option<usize>]>,
    out: &mut JmsFile,
) {
    let BspPlacement { node_index, region_index, region_name, permutation_name } = placement;
    let Some(surfaces) = bsp.field("surfaces").and_then(|field| field.as_block()) else {
        return;
    };
    let Some(edges) = bsp.field("edges").and_then(|field| field.as_block()) else {
        return;
    };
    let Some(vertices) = bsp.field("vertices").and_then(|field| field.as_block()) else {
        return;
    };

    let edge_rows = (0..edges.len())
        .filter_map(|index| edges.element(index))
        .map(|edge| CeCollisionEdge {
            start_vertex: edge.read_int_any("start vertex").unwrap_or(-1) as i32,
            end_vertex: edge.read_int_any("end vertex").unwrap_or(-1) as i32,
            forward_edge: edge.read_int_any("forward edge").unwrap_or(-1) as i32,
            reverse_edge: edge.read_int_any("reverse edge").unwrap_or(-1) as i32,
            left_surface: edge.read_int_any("left surface").unwrap_or(-1) as i32,
            right_surface: edge.read_int_any("right surface").unwrap_or(-1) as i32,
        })
        .collect::<Vec<_>>();
    let points = (0..vertices.len())
        .filter_map(|index| vertices.element(index))
        .map(
            |vertex| match vertex.field("point").and_then(|field| field.value()) {
                Some(TagFieldData::RealPoint3d(point)) => point,
                Some(TagFieldData::RealVector3d(vector)) => blam_tags::math::RealPoint3d {
                    x: vector.i,
                    y: vector.j,
                    z: vector.k,
                },
                _ => blam_tags::math::RealPoint3d::ZERO,
            },
        )
        .map(|point| {
            let local = point * 100.0;
            let target = skeleton_map
                .and_then(|map| map.get(node_index))
                .copied()
                .flatten();
            match target.and_then(|index| skeleton.and_then(|nodes| nodes.get(index))) {
                Some(node) => node.translation + node.rotation.rotate(local.as_vector()),
                None => local,
            }
        })
        .collect::<Vec<_>>();
    // The weight names the node in `out.nodes`, which is the collision tag's
    // own node list (only its transforms were copied from the skeleton). The
    // skeleton index would point at the wrong node, or past the end, whenever
    // the gbxmodel orders its nodes differently.
    let weight_node = node_index as i16;

    for surface_index in 0..surfaces.len() {
        let Some(surface) = surfaces.element(surface_index) else {
            continue;
        };
        let first_edge = surface.read_int_any("first edge").unwrap_or(-1) as i32;
        let polygon = walk_halo1_collision_surface(surface_index as i32, first_edge, &edge_rows);
        if polygon.len() < 3 {
            continue;
        }
        let source_material = surface.read_int_any("material").unwrap_or(-1) as i32;
        let shader_name = (source_material >= 0)
            .then(|| collision_materials.element(source_material as usize))
            .flatten()
            .and_then(|material| material.read_string("name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "default".to_owned());
        let label = format!("{permutation_name} {region_name}");
        let material_index = out
            .materials
            .iter()
            .position(|material| material.name == shader_name && material.material_name == label)
            .unwrap_or_else(|| {
                out.materials.push(blam_tags::JmsMaterial {
                    name: shader_name,
                    material_name: label,
                });
                out.materials.len() - 1
            }) as i32;

        for corner in 1..polygon.len() - 1 {
            let triangle = [polygon[0], polygon[corner], polygon[corner + 1]];
            let base = out.vertices.len() as u32;
            for point_index in triangle {
                let position = points
                    .get(point_index as usize)
                    .copied()
                    .unwrap_or(blam_tags::math::RealPoint3d::ZERO);
                out.vertices.push(blam_tags::JmsVertex {
                    position,
                    normal: blam_tags::math::RealVector3d {
                        i: 0.0,
                        j: 0.0,
                        k: 1.0,
                    },
                    tangent: None,
                    binormal: None,
                    node_sets: vec![(weight_node, 1.0)],
                    uvs: vec![blam_tags::math::RealPoint2d::ZERO],
                    color: None,
                });
            }
            out.triangles.push(blam_tags::JmsTriangle {
                material: material_index,
                v: [base, base + 1, base + 2],
                region: region_index.max(0),
            });
        }
    }
}

fn walk_halo1_collision_surface(
    surface: i32,
    first_edge: i32,
    edges: &[CeCollisionEdge],
) -> Vec<i32> {
    if first_edge < 0 {
        return Vec::new();
    }
    let mut polygon = Vec::new();
    let mut edge_index = first_edge;
    for _ in 0..=edges.len() {
        let Some(edge) = edges.get(edge_index as usize) else {
            break;
        };
        let next = if edge.left_surface == surface {
            polygon.push(edge.start_vertex);
            edge.forward_edge
        } else if edge.right_surface == surface {
            polygon.push(edge.end_vertex);
            edge.reverse_edge
        } else {
            break;
        };
        if next == first_edge {
            break;
        }
        if next < 0 || next == edge_index {
            return Vec::new();
        }
        edge_index = next;
    }
    polygon
}

/// Halo 2 physics models store their shapes flat; Halo 3 and later nest them
/// behind rigid-body shape references.
pub(in crate::app) fn physics_jms_for_game(
    tag: &TagFile,
    skeleton: Option<&[blam_tags::JmsNode]>,
) -> anyhow::Result<JmsFile> {
    Ok(match (blam_tags::game::Game::of(tag), skeleton) {
        (blam_tags::game::Game::Halo2, Some(skeleton)) => {
            JmsFile::from_physics_model_h2_with_skeleton(tag, skeleton)?
        }
        (blam_tags::game::Game::Halo2, None) => JmsFile::from_physics_model_h2(tag)?,
        (_, Some(skeleton)) => JmsFile::from_physics_model_with_skeleton(tag, skeleton)?,
        (_, None) => JmsFile::from_physics_model(tag)?,
    })
}

pub(in crate::app) fn extract_model_geometry(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
    target: Game,
) -> anyhow::Result<String> {
    let mut notes = Vec::new();
    let model = read_entry(source, entry)?;
    let root = model.root();
    let render_ref = tag_ref_path(&root, "render model");
    let collision_ref = tag_ref_path(&root, "collision model");
    let physics_ref =
        tag_ref_path(&root, "physics_model").or_else(|| tag_ref_path(&root, "physics model"));
    let skeleton_ref = tag_ref_path(&root, "skeleton model");
    let stem = tag_file_stem(entry);

    let mut emitted = Vec::new();
    let mut skipped = Vec::new();

    let render_tag = match render_ref.as_deref() {
        Some(reference) => {
            match load_referenced_tag_from_source(source, reference, "render_model", *b"mode") {
                Ok(tag) => Some(tag),
                Err(error) => {
                    skipped.push(format!("render: {error}"));
                    None
                }
            }
        }
        None => {
            // Campaign Evolved keeps render geometry in Unreal assets (it has a
            // `skeleton model` instead of a `render model`). Reconstruct the
            // high-resolution render JMS from the Unreal Nanite/skeletal meshes
            // fused onto the classic skeleton_model rig.
            if let Some(skel_ref) = skeleton_ref.as_deref() {
                match crate::app::model_preview::campaign_evolved::campaign_evolved_render_jms(
                    &model, entry, source, skel_ref,
                ) {
                    Ok((jms, missing)) => {
                        // The meshes that would not read are absent from the
                        // JMS; say which rather than export a quietly partial
                        // model.
                        skipped.extend(missing.into_iter().map(|why| format!("render (CE): {why}")));
                        // Campaign Evolved runs on the Halo Reach engine, whose
                        // toolset uses the Halo 3-era JMS form — N-influence
                        // vertices with region/permutation in the material slot
                        // names — so that is what this JMS is built in.
                        let written = write_jms_for_target(
                            &jms,
                            target,
                            &output.join("render"),
                            &format!("{stem}.render.jms"),
                            &output.join("models"),
                            &mut notes,
                        )
                        .map(|written| format!("render {}", display_paths(&written)));
                        record_part("render (CE)", written, &mut emitted, &mut skipped);
                    }
                    Err(error) => skipped.push(format!("render (CE): {error}")),
                }
            } else {
                skipped.push("render: no render_model reference".to_owned());
            }
            None
        }
    };

    let render_jms_for_skeleton = match render_tag.as_ref() {
        Some(tag) => match render_jms_for_game(tag) {
            Ok(jms) => Some(jms),
            Err(error) => {
                skipped.push(format!("render skeleton: {error}"));
                None
            }
        },
        None => None,
    };
    // Campaign Evolved has no render_model to take a skeleton from, so collision
    // hulls stayed in bone-local space (every limb stacked on the pelvis) and
    // physics shapes hung off bones that were all at the origin. The
    // `skeleton model` holds the same rest pose the render path uses.
    let campaign_evolved_skeleton = match (render_tag.as_ref(), skeleton_ref.as_deref()) {
        (None, Some(reference)) => {
            match load_referenced_tag_from_source(source, reference, "skeleton_model", *b"skel") {
                Ok(tag) => Some(tag),
                Err(error) => {
                    skipped.push(format!("skeleton: {error}"));
                    None
                }
            }
        }
        _ => None,
    };
    // Deliberately the raw rest pose, not the armature the render JMS emits:
    // that one is reoriented, which preserves bone positions but changes almost
    // every rotation, and geometry composed against it would be twisted off its
    // bone. The reorientation is applied afterwards instead, once the geometry
    // is placed.
    let campaign_evolved_rest_pose = campaign_evolved_skeleton
        .as_ref()
        .and_then(|tag| JmsFile::skeleton_rest_pose(tag).ok());
    let skeleton = render_jms_for_skeleton
        .as_ref()
        .map(|jms| jms.nodes.as_slice())
        .or(campaign_evolved_rest_pose.as_deref());

    if let Some(tag) = render_tag.as_ref() {
        let render_dir = output.join("render");
        let game = Game::of(tag);
        let prefers_ass = matches!(game, Game::Halo3) && render_model_prefers_ass(tag);
        // Only the Halo 3 family's tools import render geometry from an ASS.
        // Halo CE's read no ASS at all, and Halo 2 MCC tool.exe reads an ASS
        // only for structure (its render, collision and physics verbs all take
        // a JMS), so those targets get the JMS this tag also builds, with the
        // instance placements baked into it as plain triangles.
        let writes_render_ass = prefers_ass && takes_render_ass(target);
        if prefers_ass && !writes_render_ass {
            let target_name = if target == Game::Halo1 { "Halo CE" } else { "Halo 2" };
            notes.push(format!(
                "{target_name} imports render geometry only as JMS, so this render model is \
                 written as JMS with its instance placements baked in"
            ));
        }
        if writes_render_ass {
            let version = ass_version_for(game, target, &mut notes);
            let written = (|| -> anyhow::Result<String> {
                let ass = AssFile::from_render_model(tag)?;
                fs::create_dir_all(&render_dir)?;
                let path = render_dir.join(format!("{stem}.render.ASS"));
                write_buffered(&path, |file| {
                    ass.write_version(file, version)?;
                    Ok(())
                })?;
                Ok(format!("render {}", path.display()))
            })();
            record_part("render", written, &mut emitted, &mut skipped);
        } else if let Some(jms) = render_jms_for_skeleton.as_ref() {
            let written = write_jms_for_target(
                jms,
                target,
                &render_dir,
                &format!("{stem}.render.jms"),
                &output.join("models"),
                &mut notes,
            )
            .map(|written| format!("render {}", display_paths(&written)));
            record_part("render", written, &mut emitted, &mut skipped);
        }
    }

    match collision_ref.as_deref() {
        Some(reference) => {
            match load_referenced_tag_from_source(source, reference, "collision_model", *b"coll") {
                Ok(tag) => {
                    let written = (|| -> anyhow::Result<String> {
                        let mut jms = collision_jms_for_game(&tag, skeleton)?;
                        if let Some(skel) = campaign_evolved_skeleton.as_ref() {
                            jms.reorient_for_campaign_evolved(skel);
                        }
                        let written = write_jms_for_target(
                            &jms,
                            target,
                            &output.join("collision"),
                            &format!("{stem}.collision.jms"),
                            &output.join("physics"),
                            &mut notes,
                        )?;
                        Ok(format!("collision {}", display_paths(&written)))
                    })();
                    record_part("collision", written, &mut emitted, &mut skipped);
                }
                Err(error) => skipped.push(format!("collision: {error}")),
            }
        }
        None => skipped.push("collision: no collision_model reference".to_owned()),
    }

    match physics_ref.as_deref() {
        Some(reference) => {
            match load_referenced_tag_from_source(source, reference, "physics_model", *b"phmo") {
                Ok(_) if target == Game::Halo1 => {
                    skipped.push("physics: Halo CE has no physics model".to_owned());
                }
                Ok(tag) => {
                    let written = (|| -> anyhow::Result<String> {
                        let physics_dir = output.join("physics");
                        fs::create_dir_all(&physics_dir)?;
                        let mut jms = physics_jms_for_game(&tag, skeleton)?;
                        if let Some(skel) = campaign_evolved_skeleton.as_ref() {
                            jms.reorient_for_campaign_evolved(skel);
                        }
                        let path = physics_dir.join(format!("{stem}.physics.jms"));
                        write_buffered(&path, |file| {
                            jms.write(file, target.jms_version())?;
                            Ok(())
                        })?;
                        Ok(format!("physics {}", path.display()))
                    })();
                    record_part("physics", written, &mut emitted, &mut skipped);
                }
                Err(error) => skipped.push(format!("physics: {error}")),
            }
        }
        None => skipped.push("physics: no physics_model reference".to_owned()),
    }

    if emitted.is_empty() {
        anyhow::bail!(
            "model geometry extraction emitted nothing: {}",
            skipped.join("; ")
        );
    }
    let mut message = format!(
        "Extracted {} model geometry file(s) to {}",
        emitted.len(),
        output.display()
    );
    if !skipped.is_empty() {
        let _ = write!(message, "; skipped {}", skipped.join("; "));
    }
    Ok(with_notes(message, &notes))
}

/// One part of a model's geometry, as written or as the reason it was not.
///
/// A part that fails to build or write is skipped, like one whose tag would not
/// load, rather than ending the whole extraction: the parts before it are
/// already on disk, and an error that hides them reports less than happened.
fn record_part(
    part: &str,
    written: anyhow::Result<String>,
    emitted: &mut Vec<String>,
    skipped: &mut Vec<String>,
) {
    match written {
        Ok(line) => emitted.push(line),
        Err(error) => skipped.push(format!("{part}: {error:#}")),
    }
}

/// [`load_referenced_tag_from_source`] for a reader that only looks: a loose
/// tag comes from the tag store, shared with every other reader of it
/// (`core::source::store`, TAG-LOAD step 2), rather than parsed again.
pub(in crate::app) fn load_referenced_tag_shared(
    source: &TagSource,
    reference: &str,
    extension: &str,
    group_tag: [u8; 4],
) -> anyhow::Result<std::sync::Arc<TagFile>> {
    match source {
        TagSource::LooseFolder { root, .. } => {
            let path = resolve_tag_path(root, reference, extension);
            let entry = TagEntry {
                key: file_entry_key(&path),
                display_path: format!("{reference}.{extension}"),
                group_tag: u32::from_be_bytes(group_tag),
                group_name: Some(crate::core::source::intern_group_name(extension)),
                location: TagEntryLocation::LooseFile(path.clone()),
            };
            crate::core::source::read_entry_shared(source, &entry).map_err(|error| anyhow::anyhow!("{error:#}"))
        }
        _ => load_referenced_tag_from_source(source, reference, extension, group_tag).map(std::sync::Arc::new),
    }
}

pub(in crate::app) fn load_referenced_tag_from_source(
    source: &TagSource,
    reference: &str,
    extension: &str,
    group_tag: [u8; 4],
) -> anyhow::Result<TagFile> {
    let group_tag = u32::from_be_bytes(group_tag);
    match source {
        TagSource::LooseFolder { root, .. } => {
            let path = resolve_tag_path(root, reference, extension);
            let entry = TagEntry {
                key: file_entry_key(&path),
                display_path: format!("{reference}.{extension}"),
                group_tag,
                group_name: Some(crate::core::source::intern_group_name(extension)),
                location: TagEntryLocation::LooseFile(path.clone()),
            };
            // Flattened with the whole chain: `read_entry` already names the
            // path in its outer context, and callers format with plain
            // `{error}`, which would show only that and drop the cause.
            read_entry(source, &entry).map_err(|error| anyhow::anyhow!("{error:#}"))
        }
        TagSource::SingleFile { path } => {
            let root = derive_tags_root(path)
                .or_else(|| path.parent().map(Path::to_path_buf))
                .ok_or_else(|| {
                    anyhow::anyhow!("could not derive a tag root for {}", path.display())
                })?;
            let resolved = resolve_tag_path(&root, reference, extension);
            TagFile::read(&resolved)
                .map_err(|error| anyhow::anyhow!("read {} failed: {error}", resolved.display()))
        }
        TagSource::MonolithicCache { cache, .. } => cache
            .read_tag_by_name(group_tag, reference)
            .map_err(|error| anyhow::anyhow!("read {reference}.{extension} failed: {error}")),
        TagSource::IoStoreContainerSet { .. } => source
            .read_container_tag_by_ref(group_tag, reference)
            .map_err(|error| anyhow::anyhow!("read {reference}.{extension} failed: {error}")),
    }
}

pub(in crate::app) fn render_jms_for_game(tag: &TagFile) -> anyhow::Result<JmsFile> {
    Ok(match blam_tags::game::Game::of(tag) {
        blam_tags::game::Game::Halo1 => JmsFile::from_gbxmodel(tag)?,
        blam_tags::game::Game::Halo2 => JmsFile::from_h2_render_model(tag)?,
        blam_tags::game::Game::Halo3 => JmsFile::from_render_model(tag)?,
    })
}

pub(in crate::app) fn render_model_prefers_ass(tag: &TagFile) -> bool {
    let root = tag.root();
    let instance_mesh_index = root
        .field("instance mesh index")
        .and_then(|field| field.value())
        .and_then(|value| match value {
            TagFieldData::LongBlockIndex(index) => Some(index as i64),
            TagFieldData::CustomLongBlockIndex(index) => Some(index as i64),
            TagFieldData::ShortBlockIndex(index) => Some(index as i64),
            TagFieldData::LongInteger(index) => Some(index as i64),
            _ => None,
        })
        .unwrap_or(-1);
    let placements_len = root
        .field("instance placements")
        .and_then(|field| field.as_block())
        .map(|block| block.len())
        .unwrap_or(0);
    instance_mesh_index >= 0 && placements_len > 0
}

/// Adapts a [`TagSource`] into a [`blam_tags::extract::TagResolver`] so the
/// shared extraction orchestration can resolve child tag references
/// (jmad → render_model, scenario → structure_bsp/stli) through Baboon's
/// cache- and classic-aware loader.
struct SourceResolver<'a> {
    source: &'a TagSource,
    /// The kit's shader collections, when the export writes structure BSPs
    /// (see [`kit_shader_collections`]).
    shaders: Option<blam_tags::shader_collections::ShaderCollections>,
}

impl<'a> SourceResolver<'a> {
    fn new(source: &'a TagSource) -> Self {
        Self { source, shaders: None }
    }
}

impl blam_tags::extract::TagResolver for SourceResolver<'_> {
    fn resolve(
        &self,
        reference: &str,
        group_ext: &str,
        group_tag: u32,
    ) -> Result<TagFile, blam_tags::extract::ExtractError> {
        load_referenced_tag_from_source(self.source, reference, group_ext, group_tag.to_be_bytes())
            .map_err(|error| blam_tags::extract::ExtractError::resolve(error.to_string()))
    }

    fn shaders(&self) -> &dyn blam_tags::shader_collections::ShaderResolver {
        match &self.shaders {
            Some(shaders) => shaders,
            None => &blam_tags::shader_collections::NoShaders,
        }
    }
}

/// A loose kit's shader collections (`tags\levels\shader_collections.txt`
/// and the shader tags under each), so an exported structure BSP names each
/// material as tool will resolve it on re-import: `<collection> <name>` for
/// a shader only a named collection reaches. `None` for a source with no
/// tags folder or game, whose materials keep their shaders' own names.
fn kit_shader_collections(source: &TagSource) -> Option<blam_tags::shader_collections::ShaderCollections> {
    let (tags, game, definitions) = (source.loose_root()?, source.game()?, source.definitions_root()?);
    let groups = crate::app::import::blam_workflow::render_method_groups(definitions, game);
    let groups: Vec<(&str, u32)> = groups.iter().map(|(name, group)| (name.as_str(), *group)).collect();
    Some(blam_tags::shader_collections::ShaderCollections::read(tags, &groups))
}

/// The `.model` that owns a selected `model_animation_graph`, when swapping it
/// in for the graph would give the export a rest pose it does not otherwise
/// have.
///
/// Applied only to graphs whose `additional node data` leaves at least one
/// skeleton bone without a rest pose, so the 2,515 Reach graphs that are
/// already complete export byte-for-byte as before. The owner is found by the
/// graph's own path and then **verified**: it counts only if that model's
/// `animation` reference points back at this graph. Measured over Halo Reach,
/// that improves 45 of the 79 short graphs (`magnum`, `plasma_pistol`, and the
/// cinematic object graphs among them); the other 34 have no model beside them
/// and keep today's behaviour. Halo 3's 50 short graphs have no sibling model
/// at all, so nothing there changes.
///
/// A Campaign Evolved graph always goes through its model, complete rest pose
/// or not: the jmad carries nothing that marks it as Campaign Evolved, and the
/// extractor only reorients Campaign Evolved bones when it reaches them through
/// a `.model`. Exported on its own, the same animations came out with the
/// MetaHuman-splayed bones the model path corrects.
fn animation_graph_owner(source: &TagSource, entry: &TagEntry, jmad: &TagFile) -> Option<TagFile> {
    if entry.group_tag != u32::from_be_bytes(*b"jmad") {
        return None;
    }
    let skeleton = blam_tags::Skeleton::from_tag(jmad);
    if skeleton.is_empty() {
        return None;
    }
    let complete = animation_rest_pose_is_complete(jmad, &skeleton);
    if !animation_graph_wants_its_owner(source.game(), complete) {
        return None;
    }
    let reference = entry_reference_path(source, entry)?;
    let model = load_referenced_tag_from_source(source, &reference, "model", *b"hlmt").ok()?;
    let names_this_graph = tag_ref_path(&model.root(), "animation")
        .is_some_and(|r| r.eq_ignore_ascii_case(&reference));
    names_this_graph.then_some(model)
}

/// Whether a graph should be exported through its owning `.model` rather than
/// on its own: always for Campaign Evolved, whose reorientation only the model
/// path applies, and otherwise only when the graph lacks a full rest pose.
fn animation_graph_wants_its_owner(
    game: Option<crate::core::game::GameId>,
    rest_pose_complete: bool,
) -> bool {
    game == Some(crate::core::game::GameId::CampaignEvolved) || !rest_pose_complete
}

/// Whether the jmad's own `additional node data` gives every skeleton bone a
/// rest pose.
fn animation_rest_pose_is_complete(jmad: &TagFile, skeleton: &blam_tags::Skeleton) -> bool {
    let named: std::collections::HashSet<String> = jmad
        .root()
        .field_path("additional node data")
        .and_then(|field| field.as_block())
        .map(|block| {
            (0..block.len())
                .filter_map(|i| block.element(i)?.read_string_id("node name"))
                .filter(|name| !name.is_empty())
                .collect()
        })
        .unwrap_or_default();
    skeleton.nodes.iter().all(|node| named.contains(&node.name))
}

/// Extract every animation in `entry` (a jmad, `.model`, object tag, or
/// Halo CE `model_animations`) to JMA-family files under
/// `<output>/<stem>/animations/`, in-process via `blam_tags::extract`.
pub(in crate::app) fn extract_animations_for_entry(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
    target: Game,
) -> anyhow::Result<String> {
    let tag = read_entry(source, entry)?;
    let resolver = SourceResolver::new(source);
    let stem = tag_file_stem(entry);
    // A graph extracted on its own names no render_model, so its rest pose can
    // only come from `additional node data` — the denormalised copy inside the
    // jmad. 79 of Halo Reach's 2,594 graphs carry none at all, and those export
    // with every bone at identity. Hand the extractor the owning `.model`
    // instead, exactly as if the model had been the selected tag.
    let owner = animation_graph_owner(source, entry, &tag);
    let input = owner.as_ref().unwrap_or(&tag);
    let summary =
        blam_tags::extract::animation::animations_to_dir(input, &resolver, output, &stem, target)?;
    let mut message = format!(
        "Extracted {} animation(s) from {} into {} (JMA {})",
        summary.written,
        entry.display_path,
        output.display(),
        blam_tags::animation::jma_version(target),
    );
    if summary.skipped > 0 {
        let _ = write!(message, " ({} skipped)", summary.skipped);
    }
    // The engine's notes say what was skipped and which names collided; a
    // count alone gave the user nothing to act on.
    message.push_str(&listed_summary("note(s)", &summary.warnings));
    Ok(message)
}

/// Write a structure BSP's geometry in its own game's form, as the scenario
/// export does for each of a level's BSPs: Halo CE as render and collision JMS,
/// Halo 2 as a version 2 ASS, Halo 3 on as an ASS at `target`'s version. Reading
/// every game's BSP with the Halo 3 reader failed on Halo CE and Halo 2 ones.
///
/// `shaders` names each Halo 3-on material as tool will resolve it on
/// re-import ([`kit_shader_collections`]).
fn extract_bsp_geometry(
    tag: &TagFile,
    stem: &str,
    output: &Path,
    target: Game,
    shaders: &dyn blam_tags::shader_collections::ShaderResolver,
) -> anyhow::Result<String> {
    let source = Game::of(tag);
    let mut notes = Vec::new();
    if source != target && matches!(source, Game::Halo1 | Game::Halo2) {
        notes.push("level geometry is written in this game's own form".to_owned());
    }
    fs::create_dir_all(output)?;
    let written = match source {
        Game::Halo1 => blam_tags::extract::geometry::emit_ce_bsp_jms(tag, output, stem, true)?
            .into_iter()
            .map(|(path, _)| path)
            .collect(),
        Game::Halo2 => {
            let path = output.join(format!("{stem}.ASS"));
            let ass = AssFile::from_scenario_structure_bsp_h2(tag)?;
            write_buffered(&path, |file| {
                ass.write_version(file, 2)?;
                Ok(())
            })?;
            vec![path]
        }
        _ => {
            let version = ass_version_for(source, target, &mut notes);
            let path = output.join(format!("{stem}.ASS"));
            let ass = AssFile::from_scenario_structure_bsp_naming(tag, shaders)?;
            write_buffered(&path, |file| {
                ass.write_version(file, version)?;
                Ok(())
            })?;
            vec![path]
        }
    };
    Ok(with_notes(
        format!("Extracted BSP geometry {}", display_paths(&written)),
        &notes,
    ))
}

/// Extract per-BSP scenario geometry — one ASS (Halo 2 / Halo 3) or render +
/// collision JMS (Halo CE) per structure BSP — under
/// `<output>/<stem>/structure/`, in-process via `blam_tags::extract`.
pub(in crate::app) fn extract_scenario_geometry(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
    target: Game,
) -> anyhow::Result<String> {
    let tag = read_entry(source, entry)?;
    let resolver = SourceResolver { shaders: kit_shader_collections(source), ..SourceResolver::new(source) };
    let stem = tag_file_stem(entry);
    let summary =
        blam_tags::extract::geometry::scenario_geometry_to_dir(&tag, &resolver, output, &stem)?;
    let mut message = format!(
        "Extracted {} geometry file(s) from {} into {}",
        summary.emitted.len(),
        entry.display_path,
        output.display(),
    );
    message.push_str(&listed_summary("warning(s)", &summary.warnings));
    if target != Game::of(&tag) {
        message.push_str(" — level geometry is written in this game's own form");
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use crate::core::format::TagNameIndexExt as _;
    use super::*;
    use blam_tags::JmsFile;
    use blam_tags::game::Game;
    use crate::app::browser::supports_tag_extract_menu;
    use crate::app::export::{extract_animations_for_entry, extract_geometry_for_entry};
    use crate::core::document::apply::{add_block_element, apply_field_edit};
    use crate::core::game::GameId;

    /// A loose kit's export names a shader only a named collection reaches
    /// `<collection> <name>`, which is what tool re-imports to that shader;
    /// a source without a tags folder names it by itself.
    #[test]
    fn a_loose_kits_bsp_export_names_shaders_through_its_collections() {
        use blam_tags::extract::TagResolver as _;
        use blam_tags::shader_collections::ShaderTag;
        let tags = std::env::temp_dir().join(format!("baboon-kit-shader-collections-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tags);
        for file in ["levels/shared/shaders/rock.shader", "levels/solo/jungle/shaders/moss.shader"] {
            let path = tags.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        std::fs::write(
            tags.join("levels/shader_collections.txt"),
            "*\tlevels\\shared\\shaders\njun\tlevels\\solo\\jungle\n",
        )
        .unwrap();
        let source = TagSource::LooseFolder {
            root: tags.clone(),
            game: Some(GameId::Halo3),
            definitions_root: crate::core::game_cache::bundled_definitions_root().to_path_buf(),
        };
        let resolver = SourceResolver { shaders: kit_shader_collections(&source), ..SourceResolver::new(&source) };
        let rmsh = u32::from_be_bytes(*b"rmsh");
        let name = |path: &str| resolver.shaders().ass_name(&ShaderTag { group_tag: rmsh, path: path.to_owned() });
        assert_eq!(name(r"levels\solo\jungle\shaders\moss"), "jun moss");
        assert_eq!(name(r"levels\shared\shaders\rock"), "rock");
        let bare = SourceResolver::new(&source);
        assert_eq!(bare.shaders().ass_name(&ShaderTag { group_tag: rmsh, path: r"levels\solo\jungle\shaders\moss".into() }), "moss");
        let _ = std::fs::remove_dir_all(&tags);
    }
    use crate::core::source::{TagEntry, TagEntryLocation, TagSource};
    use crate::core::tag_key::file_entry_key;
    use std::path::{Path, PathBuf};

    #[test]
    fn a_part_that_fails_to_build_is_skipped_rather_than_ending_the_extraction() {
        let (mut emitted, mut skipped) = (Vec::new(), Vec::new());
        record_part("render", Ok("render a.jms".to_owned()), &mut emitted, &mut skipped);
        record_part("collision", Err(anyhow::anyhow!("bad hull")), &mut emitted, &mut skipped);
        assert_eq!(emitted, ["render a.jms"]);
        assert_eq!(skipped, ["collision: bad hull"]);
    }

    #[test]
    fn a_buffered_write_reaches_the_file_before_it_returns() {
        let dir = std::env::temp_dir().join(format!("baboon-write-buffered-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.jms");
        write_buffered(&path, |file| {
            std::io::Write::write_all(file, b"content")?;
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"content");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A Halo CE or Halo 2 structure BSP extracts in its own game's form. The
    /// single-BSP export read every BSP with the Halo 3 reader, so it failed on
    /// both, while the same BSPs exported fine through their scenario.
    #[test]
    fn a_classic_structure_bsp_extracts_in_its_own_form() {
        use blam_tags::tag_files::tag_files_dx9::ClassicEngine;
        let output = crate::core::test_kits::unique_temp_dir("classic-bsp");
        let bsp = |definition: &str, engine| {
            TagFile::new_classic(crate::core::test_kits::definitions().join(definition), engine).unwrap()
        };

        let ce = bsp("haloce_mcc/scenario_structure_bsp.json", ClassicEngine::HaloCe);
        let message = extract_bsp_geometry(&ce, "level", &output.join("ce"), Game::Halo1, &blam_tags::shader_collections::NoShaders)
            .unwrap_or_else(|error| panic!("Halo CE: {error:#}"));
        assert!(output.join("ce/level.render.jms").is_file(), "{message}");
        assert!(output.join("ce/level.collision.jms").is_file(), "{message}");

        let h2 = bsp("halo2_mcc/scenario_structure_bsp.json", ClassicEngine::Halo2V4);
        let message = extract_bsp_geometry(&h2, "level", &output.join("h2"), Game::Halo2, &blam_tags::shader_collections::NoShaders)
            .unwrap_or_else(|error| panic!("Halo 2: {error:#}"));
        assert!(output.join("h2/level.ASS").is_file(), "{message}");
        let _ = std::fs::remove_dir_all(&output);
    }

    fn add(tag: &mut TagFile, path: &str) {
        add_block_element(tag, path).unwrap_or_else(|error| panic!("add {path}: {error}"));
    }

    fn set(tag: &mut TagFile, path: &str, value: &str) {
        apply_field_edit(tag, path, value)
            .unwrap_or_else(|error| panic!("set {path} to {value:?}: {error}"));
    }

    /// A CE collision tag with one node, `bip01 pelvis`, holding one
    /// triangle in the `base` permutation of region `body`.
    fn single_triangle_ce_collision() -> TagFile {
        let mut tag = TagFile::new(test_definition_path(
            "haloce_mcc/model_collision_geometry.json",
        ))
        .expect("load CE collision definition");

        add(&mut tag, "materials");
        set(&mut tag, "materials[0]/name", "cyborg armor");
        add(&mut tag, "regions");
        set(&mut tag, "regions[0]/name", "body");
        add(&mut tag, "regions[0]/permutations");
        set(&mut tag, "regions[0]/permutations[0]/name", "base");
        add(&mut tag, "nodes");
        set(&mut tag, "nodes[0]/name", "bip01 pelvis");
        set(&mut tag, "nodes[0]/region", "0");
        add(&mut tag, "nodes[0]/bsps");
        add(&mut tag, "nodes[0]/bsps[0]/surfaces");
        set(&mut tag, "nodes[0]/bsps[0]/surfaces[0]/first edge", "0");
        set(&mut tag, "nodes[0]/bsps[0]/surfaces[0]/material", "0");
        for edge in 0..3 {
            add(&mut tag, "nodes[0]/bsps[0]/edges");
            set(
                &mut tag,
                &format!("nodes[0]/bsps[0]/edges[{edge}]/start vertex"),
                &edge.to_string(),
            );
            set(
                &mut tag,
                &format!("nodes[0]/bsps[0]/edges[{edge}]/end vertex"),
                &((edge + 1) % 3).to_string(),
            );
            set(
                &mut tag,
                &format!("nodes[0]/bsps[0]/edges[{edge}]/forward edge"),
                &((edge + 1) % 3).to_string(),
            );
            set(
                &mut tag,
                &format!("nodes[0]/bsps[0]/edges[{edge}]/left surface"),
                "0",
            );
        }
        for (index, point) in ["0, 0, 0", "1, 0, 0", "0, 1, 0"].into_iter().enumerate() {
            add(&mut tag, "nodes[0]/bsps[0]/vertices");
            set(
                &mut tag,
                &format!("nodes[0]/bsps[0]/vertices[{index}]/point"),
                point,
            );
        }
        tag
    }

    /// CE's collision hierarchy is node -> BSP index, with the node selecting
    /// a region and the BSP index selecting one of that region's permutations.
    /// The old generic export instead wrote the node name into the material
    /// label, which made Model Setup show `pelvis` / `bip01` and left the
    /// node-local hull at the origin. Exercise the complete synthetic tag path.
    #[test]
    fn halo1_collision_uses_region_permutation_names_and_gbxmodel_pose() {
        let tag = single_triangle_ce_collision();
        let skeleton = vec![blam_tags::JmsNode {
            name: "bip01 pelvis".to_owned(),
            parent: -1,
            rotation: blam_tags::math::RealQuaternion::IDENTITY,
            translation: blam_tags::math::RealPoint3d {
                x: 250.0,
                y: 0.0,
                z: 0.0,
            },
        }];
        let jms = halo1_collision_jms(&tag, Some(&skeleton)).expect("build CE collision JMS");

        assert_eq!(jms.regions, ["body"]);
        assert_eq!(jms.materials.len(), 1);
        assert_eq!(jms.materials[0].material_name, "base body");
        assert_eq!(jms.triangles.len(), 1);
        assert_eq!(jms.triangles[0].region, 0);
        assert_eq!(jms.vertices[0].position.x, 250.0);
        assert_eq!(jms.vertices[0].node_sets, [(0, 1.0)]);
        assert_eq!(jms.nodes[0].translation.x, 250.0);
    }

    /// The JMS lists the collision tag's nodes, so a vertex weight must index
    /// that list even when the gbxmodel puts the same node elsewhere.
    #[test]
    fn a_collision_vertex_is_weighted_to_its_collision_node_when_the_skeleton_orders_nodes_differently() {
        let tag = single_triangle_ce_collision();
        let node = |name: &str, x: f32| blam_tags::JmsNode {
            name: name.to_owned(),
            parent: -1,
            rotation: blam_tags::math::RealQuaternion::IDENTITY,
            translation: blam_tags::math::RealPoint3d { x, y: 0.0, z: 0.0 },
        };
        let skeleton = vec![node("bip01", 0.0), node("bip01 pelvis", 250.0)];
        let jms = halo1_collision_jms(&tag, Some(&skeleton)).expect("build CE collision JMS");

        assert_eq!(jms.nodes.len(), 1);
        assert_eq!(jms.nodes[0].name, "bip01 pelvis");
        assert_eq!(jms.nodes[0].translation.x, 250.0);
        assert_eq!(jms.vertices[0].position.x, 250.0);
        for vertex in &jms.vertices {
            assert_eq!(vertex.node_sets, [(0, 1.0)]);
        }
    }

    #[test]
    fn preview_skeleton_uses_canonical_render_model_pose() {
        let mut model = RenderModel::default();
        // This is the corrected rotation produced by the CE gbxmodel reader;
        // the raw tag stores the conjugate (-i, -j, -k, w).
        model.nodes.push(blam_tags::render_model::Node {
            name: "root".to_owned(),
            parent_node: -1,
            first_child_node: -1,
            next_sibling_node: -1,
            default_translation: blam_tags::math::RealPoint3d {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
            default_rotation: blam_tags::math::RealQuaternion {
                i: 0.70710677,
                j: 0.0,
                k: 0.0,
                w: 0.70710677,
            },
            inverse_forward: Default::default(),
            inverse_left: Default::default(),
            inverse_up: Default::default(),
            inverse_position: Default::default(),
            inverse_scale: 1.0,
            distance_from_parent: 0.0,
        });

        let nodes = render_model_skeleton_nodes(&model);
        assert_eq!(nodes.len(), 1);
        assert!((nodes[0].rotation.i - 0.70710677).abs() < 1.0e-5);
        assert!((nodes[0].rotation.w - 0.70710677).abs() < 1.0e-5);
        assert_eq!(nodes[0].translation.x, 100.0);
        assert_eq!(nodes[0].translation.y, 200.0);
        assert_eq!(nodes[0].translation.z, 300.0);
    }

    #[test]
    fn a_tags_own_reference_path_drops_only_the_group_extension() {
        let root = PathBuf::from("/kits/halo3/tags");
        let source = TagSource::LooseFolder {
            root: root.clone(),
            game: Some(GameId::Halo3),
            definitions_root: PathBuf::from("/definitions"),
        };
        let loose = |relative: &str| TagEntry {
            key: relative.to_owned(),
            display_path: relative.to_owned(),
            group_tag: u32::from_be_bytes(*b"coll"),
            group_name: Some("collision_model".into()),
            location: TagEntryLocation::LooseFile(root.join(relative)),
        };

        assert_eq!(
            entry_reference_path(
                &source,
                &loose("objects/characters/flood_tank/flood_tank.collision_model")
            )
            .as_deref(),
            Some("objects\\characters\\flood_tank\\flood_tank")
        );
        // Authoring names may contain a literal dot. The group extension is a
        // known suffix, so it comes off without taking the dotted name with it.
        assert_eq!(
            entry_reference_path(&source, &loose("objects/gear/crate_1.5.collision_model"))
                .as_deref(),
            Some("objects\\gear\\crate_1.5")
        );
        // A monolithic cache stores the reference name itself — no derivation.
        let cached = TagEntry {
            key: "cache:coll:x".to_owned(),
            display_path: "objects/gear/crate_1.collision_model".to_owned(),
            group_tag: u32::from_be_bytes(*b"coll"),
            group_name: Some("collision_model".into()),
            location: TagEntryLocation::Monolithic {
                name: "objects\\gear\\crate_1.5".to_owned(),
                group_tag: u32::from_be_bytes(*b"coll"),
            },
        };
        assert_eq!(
            entry_reference_path(&source, &cached).as_deref(),
            Some("objects\\gear\\crate_1.5")
        );
    }

    /// A `collision_model` / `physics_model` extracted on its own used to come
    /// out collapsed — every bone at the origin and every hull and shape stacked
    /// there with it — because nothing supplied the rest pose those tags do not
    /// store. Guards that the owning `.model` is now found from the tag's own
    /// path and its skeleton composed in.
    ///
    /// Ignored by default — it needs a loose Halo 3 tag tree.
    ///
    /// Run with:
    ///   BLAM_TEST_H3EK=~/Halo/halo3_mcc/tags \
    ///     cargo test standalone_collision -- --ignored --nocapture
    #[test]
    #[ignore = "requires a loose Halo 3 tag tree; set BLAM_TEST_H3EK"]
    fn standalone_collision_and_physics_export_is_posed_by_the_owning_model() {
        let root = crate::core::test_kits::h3ek_tags();
        if !root.is_dir() {
            eprintln!("skipping: set BLAM_TEST_H3EK to a Halo 3 kit's tags folder");
            return;
        }
        let source = TagSource::LooseFolder {
            root: root.clone(),
            game: Some(GameId::Halo3),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        };
        // A rigged character: its collision hulls and physics shapes are stored
        // per-bone, so an unposed export piles all of them on the origin.
        let stem = "objects/characters/flood_tank/flood_tank";
        let cases = [("collision_model", *b"coll"), ("physics_model", *b"phmo")];
        for (extension, group_tag) in cases {
            let path = root.join(format!("{stem}.{extension}"));
            assert!(path.is_file(), "{} is not in this tag tree", path.display());
            let entry = TagEntry {
                key: file_entry_key(&path),
                display_path: format!("{stem}.{extension}"),
                group_tag: u32::from_be_bytes(group_tag),
                group_name: Some(crate::core::source::intern_group_name(extension)),
                location: TagEntryLocation::LooseFile(path),
            };

            let skeleton = owning_model_skeleton(&source, &entry)
                .unwrap_or_else(|| panic!("{extension}: no owning model resolved"));
            let posed = skeleton
                .nodes()
                .iter()
                .filter(|node| {
                    node.translation.x != 0.0
                        || node.translation.y != 0.0
                        || node.translation.z != 0.0
                })
                .count();
            assert!(
                posed > 1,
                "{extension}: the owning model's skeleton is itself unposed \
                 ({posed}/{} bones off the origin)",
                skeleton.nodes().len()
            );

            let tag = read_entry(&source, &entry).expect("read tag");
            let unposed = match extension {
                "collision_model" => collision_jms_for_game(&tag, None),
                _ => physics_jms_for_game(&tag, None),
            }
            .expect("build unposed jms");
            let jms = match extension {
                "collision_model" => collision_jms_for_game(&tag, Some(skeleton.nodes())),
                _ => physics_jms_for_game(&tag, Some(skeleton.nodes())),
            }
            .expect("build posed jms");

            // The armature the file emits, not just the skeleton handed in.
            let off_origin = jms
                .nodes
                .iter()
                .filter(|node| {
                    node.translation.x != 0.0
                        || node.translation.y != 0.0
                        || node.translation.z != 0.0
                })
                .count();
            assert!(
                off_origin > 1,
                "{extension}: {off_origin}/{} emitted bones are off the origin — \
                 the skeleton was not overlaid",
                jms.nodes.len()
            );
            assert_eq!(
                unposed
                    .nodes
                    .iter()
                    .filter(|node| node.translation.x != 0.0)
                    .count(),
                0,
                "{extension}: the no-skeleton control is supposed to be collapsed; \
                 if it is not, this test proves nothing"
            );
            // The armature also has to be a hierarchy, not a flat pile of roots
            // — a collision node spells its parent link `parent node`.
            assert!(
                jms.nodes.iter().filter(|node| node.parent >= 0).count() > 1,
                "{extension}: the emitted armature has no bone hierarchy"
            );

            // Collision vertices are absolute, so composing the skeleton in has
            // to move them; physics shapes stay node-local and are placed by the
            // bone at import time, so only the armature changes there.
            if extension == "collision_model" {
                assert_ne!(
                    unposed.vertices.len(),
                    0,
                    "collision_model exported no geometry"
                );
                let moved = jms
                    .vertices
                    .iter()
                    .zip(unposed.vertices.iter())
                    .filter(|(a, b)| a.position.x != b.position.x || a.position.z != b.position.z)
                    .count();
                assert!(
                    moved > jms.vertices.len() / 2,
                    "only {moved}/{} collision vertices moved when the skeleton was applied",
                    jms.vertices.len()
                );
            }

            // And the same through the entry point the browser's Extract
            // Geometry menu actually calls.
            let out = crate::core::test_kits::unique_temp_path("standalone-geometry-test");
            let message = extract_geometry_for_entry(&source, &entry, &out, Game::Halo3)
                .expect("extract geometry");
            println!("{message}");
            assert!(
                !message.contains("no owning model"),
                "{extension}: the export path did not resolve a skeleton — {message}"
            );
        }
    }

    #[test]
    fn a_campaign_evolved_graph_with_a_full_rest_pose_still_exports_through_its_model() {
        assert!(animation_graph_wants_its_owner(Some(GameId::CampaignEvolved), true));
        assert!(animation_graph_wants_its_owner(Some(GameId::CampaignEvolved), false));
        // Other games keep exporting a complete graph on its own.
        assert!(!animation_graph_wants_its_owner(Some(GameId::HaloReach), true));
        assert!(animation_graph_wants_its_owner(Some(GameId::HaloReach), false));
        assert!(!animation_graph_wants_its_owner(None, true));
    }

    /// A `model_animation_graph` that stores no `additional node data` has no
    /// rest pose reachable from the graph alone, so extracting it on its own
    /// wrote every bone at identity. Guards that the owning `.model` is now
    /// found from the graph's own path and its render_model used instead.
    ///
    /// Ignored by default — it needs a loose Halo Reach tag tree.
    ///
    /// Run with:
    ///   BLAM_TEST_HREK=~/Halo/haloreach_mcc/tags \
    ///     cargo test animation_graph_without -- --ignored --nocapture
    #[test]
    #[ignore = "requires a loose Halo Reach tag tree; set BLAM_TEST_HREK"]
    fn animation_graph_without_its_own_rest_pose_borrows_the_owning_models() {
        let root = crate::core::test_kits::hrek_tags();
        if !root.is_dir() {
            eprintln!("skipping: set BLAM_TEST_HREK to a Halo Reach kit's tags folder");
            return;
        }
        let source = TagSource::LooseFolder {
            root: root.clone(),
            game: Some(GameId::HaloReach),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        };
        // The magnum's own graph: five gun bones, and not one `additional node
        // data` entry to place them with.
        let stem = "objects/weapons/pistol/magnum/magnum";
        let path = root.join(format!("{stem}.model_animation_graph"));
        assert!(path.is_file(), "{} is not in this tag tree", path.display());
        let entry = TagEntry {
            key: file_entry_key(&path),
            display_path: format!("{stem}.model_animation_graph"),
            group_tag: u32::from_be_bytes(*b"jmad"),
            group_name: Some("model_animation_graph".into()),
            location: TagEntryLocation::LooseFile(path),
        };

        let jmad = read_entry(&source, &entry).expect("read the graph");
        let skeleton = blam_tags::Skeleton::from_tag(&jmad);
        assert!(
            !animation_rest_pose_is_complete(&jmad, &skeleton),
            "this graph carries its own rest pose, so it proves nothing here"
        );

        let owner = animation_graph_owner(&source, &entry, &jmad)
            .expect("the magnum's .model should be found and should name this graph");
        let resolved = blam_tags::extract::animation::resolve_animation_inputs(
            &owner,
            &SourceResolver::new(&source),
        )
        .expect("resolve through the owning model");
        let render = resolved
            .render_model
            .as_ref()
            .expect("the owning model names a render_model");

        let object_space = blam_tags::extract::animation::additional_node_data_is_object_space(
            &blam_tags::Animation::new(&jmad).expect("read animations"),
        );
        let without =
            blam_tags::extract::animation::build_defaults(&skeleton, &jmad, None, object_space);
        let with = blam_tags::extract::animation::build_defaults(
            &skeleton,
            &jmad,
            Some(render),
            object_space,
        );

        let posed = |set: &[blam_tags::NodeTransform]| {
            set.iter()
                .filter(|t| {
                    t.translation.x != 0.0 || t.translation.y != 0.0 || t.translation.z != 0.0
                })
                .count()
        };
        assert_eq!(
            posed(&without),
            0,
            "the graph-only control is supposed to be collapsed to identity; \
             if it is not, this test proves nothing"
        );
        assert!(
            posed(&with) > 1,
            "only {}/{} bones got a rest pose from the owning model",
            posed(&with),
            with.len()
        );
    }

    /// End-to-end against a real Campaign Evolved install: mount the pak set,
    /// find a structure BSP and the scenario that references it, and run both
    /// export paths the browser's Extract menu now offers.
    ///
    /// CE is a Blam/Unreal hybrid — the Blam tag owns collision, Unreal owns
    /// rendered geometry — so a CE BSP legitimately exports collision only.
    /// What this guards is that it exports *something substantial*: before the
    /// collision fallback in blam-tags, `c10/level_a` produced a single
    /// 198-vertex object out of 775 instanced definitions.
    ///
    /// Ignored by default — it needs the shipped game.
    ///
    /// Run with:
    ///   BLAM_TEST_CE="D:/SteamLibrary/steamapps/common/Halo Campaign Evolved" \
    ///     cargo test ce_structure_bsp -- --ignored --nocapture
    #[test]
    #[ignore = "requires a Campaign Evolved install; set BLAM_TEST_CE"]
    fn ce_structure_bsp_and_scenario_export_geometry() {
        let root = crate::core::test_kits::ce_install();
        if !root.is_dir() {
            eprintln!("skipping: set BLAM_TEST_CE to the Campaign Evolved install root");
            return;
        }
        let paks = crate::core::source::find_paks_dir(&root)
            .unwrap_or_else(|| panic!("no Paks dir under {}", root.display()));

        let definitions = crate::core::bundled::locate_definitions_root();
        let names = crate::core::format::TagNameIndex::load_game(&definitions, GameId::CampaignEvolved)
            .expect("load haloce_evolved tag-name index");
        let loaded = crate::core::source::load_iostore_container_set(paks, &names, &definitions)
            .expect("mount CE container set");

        let find = |suffix: &str, group: &[u8; 4]| {
            let want = u32::from_be_bytes(*group);
            loaded
                .all_entries
                .iter()
                .chain(loaded.entries.iter())
                .find(|e| {
                    e.group_tag == want
                        && e.display_path.to_ascii_lowercase().contains(&tag_path::from_input(suffix))
                })
                .cloned()
        };

        let out = crate::core::test_kits::unique_temp_dir("ce-geometry-test");

        // Single BSP → one ASS.
        let bsp = find("c10/_generated_/level_a", b"sbsp")
            .or_else(|| find("level_a", b"sbsp"))
            .expect("no c10 level_a scenario_structure_bsp mounted");
        let msg = extract_geometry_for_entry(&loaded.source, &bsp, &out, Game::Halo3)
            .expect("export BSP");
        println!("{msg}");
        let ass = out.join(format!("{}.ASS", tag_file_stem(&bsp)));
        let len = std::fs::metadata(&ass).expect("BSP ASS written").len();
        assert!(
            len > 1_000_000,
            "{} is only {len} bytes — the collision fallback did not run (needs a \
             blam-tags with the collision-only BSP support)",
            ass.display()
        );

        // Scenario → one file per referenced BSP.
        let scnr = find("c10", b"scnr").expect("no c10 scenario mounted");
        let msg = extract_scenario_geometry(&loaded.source, &scnr, &out, Game::Halo3)
            .expect("export scenario");
        println!("{msg}");
        let structure = out.join(tag_file_stem(&scnr)).join("structure");
        let emitted: Vec<_> = std::fs::read_dir(&structure)
            .unwrap_or_else(|e| panic!("read {}: {e}", structure.display()))
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("ass"))
            })
            .collect();
        assert!(
            emitted.len() > 1,
            "scenario emitted {} file(s) into {} — expected one per structure_bsp",
            emitted.len(),
            structure.display()
        );
        for e in &emitted {
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            println!("  {} — {len} bytes", e.path().display());
            assert!(len > 0, "{} is empty", e.path().display());
        }
    }

    // Extract Geometry / Extract Animations for another game's tools.
    //
    // Each test extracts a shipped tag through the entry point the target
    // window calls and reads back what was written: the version each tool
    // accepts, and — across the Halo CE boundary — every triangle still there,
    // in one file per permutation for Halo CE or permutation-and-region material
    // lines for the later tools. Kit-gated: set `BLAM_TEST_HCEEK` /
    // `BLAM_TEST_H2EK` to the kits' `tags` folders.

    /// The tag `rel` under a kit root, or `None` (saying why) when it is absent.
    fn kit_tag(root: PathBuf, rel: &str) -> Option<PathBuf> {
        if root.join(rel).is_file() {
            Some(root)
        } else {
            eprintln!("skipping: {rel} not present under {}", root.display());
            None
        }
    }

    fn loose_source(root: &Path, game: &str) -> TagSource {
        TagSource::LooseFolder {
            root: root.to_path_buf(),
            game: GameId::from_id(game),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        }
    }

    fn entry_for(root: &Path, rel: &str, group: [u8; 4]) -> TagEntry {
        let path = root.join(rel);
        TagEntry {
            key: file_entry_key(&path),
            display_path: rel.to_owned(),
            group_tag: u32::from_be_bytes(group),
            group_name: Some(
                match &group {
                    b"mod2" => "gbxmodel",
                    b"mode" => "render_model",
                    b"vehi" => "vehicle",
                    b"hlmt" => "model",
                    b"coll" => "model_collision_geometry",
                    b"jmad" => "model_animation_graph",
                    other => panic!("no group name for {other:?}"),
                }
                .into(),
            ),
            location: TagEntryLocation::LooseFile(path),
        }
    }

    /// An empty output folder of this test's own, so parallel runs never
    /// share one.
    fn fresh_dir(name: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_dir(name)
    }

    fn files_with_extension(dir: &Path, extension: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(extension))
                {
                    found.push(path);
                }
            }
        }
        found.sort();
        found
    }

    /// A Halo CE (8200) JMS, read section by section in the order Halo CE
    /// tool.exe reads it (`sub_4372F0`): it has to come out exactly at the end.
    struct Halo1Jms {
        nodes: usize,
        /// Every region, in order; a permutation's file lists the regions it has
        /// no geometry in too.
        regions: Vec<String>,
        /// The regions its triangles use.
        used_regions: std::collections::BTreeSet<String>,
        triangles: usize,
    }

    fn read_halo1_jms(path: &Path) -> Halo1Jms {
        let text = std::fs::read_to_string(path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "8200", "{}: version", path.display());
        let mut at = 2; // version, checksum
        let count = |at: &mut usize| -> usize {
            let n = lines[*at]
                .parse()
                .unwrap_or_else(|_| panic!("{}: expected a count at line {}", path.display(), *at + 1));
            *at += 1;
            n
        };
        let nodes = count(&mut at);
        at += nodes * 5;
        let materials = count(&mut at);
        at += materials * 2;
        let markers = count(&mut at);
        at += markers * 6;
        let region_count = count(&mut at);
        let regions: Vec<String> = lines[at..at + region_count]
            .iter()
            .map(|r| r.to_string())
            .collect();
        at += region_count;
        let vertices = count(&mut at);
        at += vertices * 7;
        let triangles = count(&mut at);
        let used_regions = (0..triangles)
            .map(|t| regions[lines[at + t * 3].parse::<usize>().unwrap()].clone())
            .collect();
        at += triangles * 3;
        assert_eq!(at, lines.len(), "{}: trailing lines", path.display());
        Halo1Jms {
            used_regions,
            nodes,
            regions,
            triangles,
        }
    }

    const CE_WARTHOG: &str = "vehicles/warthog/warthog.gbxmodel";
    const H2_ELITE: &str = "objects/characters/elite/elite.render_model";

    /// Halo CE's warthog for its own tools: one 8200 file per permutation under
    /// `models/`, the layout Halo CE tool.exe imports (it names a permutation
    /// after its file). Before, every permutation went into one file and came
    /// back as one.
    #[test]
    fn halo1_geometry_for_halo1_is_one_file_per_permutation() {
        let Some(root) = kit_tag(crate::core::test_kits::hceek_tags(), CE_WARTHOG) else {
            return;
        };
        let out = fresh_dir("baboon_extract_target_ce_ce");
        let message = extract_geometry_for_entry(
            &loose_source(&root, "haloce_mcc"),
            &entry_for(&root, CE_WARTHOG, *b"mod2"),
            &out,
            Game::Halo1,
        )
        .expect("extract");
        let files = files_with_extension(&out.join("models"), "jms");
        assert!(files.len() > 1, "expected several permutations: {message}");
        for file in &files {
            let jms = read_halo1_jms(file);
            assert!(jms.nodes > 0 && jms.triangles > 0 && !jms.regions.is_empty());
        }
    }

    /// Halo CE's warthog collision for its own tools: one 8200 file per
    /// permutation under `physics/`, as Halo CE tool.exe's collision import
    /// takes a permutation from each file's name. Before, the labelled
    /// preview form went out as one merged file at the root.
    #[test]
    fn halo1_collision_for_halo1_is_one_file_per_permutation() {
        const CE_WARTHOG_COLLISION: &str = "vehicles/warthog/warthog.model_collision_geometry";
        let Some(root) = kit_tag(crate::core::test_kits::hceek_tags(), CE_WARTHOG_COLLISION) else {
            return;
        };
        let out = fresh_dir("extract-target-ce-ce-collision");
        let message = extract_geometry_for_entry(
            &loose_source(&root, "haloce_mcc"),
            &entry_for(&root, CE_WARTHOG_COLLISION, *b"coll"),
            &out,
            Game::Halo1,
        )
        .expect("extract");
        assert!(
            !out.join("warthog.collision.jms").exists(),
            "a merged collision JMS was written: {message}"
        );
        let files = files_with_extension(&out.join("physics"), "jms");
        assert!(!files.is_empty(), "no permutation files: {message}");
        for file in &files {
            let text = std::fs::read_to_string(file).unwrap();
            assert!(text.starts_with("8200"), "{}: not Halo CE's JMS", file.display());
            let jms = read_halo1_jms(file);
            assert!(jms.triangles > 0 && !jms.regions.is_empty(), "{}", file.display());
        }
    }

    /// The same warthog for Halo 2 and Halo 3's tools: one modern file at each
    /// version, every triangle of every permutation in it, with material lines
    /// naming the permutation and region each came from.
    #[test]
    fn halo1_geometry_for_later_tools_merges_permutations_into_labels() {
        let Some(root) = kit_tag(crate::core::test_kits::hceek_tags(), CE_WARTHOG) else {
            return;
        };
        let source = loose_source(&root, "haloce_mcc");
        let entry = entry_for(&root, CE_WARTHOG, *b"mod2");
        let halo1 = fresh_dir("baboon_extract_target_ce_ce_count");
        extract_geometry_for_entry(&source, &entry, &halo1, Game::Halo1).expect("extract for CE");
        let per_permutation: Vec<(String, Halo1Jms)> =
            files_with_extension(&halo1.join("models"), "jms")
                .iter()
                .map(|f| {
                    (
                        f.file_stem().unwrap().to_string_lossy().into_owned(),
                        read_halo1_jms(f),
                    )
                })
                .collect();
        let triangles: usize = per_permutation.iter().map(|(_, j)| j.triangles).sum();

        for (target, version) in [(Game::Halo2, 8210), (Game::Halo3, 8213)] {
            let out = fresh_dir(&format!("baboon_extract_target_ce_{version}"));
            extract_geometry_for_entry(&source, &entry, &out, target).expect("extract");
            let path = out.join("warthog.render.jms");
            let (jms, read_version) =
                JmsFile::parse(&std::fs::read_to_string(&path).unwrap()).expect("parse");
            assert_eq!(read_version, version);
            assert_eq!(jms.triangles.len(), triangles, "triangles lost merging");
            for (permutation, file) in &per_permutation {
                for region in &file.used_regions {
                    let region = region.split_whitespace().collect::<Vec<_>>().join("_");
                    assert!(
                        jms.materials.iter().any(|m| {
                            let label = blam_tags::jms_split::MaterialLabel::parse(&m.material_name);
                            label.permutation == *permutation && label.region == region
                        }),
                        "no material line for {permutation} {region}"
                    );
                }
            }
        }
    }

    /// Halo 2's elite for Halo CE's tools: split by the permutation in each
    /// material line into 8200 files, with no triangle lost and none duplicated.
    #[test]
    fn later_geometry_for_halo1_splits_by_permutation() {
        let Some(root) = kit_tag(crate::core::test_kits::h2ek_tags(), H2_ELITE) else {
            return;
        };
        let source = loose_source(&root, "halo2_mcc");
        let entry = entry_for(&root, H2_ELITE, *b"mode");
        let own = fresh_dir("baboon_extract_target_h2_h2");
        extract_geometry_for_entry(&source, &entry, &own, Game::Halo2).expect("extract for H2");
        let (modern, version) =
            JmsFile::parse(&std::fs::read_to_string(own.join("elite.render.jms")).unwrap())
                .expect("parse");
        assert_eq!(version, 8210);
        let permutations: std::collections::BTreeSet<String> = modern
            .materials
            .iter()
            .map(|m| {
                blam_tags::jms_split::MaterialLabel::parse(&m.material_name)
                    .permutation
                    .to_ascii_lowercase()
            })
            .collect();

        let out = fresh_dir("baboon_extract_target_h2_ce");
        let message = extract_geometry_for_entry(&source, &entry, &out, Game::Halo1).expect("extract");
        let files = files_with_extension(&out.join("models"), "jms");
        let written: std::collections::BTreeSet<String> = files
            .iter()
            .map(|f| {
                f.file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .to_ascii_lowercase()
            })
            .collect();
        assert_eq!(written, permutations, "{message}");
        let triangles: usize = files.iter().map(|f| read_halo1_jms(f).triangles).sum();
        assert_eq!(triangles, modern.triangles.len());
    }

    /// The first Halo 3 `.model` under `root`'s `objects` whose render model
    /// has instance placements (the kind the Halo 3 family exports as a
    /// render ASS), as a tags-relative path.
    fn first_model_preferring_ass(root: &Path) -> Option<String> {
        files_with_extension(&root.join("objects"), "model")
            .into_iter()
            .find_map(|path| {
                let model = crate::core::source::read_tag_at_path(
                    &path,
                    Some(GameId::Halo3),
                    None,
                    u32::from_be_bytes(*b"hlmt"),
                )
                .ok()?;
                let render = blam_tags::paths::tag_ref_path(&model.root(), "render model")?;
                let render_path = root.join(format!("{}.render_model", render.replace('\\', "/")));
                let render = crate::core::source::read_tag_at_path(
                    &render_path,
                    Some(GameId::Halo3),
                    None,
                    u32::from_be_bytes(*b"mode"),
                )
                .ok()?;
                render_model_prefers_ass(&render).then(|| {
                    path.strip_prefix(root)
                        .ok()
                        .map(|rel| rel.to_string_lossy().into_owned())
                })?
            })
    }

    /// Halo 2 tool.exe imports render geometry only from a JMS (an ASS only
    /// for structure), so a Halo 3 model whose render model the Halo 3 family
    /// would export as an ASS is written for Halo 2 as the JMS, with a note.
    #[test]
    fn an_instanced_render_model_for_halo_2_is_written_as_jms_not_ass() {
        let root = crate::core::test_kits::h3ek_tags();
        let Some(model_rel) = first_model_preferring_ass(&root) else {
            eprintln!(
                "skipping: no model with instance placements under {} (set BLAM_TEST_H3EK)",
                root.display()
            );
            return;
        };
        let source = loose_source(&root, "halo3_mcc");
        let entry = entry_for(&root, &model_rel, *b"hlmt");
        let out = fresh_dir("extract-h3-instanced-for-h2");
        let message =
            extract_geometry_for_entry(&source, &entry, &out, Game::Halo2).expect("extract");
        assert!(
            files_with_extension(&out, "ass").is_empty(),
            "{model_rel}: an ASS was written for Halo 2: {message}"
        );
        let jms = files_with_extension(&out.join("render"), "jms");
        assert_eq!(jms.len(), 1, "{model_rel}: {message}");
        let (_, version) =
            JmsFile::parse(&std::fs::read_to_string(&jms[0]).unwrap()).expect("parse");
        assert_eq!(version, 8210);
        assert!(message.contains("only as JMS"), "{model_rel}: {message}");
    }

    /// Animations take the target's JMA version: 16392 for Halo CE, 16394 —
    /// with the node checksum second and parent links — for Halo 2 on, whatever
    /// game the graph came from.
    #[test]
    fn animations_take_the_target_jma_version() {
        // Through the object tag: this graph has no nodes of its own and takes
        // them from the vehicle's gbxmodel.
        let ce = "vehicles/warthog/warthog.vehicle";
        let h2 = "objects/characters/elite/elite.model_animation_graph";
        let cases = [
            (crate::core::test_kits::hceek_tags(), "haloce_mcc", ce, b"vehi"),
            (crate::core::test_kits::h2ek_tags(), "halo2_mcc", h2, b"jmad"),
        ];
        for (root, game, rel, group) in cases {
            let Some(root) = kit_tag(root, rel) else {
                continue;
            };
            for (target, version) in [
                (Game::Halo1, "16392"),
                (Game::Halo2, "16394"),
                (Game::Halo3, "16394"),
            ] {
                let out = fresh_dir(&format!("baboon_extract_target_anim_{game}_{version}"));
                extract_animations_for_entry(
                    &loose_source(&root, game),
                    &entry_for(&root, rel, *group),
                    &out,
                    target,
                )
                .expect("extract animations");
                let files: Vec<PathBuf> = ["jmm", "jma", "jmt", "jmz", "jmo", "jmox", "jmr", "jmrx", "jmw"]
                    .iter()
                    .flat_map(|ext| files_with_extension(&out, ext))
                    .collect();
                assert!(!files.is_empty(), "{game} → {target:?}: nothing written");
                for file in files {
                    let text = std::fs::read_to_string(&file).unwrap();
                    let lines: Vec<&str> = text.lines().collect();
                    assert_eq!(lines[0], version, "{}", file.display());
                    if version == "16394" {
                        // Node count is line 7; the first node's parent follows its name.
                        let nodes: usize = lines[6].parse().unwrap();
                        assert!(nodes > 0);
                        assert_eq!(lines[8], "-1", "{}: the root node's parent", file.display());
                    }
                }
            }
        }
    }

    /// A replacement that carries `object-space parent nodes` extracts as
    /// `.JMRX`, the only extension tool rebuilds that block from; one without
    /// stays `.JMR`.
    #[test]
    fn replacements_with_object_space_parents_extract_as_jmrx() {
        let rel = "objects/characters/masterchief/masterchief.model_animation_graph";
        let Some(root) = kit_tag(crate::core::test_kits::h3ek_tags(), rel) else {
            return;
        };
        let out = fresh_dir("baboon_extract_jmrx");
        extract_animations_for_entry(
            &loose_source(&root, "halo3_mcc"),
            &entry_for(&root, rel, *b"jmad"),
            &out,
            Game::Halo3,
        )
        .expect("extract animations");
        let names = |ext| -> Vec<String> {
            files_with_extension(&out, ext)
                .iter()
                .map(|file| file.file_stem().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        let (jmrx, jmr) = (names("jmrx"), names("jmr"));
        assert!(
            jmrx.iter().any(|name| name == "combat pistol ne reload_1"),
            "the pistol reload has object-space parents: {jmrx:?}"
        );
        assert!(!jmr.is_empty(), "a replacement without them stays JMR");
    }

    // Right-click → Extract → particle geometry actually extracts.
    //
    // This wiring has two halves that are edited in different files and can
    // drift apart silently: the browser's `supports_*` gate decides whether
    // the menu item is drawn, and `extract_geometry_for_entry`'s match arm
    // decides whether the action does anything. Either one alone looks
    // finished — a gate with no arm shows a menu entry that errors, an arm
    // with no gate is unreachable.
    //
    // The gate half lives with the other groups in
    // `browser::filter`'s `tag_extract_menu_covers_every_group_with_an_asset_extractor`.
    // What is asserted here is the action half, each test opening by
    // re-checking its own gate so the pair stays visible in one place.
    //
    // Skips, saying so, when the tag set is absent: set `BLAM_TEST_HREK` and
    // `BLAM_TEST_H2EK` (see `crate::core::test_kits`).

    fn particle_model_entry(root: &Path, rel: &str, group: [u8; 4]) -> TagEntry {
        let path = root.join(rel);
        TagEntry {
            key: file_entry_key(&path),
            display_path: rel.to_owned(),
            group_tag: u32::from_be_bytes(group),
            group_name: Some("particle_model".into()),
            location: TagEntryLocation::LooseFile(path),
        }
    }

    /// The gen3 action writes the manifest plus one JMS per object, at the
    /// paths the manifest names.
    #[test]
    fn extracting_a_gen3_particle_model_writes_a_resolvable_jmi() {
        assert!(
            supports_tag_extract_menu(&crate::app::browser::unnamed_entry_of(*b"pmdf"), None),
            "the menu item that reaches this action is not drawn",
        );
        let rel = "fx/particles/models/debris/generic_shards/generic_shards.particle_model";
        let Some(root) = kit_tag(crate::core::test_kits::hrek_tags(), rel) else {
            return;
        };
        let out = crate::core::test_kits::unique_temp_dir("pm-extract-gen3");

        let summary = extract_geometry_for_entry(
            &loose_source(&root, "haloreach_mcc"),
            &particle_model_entry(&root, rel, *b"pmdf"),
            &out,
            blam_tags::game::Game::Halo3,
        )
        .expect("extract particle geometry");
        assert!(
            summary.contains("8 objects"),
            "unexpected summary: {summary}"
        );

        // The manifest must sit where `import particle model` expects, and
        // every line it names must resolve to a real JMS beside it. A
        // dangling line is a silent import failure, not a warning.
        let jmi = out.join("generic_shards").join("generic_shards.jmi");
        assert!(jmi.is_file(), "no manifest at {}", jmi.display());
        let text = std::fs::read_to_string(&jmi).expect("read manifest");
        assert!(text.contains("\r\n"), "manifest must use CRLF");
        let objects: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with(';'))
            .skip(2)
            .collect();
        assert_eq!(objects.len(), 8, "manifest lists {} objects", objects.len());
        for name in objects {
            let jms = jmi
                .parent()
                .unwrap()
                .join(name)
                .join("render")
                .join(format!("{name}.JMS"));
            assert!(
                jms.is_file(),
                "manifest names `{name}` but {} is missing",
                jms.display()
            );
            let body = std::fs::read_to_string(&jms).expect("read JMS");
            assert!(
                body.contains(";### VERTICES ###"),
                "`{name}` JMS has no vertices section"
            );
        }

        // Lowercase, because tool.exe's manifest-vs-directory check is a
        // case-sensitive `strncmp(ext, ".jmi", 5)`.
        assert_eq!(jmi.extension().and_then(|e| e.to_str()), Some("jmi"));

        let _ = std::fs::remove_dir_all(&out);
    }

    /// Halo 2 goes through the same action but a different decode, and its
    /// summary must not claim the names were invented — `PRTM` stores them.
    #[test]
    fn extracting_a_halo2_particle_model_keeps_its_object_names() {
        assert!(
            supports_tag_extract_menu(&crate::app::browser::unnamed_entry_of(*b"PRTM"), None),
            "the menu item that reaches this action is not drawn",
        );
        let rel = "effects/particle_models/urban_debris/urban_debris.particle_model";
        let Some(root) = kit_tag(crate::core::test_kits::h2ek_tags(), rel) else {
            return;
        };
        let out = crate::core::test_kits::unique_temp_dir("pm-extract-h2");

        let summary = extract_geometry_for_entry(
            &loose_source(&root, "halo2_mcc"),
            &particle_model_entry(&root, rel, *b"PRTM"),
            &out,
            blam_tags::game::Game::Halo2,
        )
        .expect("extract particle geometry");
        assert!(
            summary.contains("10 objects"),
            "unexpected summary: {summary}"
        );
        assert!(
            !summary.contains("numbered from the tag name"),
            "Halo 2 stores its object names — the summary must not say otherwise: {summary}",
        );

        assert!(
            out.join("urban_debris")
                .join("can_1")
                .join("render")
                .join("can_1.JMS")
                .is_file(),
            "shipped object name `can_1` did not reach the output tree",
        );

        let _ = std::fs::remove_dir_all(&out);
    }
}

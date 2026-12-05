//! Chimp package decoding and rebuilding, with no UI.
//! It owns reading packages into exports, previews, type indexes and JSON text; drawing and saving belong elsewhere.

use super::*;
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChimpMeshKind {
    Skeletal,
    Static,
}

pub(in crate::app) struct ChimpTypeIndex {
    pub(super) package_types: Vec<Option<String>>,
    pub(super) type_counts: BTreeMap<String, usize>,
    pub(super) failures: usize,
}

pub(super) struct ChimpTexturePreview {
    pub(super) export_index: usize,
    pub(super) preview: BitmapPreviewState,
    /// Every layer and mip the package stores, kept in its cooked pixel format.
    /// The viewer expands one of these at a time; export writes them untouched.
    pub(super) surfaces: Result<Texture2dSurfaces, String>,
}

pub(super) struct ChimpExport {
    pub(super) object: String,
    pub(super) class: Option<String>,
    pub(super) decoded: Result<Export, String>,
}

pub(super) fn load_chimp_document(world: &World, package: &str) -> Result<ChimpDocument, String> {
    let record = world
        .package(package)
        .ok_or_else(|| format!("{package} is not mounted"))?;
    let provider = record
        .active_provider()
        .cloned()
        .ok_or_else(|| format!("{package} has no active provider"))?;
    let bytes = world
        .read_provider(&provider)
        .map_err(|error| error.to_string())?;
    decode_chimp_document(world, provider, bytes)
}

/// One package, decoded as far as its exports and no further.
///
/// This is all a reader needs, and it is a small fraction of what loading a
/// *document* costs: [`decode_chimp_document`] goes on to decode previews and
/// render the editor's text panes, which for a World Partition cell is 329ms of
/// work against the 1ms the exports themselves take. Reading a level is 2,334
/// cells, so the difference is a quarter of an hour against seconds.
pub(super) struct ChimpPackage {
    pub(super) provider: PackageProvider,
    pub(super) bytes: Vec<u8>,
    pub(super) header: FZenPackageHeader,
    pub(super) exports: Vec<ChimpExport>,
}

/// Read and decode a package's exports, skipping everything the editor's
/// document pane needs and a reader does not.
pub(super) fn load_chimp_package(world: &World, package: &str) -> Result<ChimpPackage, String> {
    let record = world
        .package(package)
        .ok_or_else(|| format!("{package} is not mounted"))?;
    let provider = record
        .active_provider()
        .cloned()
        .ok_or_else(|| format!("{package} has no active provider"))?;
    let bytes = world
        .read_provider(&provider)
        .map_err(|error| error.to_string())?;
    let (header, _, exports) = decode_chimp_exports(world, &provider, &bytes)?;
    Ok(ChimpPackage {
        provider,
        bytes,
        header,
        exports,
    })
}

/// A package's Texture2D exports, decoded to surfaces, and nothing else.
///
/// What a texture export needs. A full document also decodes any mesh — a
/// Nanite decode for a static mesh — and renders both text panes, all of which
/// an export throws away.
pub(super) fn load_chimp_texture_previews(
    world: &World,
    package: &str,
) -> Result<Vec<ChimpTexturePreview>, String> {
    let record = world
        .package(package)
        .ok_or_else(|| format!("{package} is not mounted"))?;
    let provider = record
        .active_provider()
        .cloned()
        .ok_or_else(|| format!("{package} has no active provider"))?;
    let bytes = world
        .read_provider(&provider)
        .map_err(|error| error.to_string())?;
    let (header, payloads, exports) = decode_chimp_exports(world, &provider, &bytes)?;
    Ok(chimp_texture_previews_for(
        world, &provider, &bytes, &header, &payloads, &exports,
    ))
}

/// Decode a package's Texture2D exports, given its decoded front half.
fn chimp_texture_previews_for(
    world: &World,
    provider: &PackageProvider,
    bytes: &[u8],
    header: &FZenPackageHeader,
    payloads: &[Vec<u8>],
    exports: &[ChimpExport],
) -> Vec<ChimpTexturePreview> {
    if !exports
        .iter()
        .any(|export| export.class.as_deref() == Some("Texture2D"))
    {
        return Vec::new();
    }
    let names = header.name_map.names();
    let resolver = world.resolver(header, bytes, names);
    let bulk: Vec<(i64, i64)> = header
        .bulk_data
        .iter()
        .map(|entry| (entry.serial_offset, entry.serial_size))
        .collect();
    decode_chimp_texture_previews(
        world, provider, header, payloads, names, &resolver, &bulk, exports,
    )
}

/// Which kind of mesh a package holds, if any, by its exports' classes.
pub(super) fn chimp_mesh_kind(exports: &[ChimpExport]) -> Option<ChimpMeshKind> {
    let has = |class: &str| {
        exports
            .iter()
            .any(|export| export.class.as_deref() == Some(class))
    };
    if has("SkeletalMesh") {
        Some(ChimpMeshKind::Skeletal)
    } else if has("StaticMesh") {
        Some(ChimpMeshKind::Static)
    } else {
        None
    }
}

/// A package's header, export payloads and exports.
pub(super) type DecodedPackage = (FZenPackageHeader, Vec<Vec<u8>>, Vec<ChimpExport>);

/// The shared front half of loading a package: header, payloads, exports.
pub(super) fn decode_chimp_exports(
    world: &World,
    provider: &PackageProvider,
    bytes: &[u8],
) -> Result<DecodedPackage, String> {
    let header = FZenPackageHeader::deserialize(
        &mut Cursor::new(&bytes),
        None,
        CE_TOC_VERSION,
        CE_HEADER_VERSION,
        None,
    )
    .map_err(|error| format!("Could not parse {}: {error:#}", provider.entry_path))?;
    let payloads = read_payloads(&header, bytes)
        .map_err(|error| format!("Could not split {}: {error:#}", provider.entry_path))?;
    let names = header.name_map.names();
    let resolver = world.resolver(&header, bytes, names);
    let bulk: Vec<(i64, i64)> = header
        .bulk_data
        .iter()
        .map(|entry| (entry.serial_offset, entry.serial_size))
        .collect();
    let context = ExportContext {
        bulk_data: &bulk,
        resolver: Some(&resolver),
    };
    let exports: Vec<ChimpExport> = header
        .export_map
        .iter()
        .zip(&payloads)
        .map(|(entry, payload)| {
            let object = header.name_map.get(entry.object_name).to_string();
            let class = world.class_key(&header, entry.class_index);
            let decoded = class
                .as_deref()
                .ok_or_else(|| "class could not be resolved".to_owned())
                .and_then(|class| {
                    read_export_in(
                        payload,
                        names,
                        world.usmap(),
                        class,
                        entry.object_flags,
                        &context,
                    )
                    .map_err(|error| error.to_string())
                });
            ChimpExport {
                object,
                class,
                decoded,
            }
        })
        .collect();
    drop(resolver);
    Ok((header, payloads, exports))
}

/// Load `package` with the pane it opens in: decoding its previews is work
/// for the job that loads it, not for the frame that shows it.
pub(super) fn load_chimp_document_with_pane(
    world: &World,
    package: &str,
) -> Result<(ChimpDocument, ChimpDocumentUi), String> {
    let document = load_chimp_document(world, package)?;
    let pane = ChimpDocumentUi::new(world, &document);
    Ok((document, pane))
}

pub(super) fn decode_chimp_document(
    world: &World,
    provider: PackageProvider,
    bytes: Vec<u8>,
) -> Result<ChimpDocument, String> {
    let (header, payloads, exports) = decode_chimp_exports(world, &provider, &bytes)?;
    let mesh_kind = chimp_mesh_kind(&exports);
    Ok(ChimpDocument {
        package: header.package_name(),
        provider,
        original: bytes,
        decoded_from: None,
        header,
        payloads,
        exports,
        mesh_kind,
        dirty: false,
        orphaned: false,
        checkpoint_due: None,
        edits: 0,
        journal: EditJournal::default(),
        edited_exports: Default::default(),
    })
}

impl ChimpDocumentUi {
    /// The pane a freshly opened `document` starts with: its previews
    /// decoded, its texts rendered, and the tab that best shows it.
    pub(super) fn new(world: &World, document: &ChimpDocument) -> Self {
        let texture_previews = chimp_texture_previews_for(
            world,
            &document.provider,
            document.decoded_bytes(),
            &document.header,
            &document.payloads,
            &document.exports,
        );
        let (_, mesh_preview, mesh_preview_state) = decode_chimp_mesh_preview(
            world,
            &document.provider,
            document.decoded_bytes(),
            &document.header,
            &document.exports,
        );
        let view = if !texture_previews.is_empty() {
            ChimpDocumentView::Texture
        } else if document.mesh_kind.is_some() {
            ChimpDocumentView::Mesh
        } else {
            ChimpDocumentView::default()
        };
        let mut ui = Self {
            texture_previews,
            mesh_preview,
            mesh_preview_state,
            selected_export: 0,
            selected_texture_export: None,
            view,
            document_text: String::new(),
            document_lines: ChimpJsonLines::default(),
            document_text_dirty: true,
            metadata_text: String::new(),
            metadata_lines: ChimpJsonLines::default(),
            metadata_text_dirty: true,
            header_usage: None,
            header_name_filter: String::new(),
            header_name_edit: None,
            header_import_edit: None,
            header_export_edit: None,
            header_identity_edit: None,
            header_error: None,
            referrers: ChimpReferrerState::Idle,
            property_draft: None,
            pending_switch: None,
        };
        refresh_chimp_document_text(document, &mut ui);
        refresh_chimp_metadata_text(document, &mut ui, world);
        ui
    }

    /// The texture export the Texture view shows: the one picked there, else
    /// the Properties selection when that is a texture, else the first
    /// texture. `None` when the package has none.
    pub(super) fn shown_texture_export(&self) -> Option<usize> {
        let is_texture = |index: usize| self.texture_previews.iter().any(|preview| preview.export_index == index);
        self.selected_texture_export
            .filter(|index| is_texture(*index))
            .or_else(|| is_texture(self.selected_export).then_some(self.selected_export))
            .or_else(|| self.texture_previews.first().map(|preview| preview.export_index))
    }
}

/// Whether an imported package is one of the mesh's materials.
///
/// Recognised by the `M_`/`MI_` prefix the game's own content uses. A mesh's
/// import list carries far more than its materials, and this is the same rule
/// the material list written into an exported mesh already relies on — so the
/// textures exported alongside a mesh belong to the materials named in it.
pub(super) fn is_chimp_material_package(path: &str) -> bool {
    let leaf = path.rsplit('/').next().unwrap_or(path);
    leaf.starts_with("MI_") || leaf.starts_with("M_")
}

/// A mesh's material names in its own slot order, which is what a section's
/// material index counts in (`Materials` on a SkeletalMesh, `StaticMaterials`
/// on a StaticMesh). Each slot's material is named by its package's leaf, or
/// by the export it names in this package; a slot with no material keeps its
/// slot name. A mesh whose slots can't be read falls back to the materials the
/// package imports, which are in package-id order rather than slot order.
pub(super) fn chimp_mesh_material_names(document: &ChimpPackage, kind: ChimpMeshKind) -> Vec<String> {
    let class = match kind {
        ChimpMeshKind::Skeletal => "SkeletalMesh",
        ChimpMeshKind::Static => "StaticMesh",
    };
    let slots = document
        .exports
        .iter()
        .find(|export| export.class.as_deref() == Some(class))
        .and_then(|export| export.decoded.as_ref().ok())
        .and_then(|decoded| match &decoded.block {
            ExportBlock::Reflected(block) => Some(blam_tags::iostore::asset::mesh_sync::material_slots_of(
                block,
                kind == ChimpMeshKind::Skeletal,
            )),
            _ => None,
        })
        .unwrap_or_default();
    if slots.is_empty() {
        return chimp_material_names(&document.header);
    }
    let imports = read_import_slots(&document.header).unwrap_or_default();
    chimp_slot_material_names(&slots, &imports, &document.exports)
}

/// The material each slot names, in slot order: an import by its package's
/// leaf, an export by its object name, and otherwise the slot's own name.
fn chimp_slot_material_names(
    slots: &[blam_tags::iostore::asset::mesh_sync::MaterialSlot],
    imports: &[ImportSlot],
    exports: &[ChimpExport],
) -> Vec<String> {
    slots
        .iter()
        .enumerate()
        .map(|(index, slot)| {
            let material = if slot.material_object < 0 {
                import_slot_of(slot.material_object)
                    .and_then(|at| imports.get(at))
                    .and_then(|import| match import {
                        ImportSlot::Package(target) => {
                            Some(target.package.rsplit('/').next().unwrap_or(&target.package).to_owned())
                        }
                        _ => None,
                    })
            } else {
                usize::try_from(slot.material_object - 1)
                    .ok()
                    .and_then(|at| exports.get(at))
                    .map(|export| export.object.clone())
            };
            material
                .or_else(|| (!slot.slot_name.is_empty()).then(|| slot.slot_name.clone()))
                .unwrap_or_else(|| format!("material_{index}"))
        })
        .collect()
}

pub(super) fn chimp_material_names(header: &FZenPackageHeader) -> Vec<String> {
    header
        .imported_package_names
        .iter()
        .filter(|path| is_chimp_material_package(path))
        .map(|path| path.rsplit('/').next().unwrap_or(path).to_owned())
        .collect()
}

fn decode_chimp_mesh_preview(
    world: &World,
    provider: &PackageProvider,
    bytes: &[u8],
    header: &FZenPackageHeader,
    exports: &[ChimpExport],
) -> (
    Option<ChimpMeshKind>,
    Option<Result<ModelPreviewData, String>>,
    ModelPreviewState,
) {
    let kind = chimp_mesh_kind(exports);
    let preview = kind.map(|kind| {
        let header_size = header.summary.header_size as usize;
        let preview = match kind {
            ChimpMeshKind::Skeletal => {
                SkeletalMesh::from_package(bytes, header.name_map.names(), header_size)
                    .map(chimp_skeletal_mesh_preview)
            }
            ChimpMeshKind::Static => {
                let bulk = read_chimp_bulk(world, provider, 0).ok();
                StaticMesh::from_package_preferring_nanite(bytes, header_size, bulk.as_deref())
                    .map(chimp_static_mesh_preview)
            }
        }
        .map_err(|error| format!("Could not decode mesh geometry: {error:#}"))?;
        Ok(model_preview::standalone_mesh_preview(
            header.package_name(),
            preview,
        ))
    });
    let mut state = ModelPreviewState::default();
    if kind.is_some() {
        state.show_backfaces = true;
        state.region_selections.insert(
            "mesh".to_owned(),
            ModelRegionSelection {
                enabled: true,
                permutation: "default".to_owned(),
            },
        );
    }
    (kind, preview, state)
}

fn chimp_skeletal_mesh_preview(mesh: SkeletalMesh) -> RenderModelPreview {
    let mut preview = chimp_mesh_preview_base(
        mesh.vertices
            .iter()
            .map(|vertex| (vertex.position, vertex.normal)),
        mesh.indices,
    );
    for section in mesh.sections {
        let index_start = section.base_index.min(preview.indices.len() as u32);
        let index_count =
            section.num_triangles.saturating_mul(3).min(preview.indices.len() as u32 - index_start);
        if index_count > 0 {
            preview.batches.push(RenderModelPreviewBatch {
                region_name: "mesh".to_owned(),
                permutation_name: "default".to_owned(),
                material_index: section.material_index,
                index_start,
                index_count,
                flat_color: None,
                layer: ModelPreviewLayer::Render,
                outline: Default::default(),
                sort_position: None,
            });
        }
    }
    if preview.batches.is_empty() && !preview.indices.is_empty() {
        preview.batches.push(RenderModelPreviewBatch {
            region_name: "mesh".to_owned(),
            permutation_name: "default".to_owned(),
            material_index: 0,
            index_start: 0,
            index_count: preview.indices.len() as u32,
            flat_color: None,
            layer: ModelPreviewLayer::Render,
            outline: Default::default(),
            sort_position: None,
        });
    }
    preview
}

fn chimp_static_mesh_preview(mesh: StaticMesh) -> RenderModelPreview {
    let mut preview = chimp_mesh_preview_base(
        mesh.vertices
            .iter()
            .map(|vertex| (vertex.position, vertex.normal)),
        mesh.indices,
    );
    if !preview.indices.is_empty() {
        preview.batches.push(RenderModelPreviewBatch {
            region_name: "mesh".to_owned(),
            permutation_name: "default".to_owned(),
            material_index: 0,
            index_start: 0,
            index_count: preview.indices.len() as u32,
            flat_color: None,
            layer: ModelPreviewLayer::Render,
            outline: Default::default(),
            sort_position: None,
        });
    }
    preview
}

fn chimp_mesh_preview_base(
    vertices: impl IntoIterator<Item = ([f32; 3], [f32; 3])>,
    indices: Vec<u32>,
) -> RenderModelPreview {
    let mut preview = RenderModelPreview {
        regions: vec![RenderModelPreviewRegion {
            name: "mesh".to_owned(),
            permutations: vec!["default".to_owned()],
        }],
        indices,
        bounds_min: [f32::INFINITY; 3],
        bounds_max: [f32::NEG_INFINITY; 3],
        ..Default::default()
    };
    for (position, normal) in vertices {
        for axis in 0..3 {
            preview.bounds_min[axis] = preview.bounds_min[axis].min(position[axis]);
            preview.bounds_max[axis] = preview.bounds_max[axis].max(position[axis]);
        }
        preview.vertices.push(RenderModelPreviewVertex {
            position,
            normal,
            // UE meshes reach the preview without a resolved tangent frame;
            // they render with the untextured path.
            ..Default::default()
        });
    }
    if preview.vertices.is_empty() {
        preview.bounds_min = [-1.0; 3];
        preview.bounds_max = [1.0; 3];
    }
    preview
}

fn decode_chimp_texture_previews(
    world: &World,
    provider: &PackageProvider,
    header: &FZenPackageHeader,
    payloads: &[Vec<u8>],
    names: &[String],
    resolver: &dyn blam_tags::iostore::object::archive::PackageResolver,
    bulk: &[(i64, i64)],
    exports: &[ChimpExport],
) -> Vec<ChimpTexturePreview> {
    exports
        .iter()
        .enumerate()
        .filter(|(_, export)| export.class.as_deref() == Some("Texture2D"))
        .map(|(export_index, export)| {
            let decoded = (|| {
                let package_entry = header
                    .export_map
                    .get(export_index)
                    .ok_or_else(|| "Texture export is missing from the package map".to_owned())?;
                let payload = payloads
                    .get(export_index)
                    .ok_or_else(|| "Texture export payload is missing".to_owned())?;
                let export = export.decoded.as_ref().map_err(Clone::clone)?;
                let context = TailContext {
                    bulk_data: bulk,
                    origin: payload.len().saturating_sub(export.tail.len()),
                    usmap: world.usmap(),
                    resolver: Some(resolver),
                    object_flags: package_entry.object_flags,
                };
                let texture = parse_texture_chain_tail(&export.tail, names, context, true)
                    .map_err(|error| error.to_string())?;
                // Each read decompresses the whole sibling chunk, and the
                // decoder asks once per mip and per virtual-texture chunk, so
                // a chunk is read once and sliced from then on.
                let mut chunks: HashMap<u16, Vec<u8>> = HashMap::new();
                decode_texture2d_surfaces(&texture, |bulk_index| {
                    let entry = usize::try_from(bulk_index)
                        .ok()
                        .and_then(|index| header.bulk_data.get(index))
                        .ok_or_else(|| {
                            anyhow::anyhow!("bulk-data index {bulk_index} names no bulk-data entry")
                        })?;
                    let cooked = entry.cooked_index as u16;
                    let chunk = match chunks.entry(cooked) {
                        std::collections::hash_map::Entry::Occupied(chunk) => chunk.into_mut(),
                        std::collections::hash_map::Entry::Vacant(slot) => {
                            slot.insert(read_chimp_bulk(world, provider, cooked)?)
                        }
                    };
                    slice_bulk_entry(chunk, entry.serial_offset, entry.serial_size)
                })
                .map_err(|error| error.to_string())
            })();
            let mut preview = BitmapPreviewState::default();
            // Start on the largest mip that a GPU texture can actually hold.
            // Mip 0 of a virtual texture is routinely wider than the driver's
            // limit, and an oversized upload renders as noise rather than
            // failing, so choosing here is the difference between a preview and
            // an apparently corrupt one.
            if let Ok(surfaces) = &decoded {
                preview.mip_index = first_displayable_mip(surfaces, 0);
            }
            preview.decoded = Some(decoded.as_ref().map_err(Clone::clone).and_then(|surfaces| {
                chimp_texture_mip_data(surfaces, preview.image_index, preview.mip_index)
            }));
            ChimpTexturePreview {
                export_index,
                preview,
                surfaces: decoded,
            }
        })
        .collect()
}

/// A package's bulk-data chunk `cooked_index`, from whichever mounted
/// container holds it: the active provider's first, then the rest in mount
/// order. A mod Chimp built holds only the package's own chunk and leaves its
/// bulk data in the base container, as the game expects; looking in the
/// active container alone lost a texture's pixels and a mesh's Nanite data
/// the moment its package was saved as a mod.
pub(super) fn read_chimp_bulk(
    world: &World,
    provider: &PackageProvider,
    cooked_index: u16,
) -> anyhow::Result<Vec<u8>> {
    let archives = world.archives();
    let others = (0..archives.len()).filter(|&index| index != provider.container);
    let mut first_error = None;
    for index in std::iter::once(provider.container).chain(others) {
        let Some(archive) = archives.get(index) else {
            continue;
        };
        let Ok(chunk) = archive.chunk_index_for(&provider.entry_path) else {
            continue;
        };
        match archive.read_bulk_for(chunk, cooked_index) {
            Ok(bytes) => return Ok(bytes),
            Err(error) => {
                first_error.get_or_insert(anyhow::Error::from(error));
            }
        }
    }
    Err(first_error
        .unwrap_or_else(|| anyhow::anyhow!("no mounted container holds bulk data for {}", provider.entry_path)))
}

/// The bytes one bulk-data entry names within its sibling chunk.
fn slice_bulk_entry(chunk: &[u8], serial_offset: i64, serial_size: i64) -> anyhow::Result<Vec<u8>> {
    let start = usize::try_from(serial_offset).map_err(|_| anyhow::anyhow!("negative bulk-data offset"))?;
    let size = usize::try_from(serial_size).map_err(|_| anyhow::anyhow!("negative bulk-data size"))?;
    chunk
        .get(start..start.saturating_add(size))
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow::anyhow!("bulk-data entry lies outside its sibling chunk"))
}

/// Largest mip index that is safe to upload as a GPU texture.
///
/// Cooked virtual textures reach 14336 px on their base mip, well past the
/// 8192-16384 limit typical hardware reports. Uploading past that limit does not
/// error — the texture is simply never defined, and the viewer shows garbage —
/// so the base mip is skipped rather than shown wrong. `max_side` of 0 means the
/// limit is not known yet, in which case a conservative cap is applied.
pub(super) fn first_displayable_mip(surfaces: &Texture2dSurfaces, max_side: usize) -> usize {
    let limit = if max_side == 0 { 8192 } else { max_side } as u32;
    surfaces
        .layers
        .first()
        .and_then(|layer| {
            layer
                .mips
                .iter()
                .position(|mip| mip.width <= limit && mip.height <= limit)
        })
        .unwrap_or(0)
}

/// Expand one layer/mip of a decoded texture into the shared bitmap viewer's
/// model. Layer and mip counts come from the surfaces, so the viewer's existing
/// steppers work without Chimp growing a second viewer.
pub(super) fn chimp_texture_mip_data(
    surfaces: &Texture2dSurfaces,
    layer_index: usize,
    mip_index: usize,
) -> Result<BitmapPreviewData, String> {
    let layer_count = surfaces.layers.len().max(1);
    let layer_index = layer_index.min(layer_count - 1);
    let layer = surfaces
        .layers
        .get(layer_index)
        .ok_or_else(|| "texture has no layers".to_owned())?;
    let mip_count = layer.mips.len().max(1);
    let mip_index = mip_index.min(mip_count - 1);
    let surface = layer
        .mips
        .get(mip_index)
        .ok_or_else(|| format!("texture layer has no mip {mip_index}"))?;
    // Not `to_rgba8`: a mixed-resolution UDIM set has no tiles at this level for
    // its lower-resolution blocks, and those regions must come from the coarser
    // level rather than show as holes.
    let rgba = surfaces
        .display_rgba8(layer_index, mip_index)
        .map_err(|error| format!("{error:#}"))?;

    let mut type_name = String::from("Texture2D");
    if surfaces.is_virtual {
        type_name.push_str(" • virtual");
    }
    if surfaces.is_udim() {
        let _ = write!(type_name, " • {}x{} UDIM",
            surfaces.width_in_blocks, surfaces.height_in_blocks);
    }
    if layer_count > 1 {
        let _ = write!(type_name, " • layer {layer_index}");
    }
    if !surface.missing_tiles.is_empty() {
        // Say so rather than let a magnified region read as a decode fault.
        type_name.push_str(" • some blocks magnified (authored lower-resolution)");
    }
    Ok(BitmapPreviewData {
        width: surface.width,
        height: surface.height,
        image_count: layer_count,
        mip_count,
        format_name: surface.pixel_format.clone(),
        type_name,
        rgba,
    })
}

fn chimp_package_type(world: &World, header: &FZenPackageHeader) -> Option<String> {
    let package_name = header.package_name();
    let package_leaf = package_name.rsplit('/').next().unwrap_or_default();
    let classify = |index: usize| {
        let entry = header.export_map.get(index)?;
        let class = world.class_key(header, entry.class_index)?;
        if class.contains('/') || class.contains('#') {
            return None;
        }
        Some(if class.contains("Blueprint") {
            "Blueprint".to_owned()
        } else {
            class
        })
    };
    let primary = header
        .export_map
        .iter()
        .enumerate()
        .find(|(_, export)| {
            export.outer_index.is_null() && header.name_map.get(export.object_name) == package_leaf
        })
        .and_then(|(index, _)| classify(index));
    primary.or_else(|| {
        let roots: Vec<usize> = header
            .export_map
            .iter()
            .enumerate()
            .filter(|(_, export)| export.outer_index.is_null())
            .map(|(index, _)| index)
            .collect();
        roots
            .iter()
            .filter_map(|index| classify(*index))
            .find(|class| class == "Blueprint")
            .or_else(|| roots.into_iter().find_map(classify))
    })
}

pub(super) fn index_chimp_package_types(world: &World) -> ChimpTypeIndex {
    // Most Zen package headers fit in one 64 KiB IoStore compression block.
    // Only retry with the former 1 MiB window (and finally the whole package)
    // for the uncommon large header. This avoids decompressing sixteen blocks
    // for every package while preserving the existing fallback behavior.
    const HEADER_PREFIXES: [usize; 2] = [64 * 1024, 1024 * 1024];
    index_chimp_package_types_with_prefixes(world, &HEADER_PREFIXES)
}

fn index_chimp_package_types_with_prefixes(
    world: &World,
    header_prefixes: &[usize],
) -> ChimpTypeIndex {
    let mut package_types = Vec::with_capacity(world.packages().len());
    let mut type_counts = BTreeMap::new();
    let mut failures = 0usize;
    for package in world.packages() {
        let result = (|| {
            let provider = package.active_provider()?;
            let archive = world.archives().get(provider.container)?;
            let mut header = None;
            for &max_bytes in header_prefixes {
                let prefix = archive.read_prefix(&provider.entry_path, max_bytes).ok()?;
                if let Ok(decoded) = FZenPackageHeader::deserialize(
                    &mut Cursor::new(&prefix),
                    None,
                    CE_TOC_VERSION,
                    CE_HEADER_VERSION,
                    None,
                ) {
                    header = Some(decoded);
                    break;
                }
                if prefix.len() < max_bytes {
                    break;
                }
            }
            let header = header.or_else(|| {
                world.read_provider(provider).ok().and_then(|bytes| {
                    FZenPackageHeader::deserialize(
                        &mut Cursor::new(bytes),
                        None,
                        CE_TOC_VERSION,
                        CE_HEADER_VERSION,
                        None,
                    )
                    .ok()
                })
            })?;
            chimp_package_type(world, &header)
        })();
        if let Some(class) = &result {
            *type_counts.entry(class.clone()).or_insert(0) += 1;
        } else {
            failures += 1;
        }
        package_types.push(result);
    }
    ChimpTypeIndex {
        package_types,
        type_counts,
        failures,
    }
}

/// What a sweep for "who imports this package" found.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct ChimpReferrerScan {
    /// Packages whose import map names the target, in mount order.
    pub(super) referrers: Vec<String>,
    /// How many packages were examined.
    pub(super) scanned: usize,
    /// How many could not be read, and so could not be ruled out.
    ///
    /// Reported rather than swallowed: "nothing imports this" and "nothing I
    /// could read imports this" are different answers, and only one of them
    /// makes renaming safe.
    pub(super) unreadable: usize,
}

/// Find every mounted package whose import map names `target`.
///
/// A package's imports are the only record of the dependency — there is no
/// reverse index in the paks — so answering this at all means reading every
/// package header. That is the same sweep the type index already performs at
/// mount, and it uses the same prefix ladder: most Zen headers fit in one
/// 64 KiB compression block, so the larger reads are the exception.
pub(super) fn scan_chimp_referrers(world: &World, target: &str) -> ChimpReferrerScan {
    const HEADER_PREFIXES: [usize; 2] = [64 * 1024, 1024 * 1024];
    let mut scan = ChimpReferrerScan::default();
    for package in world.packages() {
        if package.name.eq_ignore_ascii_case(target) {
            continue;
        }
        scan.scanned += 1;
        let header = (|| {
            let provider = package.active_provider()?;
            let archive = world.archives().get(provider.container)?;
            for &max_bytes in &HEADER_PREFIXES {
                let prefix = archive.read_prefix(&provider.entry_path, max_bytes).ok()?;
                if let Ok(decoded) = FZenPackageHeader::deserialize(
                    &mut Cursor::new(&prefix),
                    None,
                    CE_TOC_VERSION,
                    CE_HEADER_VERSION,
                    None,
                ) {
                    return Some(decoded);
                }
                if prefix.len() < max_bytes {
                    break;
                }
            }
            world.read_provider(provider).ok().and_then(|bytes| {
                FZenPackageHeader::deserialize(
                    &mut Cursor::new(bytes),
                    None,
                    CE_TOC_VERSION,
                    CE_HEADER_VERSION,
                    None,
                )
                .ok()
            })
        })();
        let Some(header) = header else {
            scan.unreadable += 1;
            continue;
        };
        if header
            .imported_package_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(target))
        {
            scan.referrers.push(package.name.clone());
        }
    }
    scan
}

/// Refuse to write `document` back into a container when a remount left its
/// package in none of them. Its `provider` addresses a container
/// positionally, so writing through it would land the bytes somewhere they
/// never came from. Extracting it, checkpointing it and its undo steps do not
/// go through a provider, so they are not refused.
pub(super) fn refuse_orphaned_write(document: &ChimpDocument) -> Result<(), String> {
    if document.orphaned {
        return Err(format!(
            "{} is no longer in the mounted containers, so it cannot be written back. Its bytes \
             are still here and can be extracted.",
            document.package
        ));
    }
    Ok(())
}

pub(super) fn rebuild_chimp_document(
    world: &World,
    document: &ChimpDocument,
) -> Result<(Vec<u8>, blam_tags::iostore::container::header::StoreEntry), String> {
    // An orphaned document serializes like any other: nothing here reads its
    // provider. Only writing it back into a container does, so that refusal
    // is [`refuse_orphaned_write`], on the save path.
    // Before anything is serialized: a header whose references point outside the
    // tables they name would otherwise be caught by a panic in the name map, or
    // not at all.
    validate_chimp_header(document)?;
    let names = document.header.name_map.names();
    let resolver = world.resolver(&document.header, document.decoded_bytes(), names);
    let mut payloads = document.payloads.clone();
    for (index, export) in document.exports.iter().enumerate() {
        let (Some(class), Ok(decoded)) = (export.class.as_deref(), &export.decoded) else {
            continue;
        };
        // Only what an edit changed: what the reader decoded writes back
        // as it was read.
        if document.edited_exports.contains(&index)
            && let ExportBlock::Reflected(block) = &decoded.block
        {
            validate_chimp_property_block(class, block, world.usmap(), Some(&resolver))
                .map_err(|error| {
                format!(
                    "Could not validate {} export {}: {error}",
                    document.package, export.object
                )
            })?;
        }
        payloads[index] =
            write_export_in(class, decoded, world.usmap(), Some(&resolver)).map_err(|error| {
                format!(
                    "Could not serialize {} export {}: {error:#}",
                    document.package, export.object
                )
            })?;
    }
    write_package(&document.header, &payloads, CE_HEADER_VERSION)
        .map_err(|error| format!("Could not rebuild {}: {error:#}", document.package))
}

pub(super) fn load_chimp_usmap(path: Option<&Path>) -> Result<Usmap, String> {
    let Some(path) = path else {
        return Usmap::meteorite()
            .map_err(|error| format!("Could not parse bundled Campaign Evolved USMAP: {error:#}"));
    };
    let bytes = fs::read(path)
        .map_err(|error| format!("Could not read USMAP {}: {error}", path.display()))?;
    let mut usmap = Usmap::parse(&bytes)
        .map_err(|error| format!("Could not parse USMAP {}: {error:#}", path.display()))?;
    // A dumped mapping can never hold the editor-plugin classes the cook
    // shipped exports of; the bundled one gets them in `Usmap::meteorite`.
    blam_tags::iostore::usmap::register_editor_plugin_classes(&mut usmap);
    Ok(usmap)
}

fn chimp_class_display_name(class: Option<&str>) -> &str {
    class
        .and_then(|class| {
            class
                .rsplit(['.', '/'])
                .find(|segment| !segment.is_empty())
        })
        .unwrap_or("Unknown")
}

fn chimp_object_index_json(
    document: &ChimpDocument,
    world: &World,
    index: FPackageObjectIndex,
) -> Value {
    let object_path = match index.kind() {
        FPackageObjectIndexType::ScriptImport => world
            .class_path(index.raw_index())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("script import #{:016X}", index.raw_index())),
        // The engine's own spelling of a package import, so the same hash
        // reads the same here as in every class key beside it.
        FPackageObjectIndexType::PackageImport => world
            .class_key(&document.header, index)
            .unwrap_or_else(|| format!("package import #{:016X}", index.raw_index())),
        FPackageObjectIndexType::Export => document
            .header
            .export_map
            .get(index.raw_index() as usize)
            .map(|export| {
                format!(
                    "{}.{}",
                    document.package,
                    document.header.name_map.get(export.object_name)
                )
            })
            .unwrap_or_else(|| format!("export #{}", index.raw_index())),
        FPackageObjectIndexType::Null => "None".to_owned(),
    };
    json!({
        "Kind": format!("{:?}", index.kind()),
        "RawIndex": format!("0x{:016X}", index.raw_index()),
        "ObjectPath": object_path,
    })
}

pub(super) fn chimp_document_json(document: &ChimpDocument) -> Value {
    json!({
        "Package": document.package,
        "Source": document.provider.entry_path,
        "Summary": {
            "Exports": document.header.export_map.len(),
            "Imports": document.header.import_map.len(),
            "Names": document.header.name_map.len(),
            "OriginalSize": document.original.len(),
        },
        "Imports": document.header.imported_package_names,
        "ExternalDependencies": document.header.external_package_dependencies
            .iter()
            .map(|dependency| format!("{dependency:?}"))
            .collect::<Vec<_>>(),
        "Exports": document.exports.iter().map(|export| {
            json!({
                "Type": chimp_class_display_name(export.class.as_deref()),
                "Name": export.object,
                "Class": export.class,
                "Properties": export.decoded.as_ref().ok()
                    .and_then(Export::properties)
                    .map(chimp_block_json),
                "DecodeError": export.decoded.as_ref().err(),
            })
        }).collect::<Vec<_>>(),
    })
}

fn chimp_metadata_json(document: &ChimpDocument, world: &World) -> Value {
    let header = &document.header;
    let summary = &header.summary;
    let record = world.package(&document.package);
    json!({
        "Summary": {
            "Package": document.package,
            "SourcePackage": header.source_package_name(),
            "PackageFlags": format!("0x{:08X}", summary.package_flags),
            "HeaderSize": summary.header_size,
            "CookedHeaderSize": summary.cooked_header_size,
            "OriginalSize": document.original.len(),
            "HasVersioningInfo": summary.has_versioning_info != 0,
            "IsUnversioned": header.is_unversioned,
            "ContainerHeaderVersion": format!("{:?}", header.container_header_version),
            "ExportCount": header.export_map.len(),
            "ImportCount": header.import_map.len(),
            "NameCount": header.name_map.len(),
            "BulkDataCount": header.bulk_data.len(),
            "ImportedPackageCount": header.imported_package_names.len(),
            "ExternalDependencyCount": header.external_package_dependencies.len(),
        },
        "Versioning": {
            "ZenVersion": format!("{:?}", header.versioning_info.zen_version),
            "FileVersionUE4": header.versioning_info.package_file_version.file_version_ue4,
            "FileVersionUE5": header.versioning_info.package_file_version.file_version_ue5,
            "LicenseeVersion": header.versioning_info.licensee_version,
            "CustomVersions": header.versioning_info.custom_versions.iter().map(|version| {
                json!({
                    "Key": format!("{:?}", version.key),
                    "Version": version.version,
                })
            }).collect::<Vec<_>>(),
        },
        "SectionOffsets": summary.section_offsets().iter().map(|(section, offset)| {
            json!({
                "Section": section,
                "Offset": offset,
            })
        }).collect::<Vec<_>>(),
        "NameMap": header.name_map.copy_raw_names(),
        "ImportedPackageNames": header.imported_package_names,
        "ImportedPublicExportHashes": header.imported_public_export_hashes.iter()
            .map(|hash| format!("0x{hash:016X}"))
            .collect::<Vec<_>>(),
        "ImportMap": header.import_map.iter().enumerate().map(|(index, object)| {
            json!({
                "Index": index,
                "Object": chimp_object_index_json(document, world, *object),
            })
        }).collect::<Vec<_>>(),
        "ExportMap": header.export_map.iter().enumerate().map(|(index, export)| {
            json!({
                "Index": index,
                "ObjectName": header.name_map.get(export.object_name).to_string(),
                "Class": world.class_key(header, export.class_index),
                "Outer": chimp_object_index_json(document, world, export.outer_index),
                "Super": chimp_object_index_json(document, world, export.super_index),
                "Template": chimp_object_index_json(document, world, export.template_index),
                "SerialOffset": export.cooked_serial_offset,
                "SerialSize": export.cooked_serial_size,
                "PublicExportHash": format!("0x{:016X}", export.public_export_hash),
                "ObjectFlags": format!("0x{:08X}", export.object_flags),
                "FilterFlags": format!("{:?}", export.filter_flags),
            })
        }).collect::<Vec<_>>(),
        "BulkDataMap": header.bulk_data.iter().enumerate().map(|(index, entry)| {
            json!({
                "Index": index,
                "SerialOffset": entry.serial_offset,
                "DuplicateSerialOffset": entry.duplicate_serial_offset,
                "SerialSize": entry.serial_size,
                "Flags": format!("0x{:08X}", entry.flags),
                "CookedIndex": entry.cooked_index,
            })
        }).collect::<Vec<_>>(),
        "ExternalPackageDependencies": header.external_package_dependencies.iter()
            .map(|dependency| {
                json!({
                    "FromPackageId": format!("0x{:016X}", dependency.from_package_id.0),
                    "ExternalArcs": dependency.external_dependency_arcs.iter().map(|arc| {
                        json!({
                            "FromImportIndex": arc.from_import_index,
                            "FromCommandType": format!("{:?}", arc.from_command_type),
                            "ToExportBundleIndex": arc.to_export_bundle_index,
                        })
                    }).collect::<Vec<_>>(),
                    "LegacyArcs": dependency.legacy_dependency_arcs.iter().map(|arc| {
                        json!({
                            "FromExportBundleIndex": arc.from_export_bundle_index,
                            "ToExportBundleIndex": arc.to_export_bundle_index,
                        })
                    }).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
        "ShaderMapHashes": header.shader_map_hashes.iter()
            .map(|hash| format!("{hash:?}"))
            .collect::<Vec<_>>(),
        "PhysicalProviders": record.map(|record| {
            record.providers.iter().rev().map(|provider| {
                let container = &world.containers()[provider.container];
                json!({
                    "Active": record.active_provider() == Some(provider),
                    "Container": container.path.display().to_string(),
                    "EntryPath": provider.entry_path,
                    "ReadOrder": provider.read_order,
                    "RecoveredDirectoryIndex": container.recovered_directory_index,
                })
            }).collect::<Vec<_>>()
        }).unwrap_or_default(),
    })
}

pub(super) fn refresh_chimp_document_text(document: &ChimpDocument, ui: &mut ChimpDocumentUi) {
    ui.document_text = serde_json::to_string_pretty(&chimp_document_json(document))
        .unwrap_or_else(|error| format!("Could not render package document: {error}"));
    ui.document_lines = ChimpJsonLines::default();
    ui.document_text_dirty = false;
}

pub(super) fn refresh_chimp_metadata_text(document: &ChimpDocument, ui: &mut ChimpDocumentUi, world: &World) {
    ui.metadata_text = serde_json::to_string_pretty(&chimp_metadata_json(document, world))
        .unwrap_or_else(|error| format!("Could not render package metadata: {error}"));
    ui.metadata_lines = ChimpJsonLines::default();
    ui.metadata_text_dirty = false;
}

/// A block as a JSON object, one key per entry. A static array's slots and
/// two properties that shadow a name are separate entries with the same name,
/// and a JSON object keeps one value per key, so those are keyed `Name[i]` by
/// their slot, and a name still taken gets `#n` after it. Keyed by name
/// alone, every slot but the last was silently dropped.
fn chimp_block_json(block: &PropertyBlock) -> Value {
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for entry in &block.entries {
        *uses.entry(&*entry.name).or_default() += 1;
    }
    let mut object = serde_json::Map::new();
    for entry in &block.entries {
        let name = &*entry.name;
        let array_index = entry.slot.map_or(0, |slot| slot.array_index);
        let mut key = if uses[name] == 1 && array_index == 0 {
            name.to_owned()
        } else {
            format!("{name}[{array_index}]")
        };
        let base = key.clone();
        let mut occurrence = 1;
        while object.contains_key(&key) {
            occurrence += 1;
            key = format!("{base}#{occurrence}");
        }
        object.insert(key, chimp_value_json(&entry.value));
    }
    Value::Object(object)
}

fn chimp_value_json(value: &PropValue) -> Value {
    match value {
        PropValue::Bool(value) => json!(value),
        PropValue::Int(value) => json!(value),
        // JSON has no NaN or infinity, and serde_json writes them as null,
        // which reads as "no value". Spelled out instead, so the dump says
        // what the package holds.
        PropValue::Float(value) if value.is_nan() => json!("NaN"),
        PropValue::Float(value) if value.is_infinite() => {
            json!(if value.is_sign_negative() { "-inf" } else { "inf" })
        }
        PropValue::Float(value) => json!(value),
        PropValue::Name(value) => json!(value.to_string()),
        PropValue::Str(value) => json!(value.to_string()),
        PropValue::Object(value) => json!({"object_index": value}),
        PropValue::SoftObject(value) => json!({
            "package": value.package.to_string(),
            "asset": value.asset.to_string(),
            "sub_path": value.sub_path.to_string(),
        }),
        PropValue::Array(values) | PropValue::Set(values) => {
            Value::Array(values.iter().map(chimp_value_json).collect())
        }
        PropValue::Map(values) => Value::Array(
            values
                .iter()
                .map(|(key, value)| {
                    json!({
                        "key": chimp_value_json(key),
                        "value": chimp_value_json(value),
                    })
                })
                .collect(),
        ),
        PropValue::Struct(block) => chimp_block_json(block),
        PropValue::Raw(bytes) => json!({"unknown_bytes": bytes.len()}),
        other => json!({"type": format!("{other:?}")}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A non-finite float is spelled out rather than written as null.
    #[test]
    fn a_non_finite_float_is_spelled_out_in_the_property_dump() {
        assert_eq!(chimp_value_json(&PropValue::Float(f64::NAN)), json!("NaN"));
        assert_eq!(chimp_value_json(&PropValue::Float(f64::INFINITY)), json!("inf"));
        assert_eq!(chimp_value_json(&PropValue::Float(f64::NEG_INFINITY)), json!("-inf"));
        assert_eq!(chimp_value_json(&PropValue::Float(1.5)), json!(1.5));
    }

    /// A section's material index counts in the mesh's own slots, so the
    /// table is in slot order: two slots on one material both name it, and a
    /// material the package lists first by package id still lands in its slot.
    #[test]
    fn a_mesh_names_its_materials_in_its_own_slot_order() {
        use blam_tags::iostore::asset::mesh_sync::MaterialSlot;
        let import = |package: &str| ImportSlot::Package(ImportTarget { package: package.to_owned(), object_hash: 0 });
        // The import map in package-id order: the visor before the body.
        let imports = [import("/Game/Elite/MI_Elite_Visor"), import("/Game/Elite/MI_Elite_Body"), ImportSlot::Null];
        let exports = [ChimpExport { object: "M_Local".to_owned(), class: None, decoded: Err(String::new()) }];
        let slot = |slot_name: &str, material_object: i32| MaterialSlot { slot_name: slot_name.to_owned(), material_object };
        let slots = [
            slot("body", -2),
            slot("visor", -1),
            slot("body_again", -2),
            slot("local", 1),
            slot("empty", 0),
            slot("", 0),
        ];
        assert_eq!(
            chimp_slot_material_names(&slots, &imports, &exports),
            ["MI_Elite_Body", "MI_Elite_Visor", "MI_Elite_Body", "M_Local", "empty", "material_5"]
        );
    }

    #[test]
    fn a_static_arrays_slots_and_shadowed_names_each_keep_their_json_value() {
        use blam_tags::iostore::object::value::{PropertyEntry, SchemaSlot};
        let slot = |index, array_index| Some(SchemaSlot { index, array_index, zero_masked: false });
        let entry = |name: &str, value: i64, slot| PropertyEntry { name: name.into(), value: PropValue::Int(value), slot };
        let block = PropertyBlock {
            entries: vec![
            entry("Plain", 1, slot(0, 0)),
            entry("X", 10, slot(1, 0)),
            entry("X", 11, slot(2, 1)),
            entry("Shadow", 20, slot(3, 0)),
            entry("Shadow", 21, slot(7, 0)),
            ],
            ..PropertyBlock::default()
        };
        let json = chimp_block_json(&block);
        assert_eq!(json["Plain"], json!(1));
        assert_eq!(json["X[0]"], json!(10));
        assert_eq!(json["X[1]"], json!(11));
        assert_eq!(json["Shadow[0]"], json!(20));
        assert_eq!(json["Shadow[0]#2"], json!(21));
    }

    #[test]
    fn a_bulk_entry_is_sliced_from_its_chunk_and_refused_outside_it() {
        let chunk = [1u8, 2, 3, 4, 5];
        assert_eq!(slice_bulk_entry(&chunk, 1, 3).unwrap(), [2, 3, 4]);
        assert!(slice_bulk_entry(&chunk, 4, 3).is_err());
        assert!(slice_bulk_entry(&chunk, -1, 3).is_err());
        assert!(slice_bulk_entry(&chunk, 0, -1).is_err());
    }

    /// The exporters read the mesh kind straight off the exports now, not off
    /// a document's preview. A skeletal mesh package also carries static
    /// pieces, and is still skeletal.
    #[test]
    fn a_packages_mesh_kind_is_read_from_its_export_classes() {
        let export = |class: &str| ChimpExport {
            object: class.to_owned(),
            class: Some(class.to_owned()),
            decoded: Err(String::new()),
        };
        assert_eq!(chimp_mesh_kind(&[export("Texture2D")]), None);
        assert_eq!(
            chimp_mesh_kind(&[export("Material"), export("StaticMesh")]),
            Some(ChimpMeshKind::Static)
        );
        assert_eq!(
            chimp_mesh_kind(&[export("StaticMesh"), export("SkeletalMesh")]),
            Some(ChimpMeshKind::Skeletal)
        );
    }

    /// "Nothing imports this" and "nothing I could read imports this" are
    /// different answers, and a rename is only safe under the first. A scan
    /// that swallowed unreadable packages would report the safe one.
    #[test]
    fn a_referrer_scan_keeps_what_it_could_not_rule_out_separate_from_what_it_cleared() {
        let clean = scan_chimp_referrers(&SyntheticInstall::new().world, OTHER);
        assert_eq!(clean.referrers, [THING]);
        assert_eq!((clean.scanned, clean.unreadable), (1, 0));

        let partial = scan_chimp_referrers(&SyntheticInstall::with_unreadable_package().world, OTHER);
        assert_eq!(partial.referrers, [THING], "the readable referrer is still found");
        assert_eq!(partial.scanned, 2);
        assert_eq!(partial.unreadable, 1, "the junk package was cleared instead of reported");
    }

    #[test]
    fn a_mesh_import_is_a_material_by_the_prefix_the_game_uses() {
        assert!(is_chimp_material_package(
            "/Game/Art/Materials/MI_Brute_Body"
        ));
        assert!(is_chimp_material_package("/Game/Art/Materials/M_Master"));
        // Everything else a mesh imports - skeletons, physics, engine content,
        // and the textures themselves - is not a material.
        assert!(!is_chimp_material_package("/Game/Art/Textures/T_Brute_D"));
        assert!(!is_chimp_material_package("/Game/Art/SK_Brute"));
        assert!(!is_chimp_material_package("/Script/Engine"));
        // The prefix is on the leaf, not anywhere in the path.
        assert!(!is_chimp_material_package("/Game/M_Things/SK_Brute"));
    }

    #[test]
    fn bundled_chimp_usmap_loads_and_invalid_custom_file_is_rejected() {
        assert!(load_chimp_usmap(None).is_ok());
        let path = crate::core::test_kits::unique_temp_dir("invalid-usmap").join("invalid.usmap");
        std::fs::write(&path, b"not a usmap").unwrap();
        let error = load_chimp_usmap(Some(&path)).expect_err("invalid USMAP");
        assert!(error.contains("Could not parse USMAP"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "requires a Campaign Evolved install plus CE_PAKS and CE_USMAP"]
    fn real_custom_usmap_mounts_and_decodes_a_package() {
        let root = std::env::var_os("CE_PAKS").expect("set CE_PAKS");
        let path = PathBuf::from(std::env::var_os("CE_USMAP").expect("set CE_USMAP"));
        let world = World::open(root, load_chimp_usmap(Some(&path)).unwrap()).unwrap();
        let package = world
            .packages()
            .iter()
            .find(|package| {
                package
                    .name
                    .to_ascii_lowercase()
                    .contains("sm_spiritdropship_body")
            })
            .unwrap_or_else(|| panic!("SM_SpiritDropShip_Body was not found"));
        let document = load_chimp_document(&world, &package.name).unwrap();
        assert!(!document.exports.is_empty());
        assert_eq!(document.mesh_kind, Some(ChimpMeshKind::Static));
    }

    #[test]
    fn raw_values_are_identified_without_embedding_binary_in_json() {
        assert_eq!(
            chimp_value_json(&PropValue::Raw(vec![1, 2, 3])),
            json!({"unknown_bytes": 3})
        );
    }

    fn reopen(install: &SyntheticInstall, document: &ChimpDocument) -> ChimpDocument {
        let (bytes, _) = rebuild_chimp_document(&install.world, document).unwrap();
        decode_chimp_document(&install.world, document.provider.clone(), bytes).unwrap()
    }

    /// A value the validator would refuse in an export nobody edited does not
    /// stop the package rebuilding: it is written back as it was read. The
    /// same value in an edited export is refused.
    #[test]
    fn only_edited_exports_are_validated_on_a_rebuild() {
        let install = SyntheticInstall::new();
        let mut document = install.document(THING);
        set_first_value(&mut document, "Count", PropValue::Bool(true));
        assert!(rebuild_chimp_document(&install.world, &document).is_err());
        document.edited_exports.clear();
        let validated = rebuild_chimp_document(&install.world, &document);
        assert!(
            !validated.as_ref().is_err_and(|error| error.starts_with("Could not validate")),
            "{validated:?}"
        );
    }

    /// An unedited package rebuilds to exactly the bytes it was read from.
    #[test]
    fn an_unedited_package_rebuilds_to_its_own_bytes() {
        let install = SyntheticInstall::new();
        for package in [THING, OTHER] {
            let document = install.document(package);
            let (bytes, _) = rebuild_chimp_document(&install.world, &document).unwrap();
            assert_eq!(bytes, document.original, "{package}");
        }
    }

    /// An edited package rebuilds into bytes that decode to the edited model:
    /// every property, the grown name map and the header alike.
    #[test]
    fn an_edited_package_rebuilds_into_the_same_model() {
        let install = SyntheticInstall::new();
        let mut document = install.document(THING);
        set_first_value(&mut document, "Count", PropValue::Int(-12));
        set_first_value(
            &mut document,
            "Values",
            PropValue::Array(vec![PropValue::Int(1)]),
        );
        set_first_value(&mut document, "Later", PropValue::Int(5));
        let comet =
            blam_tags::iostore::object::edit::intern_name(&mut document.header.name_map, "Comet");
        set_first_value(&mut document, "Tag", PropValue::Name(comet));

        let reopened = reopen(&install, &document);
        assert!(first_block(&reopened).semantic_eq(first_block(&document)));
        assert_eq!(
            reopened.header.name_map.names(),
            document.header.name_map.names()
        );
        assert_eq!(
            read_import_slots(&reopened.header).unwrap(),
            read_import_slots(&document.header).unwrap()
        );
        assert!(matches!(first_value(&reopened, "Tag"), PropValue::Name(name) if name.as_str() == "Comet"));
    }

    /// The rebuild refuses what it cannot write back: a reference past the
    /// import map, and a value of the wrong type for its slot. An orphaned
    /// document is refused a write into a container, but still rebuilds, so
    /// it can be extracted as its banner promises. Each says which package
    /// and why.
    #[test]
    fn a_rebuild_refuses_bad_references_and_mistyped_values_and_a_write_refuses_orphans() {
        let install = SyntheticInstall::new();
        let mut document = install.document(THING);
        document.orphaned = true;
        set_first_value(&mut document, "Count", PropValue::Int(42));
        let (bytes, _) = rebuild_chimp_document(&install.world, &document).expect("an orphan still rebuilds");
        let (_, _, exports) = decode_chimp_exports(&install.world, &document.provider, &bytes).expect("decodes");
        assert!(matches!(
            exports[0].decoded.as_ref().ok().and_then(|export| export.properties()).and_then(|block| {
                block.entries.iter().find(|entry| &*entry.name == "Count").map(|entry| entry.value.clone())
            }),
            Some(PropValue::Int(42))
        ));
        let error = refuse_orphaned_write(&document).unwrap_err();
        assert!(
            error.starts_with(
                "/Game/Test/Thing is no longer in the mounted containers, so it cannot be written back."
            ),
            "{error}"
        );

        let mut document = install.document(THING);
        set_first_value(&mut document, "Target", PropValue::Object(-9));
        assert_eq!(
            rebuild_chimp_document(&install.world, &document).unwrap_err(),
            "/Game/Test/Thing: export 0 references import slot 8, but the import map has 2 slots"
        );

        let mut document = install.document(THING);
        set_first_value(&mut document, "Count", PropValue::Bool(true));
        let error = rebuild_chimp_document(&install.world, &document).unwrap_err();
        assert!(
            error.starts_with("Could not validate /Game/Test/Thing export Thing: Count:"),
            "{error}"
        );
    }

    /// The two text views a document opens with: the decoded package and its
    /// header metadata, including where it is served from.
    #[test]
    fn a_documents_text_views_describe_the_package_and_where_it_lives() {
        let install = SyntheticInstall::new();
        let document = install.document(THING);
        let pane = install.pane(&document);
        let text: Value = serde_json::from_str(&pane.document_text).unwrap();
        assert_eq!(text["Package"], THING);
        assert_eq!(text["Source"], "Meteorite/Content/Test/Thing.uasset");
        assert_eq!(text["Summary"]["Exports"], 1);
        assert_eq!(text["Summary"]["Imports"], 2);
        // Imported packages are ordered by package id, not by slot.
        assert_eq!(text["Imports"], json!([SYNTHETIC_CLASS_PACKAGE, OTHER]));
        let properties = &text["Exports"][0]["Properties"];
        assert_eq!(text["Exports"][0]["Name"], "Thing");
        assert_eq!(properties["Count"], 7);
        assert_eq!(properties["Label"], "Warthog");
        assert_eq!(properties["Tag"], "Rocket");
        assert_eq!(properties["Values"], json!([10, 20, 30]));
        assert_eq!(properties["Lookup"], json!([{"key": 1, "value": 100}]));
        assert_eq!(properties["Target"], json!({"object_index": -1}));
        assert_eq!(properties["Inner"]["Depth"], 3);
        assert!(text["Exports"][0]["DecodeError"].is_null());

        let metadata: Value = serde_json::from_str(&pane.metadata_text).unwrap();
        assert_eq!(metadata["Summary"]["Package"], THING);
        assert_eq!(metadata["Summary"]["IsUnversioned"], true);
        assert_eq!(metadata["NameMap"], json!([THING, "Thing", "Rocket"]));
        assert_eq!(metadata["ExportMap"][0]["ObjectName"], "Thing");
        assert_eq!(metadata["ExportMap"][0]["ObjectFlags"], "0x0000000B");
        assert_eq!(metadata["ExportMap"][0]["Class"], synthetic_class_key());
        let provider = &metadata["PhysicalProviders"][0];
        assert_eq!(provider["Active"], true);
        assert_eq!(provider["EntryPath"], "Meteorite/Content/Test/Thing.uasset");
        assert_eq!(
            provider["Container"],
            install
                .root
                .join("Paks")
                .join("pakchunk0-Windows.utoc")
                .display()
                .to_string()
        );
        assert_eq!(provider["RecoveredDirectoryIndex"], false);
    }

    #[test]
    fn readable_documents_are_the_default_view() {
        assert_eq!(ChimpDocumentView::default(), ChimpDocumentView::Document);
        assert_eq!(
            chimp_class_display_name(Some("/Script/Engine.BlueprintGeneratedClass")),
            "BlueprintGeneratedClass"
        );
        assert_eq!(chimp_class_display_name(None), "Unknown");
    }

    #[test]
    #[ignore = "requires a Campaign Evolved install; set CE_PAKS"]
    fn real_fast_type_index_matches_legacy_window() {
        let root = std::env::var_os("CE_PAKS").expect("set CE_PAKS");
        let world = World::open(root, Usmap::meteorite().unwrap()).unwrap();
        let fast = index_chimp_package_types_with_prefixes(&world, &[64 * 1024, 1024 * 1024]);
        let legacy = index_chimp_package_types_with_prefixes(&world, &[1024 * 1024]);
        assert_eq!(fast.package_types, legacy.package_types);
        assert_eq!(fast.type_counts, legacy.type_counts);
        assert_eq!(fast.failures, legacy.failures);
    }
}

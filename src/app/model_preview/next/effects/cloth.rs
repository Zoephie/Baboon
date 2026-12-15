//! Halo 2's, Halo 3's, ODST's, Reach's and Halo 4's cloth on the wgpu
//! object view: the GL slot's `move_cloth` (`ClothField::advance` stepped to
//! the frame's time, then `rewrite_vertices` over the sheet's vertices).
//!
//! The sheet is in the object's mesh (`cloth::read_cloth` appends both its
//! sides to the preview's vertices, every place at the origin until the
//! cloth is stepped). A game's object scene keeps a [`ClothPatch`]: where
//! each sheet vertex landed in the mesh it built (a mesh split by node maps
//! copies vertices out, `origins`), and the game's own vertex encoder. Each
//! bake steps the field on the frame's clock (`frame.time`, which stands
//! still with Animate off, as `game_frame` runs `widgets_update` only for a
//! `dt` above 0) and encodes the moved vertices; the view writes them over
//! the mesh's uploaded buffer before its frame runs ([`ClothPatch::write`]).
//! The field carries over a rebuilt scene of the same geometry
//! ([`ClothPatch::carry_from`]), as the GL slot kept it.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::objects::cloth::ClothAt;
use blam_sim::objects::cloth::ClothField;
use blam_sim::objects::cloth::MovedClothVertex;
use crate::app::model_preview::data::{RenderModelPreview};
use blam_sim::models::models::RenderModelVertex;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::next::cache::meshes::MeshCache;
use crate::app::model_preview::next::gpu::Gpu;
use crate::app::model_preview::next::scene::{MeshDesc, MeshId, Scene};

/// A game's vertex records for `vertices`, the second slice each one's
/// index in the preview's vertices (what a per-vertex stream, Halo 4's
/// alpha, is read by).
pub(in crate::app::model_preview) type ClothEncoder = Box<dyn Fn(&[RenderModelVertex], &[u32]) -> Result<Vec<u8>, String> + Send + Sync>;

/// A run of the built mesh's vertices that are cloth: where it starts in
/// the mesh, and each one's index in the preview's vertices.
#[derive(Debug, Clone, PartialEq)]
struct ClothRun {
    first: u32,
    origins: Vec<u32>,
}

#[derive(Default)]
struct ClothState {
    field: ClothField,
    /// The byte writes the last bake made, for [`ClothPatch::write`].
    writes: Vec<(u64, Vec<u8>)>,
}

/// An object scene's cloth: its sheet vertices in mesh 0, stepped each bake.
pub(in crate::app::model_preview) struct ClothPatch {
    runs: Vec<ClothRun>,
    stride: u64,
    encode: ClothEncoder,
    state: Mutex<ClothState>,
}

impl ClothPatch {
    /// The patch for `frame`'s cloth in a mesh built from its preview's
    /// vertices, `origins` the built vertices' preview indices where the
    /// mesh was split (else the built vertices are the preview's), records
    /// `stride` bytes long made by `encode`. `None` without cloth.
    pub(in crate::app::model_preview) fn new(frame: &ModelGpuFrame, origins: Option<&[u32]>, stride: u64, encode: ClothEncoder) -> Option<Self> {
        Self::of(&frame.preview.cloth, origins, stride, encode)
    }

    /// [`Self::new`] for `cloth`, the sheets of a model's vertices.
    pub(in crate::app::model_preview) fn of(cloth: &[ClothAt], origins: Option<&[u32]>, stride: u64, encode: ClothEncoder) -> Option<Self> {
        if cloth.is_empty() {
            return None;
        }
        let sheets: Vec<std::ops::Range<u32>> = cloth
            .iter()
            .map(|at| {
                let (first, count) = at.vertex_range();
                first as u32..(first + count) as u32
            })
            .collect();
        let is_cloth = |index: u32| sheets.iter().any(|range| range.contains(&index));
        let built: Box<dyn Iterator<Item = (u32, u32)>> = match origins {
            Some(origins) => Box::new(origins.iter().enumerate().map(|(built, &origin)| (built as u32, origin))),
            None => Box::new(sheets.iter().flat_map(|range| range.clone().map(|index| (index, index)))),
        };
        let mut runs: Vec<ClothRun> = Vec::new();
        for (at, origin) in built.filter(|&(_, origin)| is_cloth(origin)) {
            match runs.last_mut() {
                Some(run) if run.first + run.origins.len() as u32 == at => run.origins.push(origin),
                _ => runs.push(ClothRun { first: at, origins: vec![origin] }),
            }
        }
        (!runs.is_empty()).then(|| Self { runs, stride, encode, state: Mutex::new(ClothState::default()) })
    }

    /// Carry `previous`'s field over (a scene rebuilt for the same model: a
    /// batch shown or hidden, a setting changed), as the GL slot kept its
    /// simulations; the field starts again itself on another geometry.
    pub(in crate::app::model_preview) fn carry_from(&self, previous: &ClothPatch) {
        let field = previous.state.lock().unwrap_or_else(PoisonError::into_inner).field.clone();
        self.state.lock().unwrap_or_else(PoisonError::into_inner).field = field;
    }

    /// `move_cloth`: the field stepped to `frame.time` on its pose, and the
    /// sheet's vertices encoded for [`Self::write`]. A run past the
    /// preview's vertices (a field left from another model) writes nothing.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame) -> Result<(), String> {
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        self.step(&frame.preview.cloth, &frame.preview.vertices, bones, frame.time, frame.geometry_id)
    }

    /// [`Self::bake`] from its parts: `cloth` over the model's `vertices`,
    /// posed by `bones`, stepped to `time` (`load` says another model: the
    /// field starts again).
    pub(in crate::app::model_preview) fn step(&self, cloth: &[ClothAt], vertices: &[RenderModelVertex], bones: Option<&[[f32; 4]]>, time: f32, load: u64) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let moved = state.field.advance(cloth, bones, time, load);
        let lookup = |origin: u32| -> Option<RenderModelVertex> {
            let mut vertex = *vertices.get(origin as usize)?;
            if let Some((place, normal, binormal)) = moved_at(&moved, origin as usize) {
                vertex.position = place;
                vertex.normal = normal;
                if let Some(binormal) = binormal {
                    vertex.binormal = binormal;
                }
            }
            Some(vertex)
        };
        let mut writes = Vec::with_capacity(self.runs.len());
        for run in &self.runs {
            let Some(records) = run.origins.iter().map(|&origin| lookup(origin)).collect::<Option<Vec<_>>>() else { continue };
            let bytes = (self.encode)(&records, &run.origins)?;
            writes.push((u64::from(run.first) * self.stride, bytes));
        }
        state.writes = writes;
        Ok(())
    }

    /// The last bake's vertices written over mesh 0 of `scene` as uploaded
    /// (the mesh's own buffer: its key is its vertices' address, which only
    /// this scene and the meshes it clones from it hold).
    pub(in crate::app::model_preview) fn write(&self, gpu: &Gpu, meshes: &mut MeshCache, scene: &Scene) {
        if let Some(entry) = scene.meshes.first() {
            self.write_mesh(gpu, meshes, &entry.desc);
        }
    }

    /// [`Self::write`] over the mesh `desc` describes.
    pub(in crate::app::model_preview) fn write_mesh(&self, gpu: &Gpu, meshes: &mut MeshCache, desc: &MeshDesc) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.writes.is_empty() {
            return;
        }
        let mesh = meshes.get_or_upload(gpu, desc);
        for (offset, bytes) in &state.writes {
            // `write_buffer` takes 4-byte steps; every record is whole floats.
            if offset + bytes.len() as u64 <= mesh.vertices.size() && !bytes.is_empty() {
                gpu.queue.write_buffer(&mesh.vertices, *offset, bytes);
            }
        }
    }

    /// The last bake's records, for tests: each run's first built vertex and
    /// its bytes.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub(in crate::app::model_preview) fn writes(&self) -> Vec<(u64, Vec<u8>)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).writes.clone()
    }
}

/// What a level's object builders take as the render model of a placed
/// object's cloth (`halo3::objects::halo3_place_object_meshes_except`):
/// the object tag, marked so their loaders read [`load_cloth_preview`] in
/// place of a render model.
const CLOTH_MODEL_PREFIX: &str = "cloth-only|";

/// The model path a level asks its builder for to mesh the cloth of the
/// object tag `path` (of extension `group`).
pub(in crate::app::model_preview) fn cloth_model_path(group: &str, path: &str) -> String {
    format!("{CLOTH_MODEL_PREFIX}{group}|{path}")
}

/// The object tag's extension and path a [`cloth_model_path`] names.
pub(in crate::app::model_preview) fn cloth_object_of(model_path: &str) -> Option<(&str, &str)> {
    model_path.strip_prefix(CLOTH_MODEL_PREFIX)?.split_once('|')
}

/// The object tag `path` (of extension `group`) loaded as the object
/// preview loads it, the cloth its widgets and attachments hang
/// (`cloth::read_cloth`), as a model of its own
/// ([`crate::app::model_preview::cloth::cloth_only_preview`]).
pub(in crate::app::model_preview) fn load_cloth_preview(source: &crate::core::source::TagSource, game: crate::core::game::GameId, group: &str, path: &str) -> Result<RenderModelPreview, String> {
    use crate::core::format::TagNameIndexExt as _;
    let root = source.loose_root().ok_or("only a loose kit's objects are read")?;
    let definitions = source.definitions_root().ok_or("the source names no definitions")?;
    let names = crate::core::format::TagNameIndex::load_game(definitions, game).map_err(|error| error.to_string())?;
    let group_tag = crate::core::document::value::extension_to_group_tag(group).ok_or_else(|| format!("no group for {group}"))?;
    let tag = crate::app::export::load_referenced_tag_from_source(source, path, group, group_tag.to_be_bytes()).map_err(|error| error.to_string())?;
    let key = format!("{path}.{group}");
    let entry = crate::core::source::TagEntry {
        display_path: key.clone(),
        group_tag,
        group_name: Some(crate::core::source::intern_group_name(group)),
        location: crate::core::source::TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
        key,
    };
    let settings = crate::app::model_preview::load::PreviewLoadSettings { game_shaders: true, ..Default::default() };
    let data = crate::app::model_preview::load::load_model_preview(&tag, &entry, &names, Some(source), &settings)?;
    crate::app::model_preview::cloth::cloth_only_preview(&data.preview).ok_or_else(|| "no cloth hangs on its markers".to_owned())
}

/// The spare node a level mesh's cloth vertices ride: the first node index
/// of its first vertex, `index_offset` bytes into each record (every
/// vertex of a [`load_cloth_preview`] model weighs no node, so the game's
/// encoder gave it the spare).
pub(in crate::app::model_preview) fn spare_of(desc: &MeshDesc, index_offset: usize) -> usize {
    desc.vertices.get(index_offset..index_offset + 4).map_or(0, |bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
}

/// One placement's cloth in a level: the mesh of its own its builder
/// made (and its vertices, by which a scene is known to hold it), the
/// sheets, the pose its pins follow, and its stepping.
struct PlacedSheet {
    mesh: MeshId,
    vertices: Arc<[u8]>,
    preview: Arc<RenderModelPreview>,
    bones: Option<Arc<[[f32; 4]]>>,
    patch: ClothPatch,
    /// A sheet added by an edit's rebuild: the object it belongs to.
    object: Option<u32>,
}

impl PlacedSheet {
    /// Written over its mesh where `scene` holds that mesh (the same
    /// vertices at its index: a patched scene's appended meshes are other
    /// meshes at other indices).
    fn write(&self, gpu: &Gpu, meshes: &mut MeshCache, scene: &Scene) {
        if let Some(entry) = scene.meshes.get(self.mesh.0 as usize)
            && Arc::ptr_eq(&entry.desc.vertices, &self.vertices)
        {
            self.patch.write_mesh(gpu, meshes, &entry.desc);
        }
    }

    fn step(&self, time: f32, load: u64) {
        let _ = self.patch.step(&self.preview.cloth, &self.preview.vertices, self.bones.as_deref(), time, load);
    }
}

/// A level's placed cloth (`debug_frame::advance_level` steps it on the
/// level's clock, which stands with Animate off; the host writes it before
/// the level's frame), and the sheets of objects an edit rebuilt
/// ([`Self::add_rebuilt`]).
#[derive(Default)]
pub struct LevelCloth {
    sheets: Vec<PlacedSheet>,
    rebuilt: Mutex<Vec<PlacedSheet>>,
}

impl LevelCloth {
    /// The cloth of `preview` (its sheets in the model's vertices) in scene
    /// mesh `mesh` of `vertices`, posed by `bones` (the placement's stored
    /// or rest pose; `None`: the default pose), its records `stride` bytes
    /// made by `encode`.
    #[allow(clippy::too_many_arguments, reason = "a sheet's mesh, model, pose and records")]
    pub(in crate::app::model_preview) fn add(&mut self, mesh: MeshId, vertices: Arc<[u8]>, preview: Arc<RenderModelPreview>, bones: Option<Arc<[[f32; 4]]>>, stride: u64, encode: ClothEncoder) {
        if let Some(patch) = ClothPatch::of(&preview.cloth, None, stride, encode) {
            self.sheets.push(PlacedSheet { mesh, vertices, preview, bones, patch, object: None });
        }
    }

    /// [`Self::add`] for object `object` rebuilt by an edit (its mesh in
    /// the patched scene), in place of the sheet its last rebuild added.
    #[allow(clippy::too_many_arguments, reason = "a sheet's object, mesh, model, pose and records")]
    pub(in crate::app::model_preview) fn add_rebuilt(&self, object: u32, mesh: MeshId, vertices: Arc<[u8]>, preview: Arc<RenderModelPreview>, bones: Option<Arc<[[f32; 4]]>>, stride: u64, encode: ClothEncoder) {
        let Some(patch) = ClothPatch::of(&preview.cloth, None, stride, encode) else { return };
        let mut rebuilt = self.rebuilt.lock().unwrap_or_else(PoisonError::into_inner);
        rebuilt.retain(|sheet| sheet.object != Some(object));
        rebuilt.push(PlacedSheet { mesh, vertices, preview, bones, patch, object: Some(object) });
    }

    /// The sheets placed at load.
    pub(in crate::app::model_preview) fn len(&self) -> usize {
        self.sheets.len()
    }

    pub(in crate::app::model_preview) fn is_empty(&self) -> bool {
        self.sheets.is_empty()
    }

    /// Every sheet stepped to the level's `time` (a sheet settles before
    /// it is first seen; a time gone back starts it again).
    pub(in crate::app::model_preview) fn advance(&self, time: f32) {
        for (index, sheet) in self.sheets.iter().enumerate() {
            sheet.step(time, index as u64 + 1);
        }
        let rebuilt = self.rebuilt.lock().unwrap_or_else(PoisonError::into_inner);
        for sheet in rebuilt.iter() {
            sheet.step(time, u64::from(sheet.object.unwrap_or(0)) + (1 << 32));
        }
    }

    /// The last step written over each sheet's mesh that `scene` holds.
    pub(in crate::app::model_preview) fn write(&self, gpu: &Gpu, meshes: &mut MeshCache, scene: &Scene) {
        for sheet in &self.sheets {
            sheet.write(gpu, meshes, scene);
        }
        for sheet in self.rebuilt.lock().unwrap_or_else(PoisonError::into_inner).iter() {
            sheet.write(gpu, meshes, scene);
        }
    }

    /// The cloth of `placed` (the placer's meshes, `scene`'s), each sheet
    /// read again from its object tag (once a tag) for its stepping, its
    /// records `stride` bytes made by `encoder(spare)`, the spare node read
    /// from the built mesh at `index_offset` ([`spare_of`]). What does not
    /// read goes into `notes`.
    #[allow(clippy::too_many_arguments, reason = "the game's record layout and encoder")]
    pub(in crate::app::model_preview) fn of_placed(
        source: &crate::core::source::TagSource,
        game: crate::core::game::GameId,
        placed: &[crate::app::model_preview::next::games::halo3::objects::PlacedCloth],
        scene: &Scene,
        stride: u64,
        index_offset: usize,
        encoder: impl Fn(usize, &Arc<RenderModelPreview>) -> ClothEncoder,
        notes: &mut Vec<String>,
    ) -> Self {
        let mut previews: std::collections::HashMap<String, Option<Arc<RenderModelPreview>>> = std::collections::HashMap::new();
        let mut out = Self::default();
        for cloth in placed {
            let preview = previews
                .entry(format!("{}.{}", cloth.tag.path, cloth.tag.group))
                .or_insert_with(|| match load_cloth_preview(source, game, &cloth.tag.group, &cloth.tag.path) {
                    Ok(preview) => Some(Arc::new(preview)),
                    Err(why) => {
                        notes.push(format!("cloth {}: {why}", cloth.tag.path));
                        None
                    }
                })
                .clone();
            let (Some(preview), Some(entry)) = (preview, scene.meshes.get(cloth.mesh.0 as usize)) else { continue };
            let spare = spare_of(&entry.desc, index_offset);
            let encode = encoder(spare, &preview);
            out.add(cloth.mesh, Arc::clone(&entry.desc.vertices), preview, cloth.pose.clone(), stride, encode);
        }
        if !out.is_empty() {
            notes.push(format!("cloth: {} placed sheets step on the level's clock", out.len()));
        }
        out
    }

    /// Each sheet's mesh and its last step's records, for tests.
    #[cfg(test)]
    #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub(in crate::app::model_preview) fn writes(&self) -> Vec<(MeshId, Vec<(u64, Vec<u8>)>)> {
        self.sheets.iter().map(|sheet| (sheet.mesh, sheet.patch.writes())).collect()
    }
}

/// Preview vertex `index` as the step left it, if a sheet holds it.
fn moved_at(moved: &[(usize, Vec<MovedClothVertex>)], index: usize) -> Option<MovedClothVertex> {
    moved.iter().find_map(|(first, vertices)| index.checked_sub(*first).and_then(|at| vertices.get(at)).copied())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    //! GPU and kit: each game's multiplayer flag, drawn through its game's
    //! object frame on wgpu as the view draws it (`build_object_draws`,
    //! `draw_with_frame`), moves as the clock runs. The controls: the same
    //! moment drawn again (a still frame, Animate off: the clock stands, so
    //! nothing steps) gives the same picture and the same sheet; and the
    //! flag with its sheet hidden differs from it shown (the sheet draws, not
    //! the loaded vertices at the origin).

    use std::sync::Arc;

    use crate::app::model_preview::frame::ModelGpuFrame;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{Shot, ShotOptions, shot_frame};
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
    use crate::app::model_preview::next::gpu::readback::read_back_rgba8;
    use crate::app::model_preview::next::harness::device;
    use crate::app::model_preview::next::host::object_draws::build_object_draws;
    use crate::app::model_preview::next::host::object_view::{ObjectDraw, draw_with_frame};
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [320, 240];
    const FLAG: &str = "objects\\weapons\\multiplayer\\flag\\flag";

    /// `draws` drawn at `frame` until every pipeline and texture landed.
    fn picture(gpu: &Gpu, caches: &mut ResourceCaches, draws: &[Arc<dyn ObjectDraw>], frame: &ModelGpuFrame) -> Vec<u8> {
        let targets = SceneTargets::new(gpu, SIZE);
        let mut last = Vec::new();
        for _ in 0..40 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("cloth test") });
            let stats = draw_with_frame(gpu, draws, frame, caches, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            assert!(stats.errors.is_empty(), "{:?}", stats.errors);
            last = read_back_rgba8(gpu, &targets.ldr);
            if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 && caches.textures.pending() == 0 {
                return last;
            }
            caches.pipelines.wait_idle();
            std::thread::yield_now();
        }
        last
    }

    /// Pixels more than two steps apart in any channel.
    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 2)).count()
    }

    fn draws_for(source: &crate::core::source::TagSource, frame: &ModelGpuFrame, caches: &mut ResourceCaches) -> Vec<Arc<dyn ObjectDraw>> {
        let (draws, notes) = build_object_draws(Some(source), frame, &[]).unwrap_or_else(|why| panic!("{why}"));
        assert!(!notes.iter().any(|note| note.contains("drawn plainly")), "{notes:?}");
        for draw in &draws {
            draw.register(&mut caches.shaders);
        }
        draws
    }

    #[test]
    fn each_games_flag_cloth_moves_on_wgpu_and_stands_still_when_the_clock_does() {
        let Some(gpu) = device::gpu_for("each_games_flag_cloth_moves_on_wgpu_and_stands_still_when_the_clock_does") else { return };
        let mut failures = Vec::new();
        let mut tested = 0;
        for game in [GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4] {
            let Some(source) = kit_source(game) else {
                eprintln!("{game:?}: kit skipped");
                continue;
            };
            let shot = Shot { model: FLAG.to_owned(), shaders: true, lights: true, yaw: 1.2, pitch: 0.2, kind: Some("weapon".to_owned()) };
            let loaded = shot_frame(&source, &shot, &ShotOptions::new(game));
            let mut frame = loaded.frame;
            if frame.preview.cloth.is_empty() {
                failures.push(format!("{game:?}: the flag has no cloth"));
                continue;
            }
            let mut caches = ResourceCaches::new(gpu, Budget::default());
            let draws = draws_for(&source, &frame, &mut caches);
            let Some(cloth) = draws.iter().find_map(|draw| draw.cloth()) else {
                failures.push(format!("{game:?}: the game's draw keeps no cloth"));
                continue;
            };
            frame.time = 2.0;
            let early = picture(gpu, &mut caches, &draws, &frame);
            let early_sheet = cloth.writes();
            frame.time = 3.5;
            let late = picture(gpu, &mut caches, &draws, &frame);
            let late_sheet = cloth.writes();
            // The control: the clock stands (Animate off), the frame drawn again.
            let still = picture(gpu, &mut caches, &draws, &frame);
            let still_sheet = cloth.writes();
            let moved = differing(&early, &late);
            let unmoved = differing(&late, &still);
            // The control for the sheet drawing at all: the flag without it.
            // The sheet's batches: those drawing its vertices.
            let sheets: Vec<(usize, usize)> = frame.preview.cloth.iter().map(|at| at.vertex_range()).collect();
            let on_sheet = |vertex: u32| sheets.iter().any(|&(first, count)| (first..first + count).contains(&(vertex as usize)));
            let sheet_batches: Vec<usize> = frame.preview.batches.iter().enumerate().filter(|(_, batch)| frame.preview.indices.get(batch.index_start as usize).is_some_and(|&vertex| on_sheet(vertex))).map(|(index, _)| index).collect();
            let mut bare = frame.clone();
            bare.visible_batches.retain(|index| !sheet_batches.contains(index));
            let bare_draws = draws_for(&source, &bare, &mut caches);
            let without = picture(gpu, &mut caches, &bare_draws, &bare);
            let sheet_pixels = differing(&still, &without);
            eprintln!("NOTE {game:?}: {moved} pixels moved from 2 s to 3.5 s; {unmoved} moved with the clock still; the sheet covers {sheet_pixels} (hidden batches {sheet_batches:?})");
            if early_sheet == late_sheet || early_sheet.is_empty() {
                failures.push(format!("{game:?}: the sheet's vertices did not move with the clock"));
            }
            if late_sheet != still_sheet {
                failures.push(format!("{game:?}: the sheet moved with the clock standing"));
            }
            if moved < 50 {
                failures.push(format!("{game:?}: only {moved} pixels moved as the clock ran"));
            }
            if unmoved != 0 {
                failures.push(format!("{game:?}: {unmoved} pixels moved with the clock standing"));
            }
            if sheet_pixels < 200 {
                failures.push(format!("{game:?}: the sheet draws only {sheet_pixels} pixels"));
            }
            if let Some(dir) = std::env::var_os("BABOON_CLOTH_SHOTS") {
                for (name, pixels) in [("early", &early), ("late", &late), ("bare", &without)] {
                    let row = SIZE[0] as usize * 4;
                    let upright: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
                    let path = std::path::PathBuf::from(&dir).join(format!("cloth_{game:?}_{name}.png"));
                    image::RgbaImage::from_raw(SIZE[0], SIZE[1], upright).expect("a whole picture").save(&path).expect("the PNG saves");
                }
            }
            tested += 1;
        }
        eprintln!("NOTE {tested} games' flags tested");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod level_tests {
    //! GPU and kit: the kit levels that place the multiplayer flag (Halo 3's
    //! and Reach's main menus, placement 7, flagged `not automatically`: the
    //! menu's script makes it, so it is created only under Sapien's `not
    //! automatically` option, `CreationOptions::not_automatically`; without
    //! it the level has no cloth, which the test also holds) give it its own
    //! cloth, stepped on the level's clock and written over its mesh. Between two moments the flag's sheet
    //! moves, more than the same frames without the flag do (the sky and
    //! the rest run on the same clock). The controls: the same moment again
    //! (Animate off: the clock stands, `LevelMoment::still`) gives the same
    //! sheet and the same picture.

    use blam_sim::visibility::visibility_collection::CameraClusterState;

    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
    use crate::app::model_preview::next::harness::shot::shoot_into;
    use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, scene_at, visible_level};
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level, load_level_with};
    use crate::app::model_preview::next::level::scene_build::aim_at_bounds;
    use blam_sim::math::bounds::Aabb;
    use blam_sim::math::bounds::transform_point;
    use crate::app::model_preview::next::stages::run_frame;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [480, 270];

    /// `loaded` at the still `time` from `camera`, every cluster walked, the
    /// instances `keep` keeps, the cloth written, drawn until whole.
    fn shoot(loaded: &LoadedLevel, gpu: &Gpu, caches: &mut ResourceCaches, camera: &FreeCamera, time: f32, keep: &dyn Fn(u32) -> bool) -> Vec<u8> {
        let mut walk = CameraClusterState::default();
        let mut visible = visible_level(&loaded.level, &loaded.scene, camera, SIZE, true, &mut walk);
        advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(time));
        let scene = scene_at(&loaded.scene.scene, time);
        let frame = loaded.scene.frame(DebugColour::Game);
        visible.visible.instances.retain(|(i, _)| keep(*i));
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut last = Vec::new();
        for _ in 0..20 {
            loaded.scene.cloth.write(gpu, &mut caches.meshes, &scene);
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &scene, &visible.visible, caches, &view, encoder, &targets));
            last = shot.ldr;
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 && caches.textures.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 2)).count()
    }

    #[test]
    fn placed_flags_flap_on_the_level_clock_and_hold_when_it_stands() {
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("placed_flags_flap_on_the_level_clock_and_hold_when_it_stands") else { return };
        let mut failures = Vec::new();
        for (game, kit, scenario) in [(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\ui\\mainmenu\\mainmenu"), (GameId::HaloReach, "BLAM_TEST_HREK", "levels\\ui\\mainmenu\\mainmenu")] {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(kit, &file);
                continue;
            }
            let request = || LevelRequest { tags_root: tags.clone(), kit_root: None, game, definitions_root: crate::core::bundled::locate_definitions_root(), scenario: scenario.to_owned(), document: None, selection: None };
            // The control: as the game loads the menu, the script's flag is
            // not there, nor its cloth.
            match load_level(request()) {
                Ok(plain) if !plain.scene.cloth.is_empty() => failures.push(format!("{game:?}: {} sheets without the `not automatically` option", plain.scene.cloth.len())),
                Ok(_) => {}
                Err(why) => failures.push(format!("{game:?}: the level did not load: {why:?}")),
            }
            let options = blam_sim::objects::object_placement::CreationOptions { not_automatically: true, ..Default::default() };
            let loaded = match load_level_with(request(), &options) {
                Ok(loaded) => loaded,
                Err(why) => {
                    failures.push(format!("{game:?}: the level did not load: {why:?}"));
                    continue;
                }
            };
            let cloth = &loaded.scene.cloth;
            if cloth.is_empty() {
                failures.push(format!("{game:?}: no placed cloth"));
                continue;
            }
            let meshes: Vec<u32> = cloth.writes().iter().map(|(mesh, _)| mesh.0).collect();
            let scene = &loaded.scene.scene;
            let sheets: Vec<u32> = (0..scene.instances.len() as u32).filter(|&i| meshes.contains(&scene.instances[i as usize].mesh.0)).collect();
            // The camera on the first sheet's bounds, placed.
            let instance = &scene.instances[sheets[0] as usize];
            let bounds = scene.meshes[instance.mesh.0 as usize].desc.bounds;
            let corners = [bounds.min, bounds.max].map(|corner| transform_point(&instance.transform, corner));
            let world = Aabb { min: std::array::from_fn(|k| corners[0][k].min(corners[1][k])), max: std::array::from_fn(|k| corners[0][k].max(corners[1][k])) };
            let camera = aim_at_bounds(&world);
            let mut caches = ResourceCaches::new(gpu, Budget::default());
            let all = |_: u32| true;
            let early = shoot(&loaded, gpu, &mut caches, &camera, 1.5, &all);
            let early_sheet = cloth.writes();
            let late = shoot(&loaded, gpu, &mut caches, &camera, 3.0, &all);
            let late_sheet = cloth.writes();
            // Animate off: the clock stands at the late moment.
            let still = shoot(&loaded, gpu, &mut caches, &camera, 3.0, &all);
            let still_sheet = cloth.writes();
            // The same moments without the flags' sheets.
            let bare = |i: u32| !sheets.contains(&i);
            let bare_early = shoot(&loaded, gpu, &mut caches, &camera, 1.5, &bare);
            let bare_late = shoot(&loaded, gpu, &mut caches, &camera, 3.0, &bare);
            let (moved, background, held) = (differing(&early, &late), differing(&bare_early, &bare_late), differing(&late, &still));
            let covered = differing(&late, &bare_late);
            eprintln!("NOTE {game:?} {scenario}: {} sheets on instances {sheets:?}; {moved} pixels moved (without the sheets {background}); {held} with the clock standing; the sheets cover {covered}", cloth.len());
            if early_sheet == late_sheet {
                failures.push(format!("{game:?}: the sheet did not move with the clock"));
            }
            if late_sheet != still_sheet {
                failures.push(format!("{game:?}: the sheet moved with the clock standing"));
            }
            if covered < 100 {
                failures.push(format!("{game:?}: the sheet draws only {covered} pixels"));
            }
            if moved < background + 50 {
                failures.push(format!("{game:?}: {moved} pixels moved, {background} without the sheet"));
            }
            if held != 0 {
                failures.push(format!("{game:?}: {held} pixels moved with the clock standing"));
            }
            if let Some(dir) = std::env::var_os("BABOON_CLOTH_SHOTS") {
                for (name, pixels) in [("early", &early), ("late", &late), ("bare", &bare_late)] {
                    let row = SIZE[0] as usize * 4;
                    let upright: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
                    let path = std::path::PathBuf::from(&dir).join(format!("level_cloth_{game:?}_{name}.png"));
                    image::RgbaImage::from_raw(SIZE[0], SIZE[1], upright).expect("a whole picture").save(&path).expect("the PNG saves");
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

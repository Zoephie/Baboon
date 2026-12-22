//! The Blam! pane's import workflow: routing an asset's tool source folders
//! through the blam-tags importers off the UI thread, and filing the built
//! tags into the kit.
//! It owns application actions and async coordination; presentation lives in
//! `import::blam_pane`, folder detection in `import::blam`, and the importers
//! in `blam-tags`.

use super::*;
use crate::app::documents::selection::RewrittenTag;
use crate::core::source::store::tag_key;
use blam_tags::{ChangeCause, TagHandle, TagVersion};

/// Everything the worker needs, snapshotted on the UI thread so the job never
/// reads `Baboon` state.
struct BlamImportJob {
    /// The asset's folder under `data`, absolute.
    data_dir: PathBuf,
    /// The kit's `tags` folder, absolute.
    tags_root: PathBuf,
    /// The asset folder relative to `data`, as a tag path (`\` separators).
    asset_rel: String,
    /// Last component of `asset_rel`: what the built tags are named.
    asset_name: String,
    /// `definitions/<game>`, where the tag schemas live.
    schema_dir: PathBuf,
    /// The source's names, so a filed tag's entry matches the folder scan's.
    names: TagNameIndex,
    /// Every `render_method` child group's extension and tag (`shader`,
    /// `rmsh`, …): the tags a BSP material's shader is searched among.
    render_method_groups: Vec<(String, u32)>,
    render: bool,
    prt: bool,
    collision: bool,
    physics: bool,
    structure: bool,
}

impl Baboon {
    /// Start the Blam! import for one kit's ticked pipelines. Runs on a worker
    /// thread; progress and the result come back through [`WorkerMessage`].
    pub(in crate::app) fn begin_blam_import(&mut self, kit_index: usize, ctx: &egui::Context) {
        if self.refuse_read_only_edit(kit_index) {
            return;
        }
        let view = self.model.kits[kit_index].id;
        if self.views[view].blam.running {
            return;
        }
        let asset_rel = tag_path::from_input(self.views[view].blam.asset_path.trim())
            .trim_matches(tag_path::SEPARATOR)
            .to_owned();
        if asset_rel.is_empty() {
            "Pick an asset data folder first".clone_into(&mut self.views[view].blam.status);
            return;
        }
        // The asset path becomes both the data folder read and the tag paths
        // written, so a `..` or a drive in it would write outside the kit.
        if !tag_path::stays_inside(&asset_rel) {
            self.views[view].blam.status =
                format!("{asset_rel} leaves the kit's data folder; pick a folder inside it");
            return;
        }
        let Some(layout) = self.model.kit_layout_for(kit_index) else {
            "This workspace has no loose editing kit to import into".clone_into(&mut self.views[view].blam.status);
            return;
        };
        let Some(tags_root) = self.model.loaded_tags_root_for(kit_index) else {
            "This workspace has no loose tags folder to import into".clone_into(&mut self.views[view].blam.status);
            return;
        };
        let Some(game) = self.model.kits[kit_index]
            .source
            .as_ref()
            .and_then(|source| source.game)
        else {
            "This workspace's game is unknown, so no schemas can be chosen".clone_into(&mut self.views[view].blam.status);
            return;
        };
        let names = self.model.kits[kit_index]
            .source
            .as_ref()
            .map(|source| source.names.clone())
            .unwrap_or_default();
        // The schemas the kit itself reads with, so a built tag matches what
        // the editor will parse it as; the shipped definitions only when the
        // source names none.
        let definitions_root = self.model.kits[kit_index]
            .source
            .as_ref()
            .and_then(|source| source.source.definitions_root())
            .filter(|root| !root.as_os_str().is_empty())
            .map_or_else(locate_definitions_root, Path::to_path_buf);
        let asset_name = tag_path::name(&asset_rel).to_owned();
        let render_method_groups = render_method_groups(&definitions_root, game);
        let blam = &self.views[view].blam;
        let job = BlamImportJob {
            data_dir: layout.data.join(tag_path::to_relative(&asset_rel)),
            tags_root,
            asset_rel,
            asset_name,
            schema_dir: definitions_root.join(game.as_str()),
            names,
            render_method_groups,
            render: blam.import_render,
            prt: blam.import_prt,
            collision: blam.import_collision,
            physics: blam.import_physics,
            structure: blam.import_structure,
        };
        let stamp = KitStamp {
            kit: self.model.kits[kit_index].id,
            generation: self.model.kits[kit_index].generation,
        };
        let tx = self.tx.clone();
        let mut ticked = Vec::new();
        if job.render {
            ticked.push(if job.prt { "render + PRT" } else { "render" });
        }
        if job.collision {
            ticked.push("collision");
        }
        if job.physics {
            ticked.push("physics");
        }
        if job.structure {
            ticked.push("structure");
        }
        let run_session = self.model.kits[kit_index].source_session;
        let blam = &mut self.views[view].blam;
        blam.running = true;
        blam.run_session = run_session;
        "Importing…".clone_into(&mut blam.status);
        blam.log.clear();
        blam.push_log(
            BlamLogKind::Info,
            format!("Importing {} — {}", job.asset_rel, ticked.join(", ")),
        );
        let progress_ctx = ctx.clone();
        let progress_tx = tx.clone();
        spawn_worker(
            &tx,
            ctx,
            move || {
                let (outcomes, created) = run_blam_import(&job, &progress_tx, stamp, &progress_ctx);
                WorkerMessage::BlamImportFinished {
                    stamp,
                    outcomes,
                    created,
                }
            },
            move |error| WorkerMessage::BlamImportFinished {
                stamp,
                outcomes: vec![("import".to_owned(), Err(error))],
                created: Vec::new(),
            },
        );
    }

    /// The kit a Blam! run's message is for, or `None` when that kit closed
    /// or its source was replaced since the run started.
    fn blam_run_kit(&self, stamp: KitStamp) -> Option<usize> {
        let kit_index = self.model.resolve_kit(stamp.kit)?;
        let kit = &self.model.kits[kit_index];
        (self.views[kit.id].blam.run_session == kit.source_session).then_some(kit_index)
    }

    /// Applies `WorkerMessage::BlamImportProgress`; one whose kit closed or
    /// reloaded is dropped.
    pub(in crate::app) fn handle_blam_import_progress(
        &mut self,
        stamp: KitStamp,
        kind: BlamLogKind,
        message: String,
    ) {
        let Some(kit_index) = self.blam_run_kit(stamp) else {
            return;
        };
        let blam = &mut self.views[self.model.kits[kit_index].id].blam;
        if kind == BlamLogKind::Info {
            blam.status.clone_from(&message);
        }
        blam.push_log(kind, message);
    }

    /// Applies `WorkerMessage::BlamImportFinished`; one whose kit closed or
    /// reloaded is dropped.
    pub(in crate::app) fn handle_blam_import_finished(
        &mut self,
        stamp: KitStamp,
        outcomes: &[(String, Result<String, String>)],
        created: Vec<(TagEntry, TagFile)>,
    ) {
        // The run is over whatever became of the kit's source; cleared only
        // for a current result, the Import button stayed disabled for good.
        let current = self.blam_run_kit(stamp);
        if let Some(kit_index) = self.model.resolve_kit(stamp.kit) {
            self.views[self.model.kits[kit_index].id].blam.running = false;
        }
        // The tags are already on disk. Only a replaced source makes the
        // result stale: dropping it on a moved generation left the new tags
        // unregistered and open documents holding the pre-import bytes.
        let Some(kit_index) = current else {
            return;
        };
        let view = self.model.kits[kit_index].id;
        let created_count = created.len();
        let kept = self.adopt_created_tags(kit_index, created);
        for label in &kept {
            self.views[view].blam.push_log(
                BlamLogKind::Info,
                format!("{label}: open with unsaved changes, so it was left alone; reload it to see the import"),
            );
        }
        let mut failures = 0usize;
        for (label, result) in outcomes {
            let blam = &mut self.views[view].blam;
            match result {
                Ok(summary) => blam.push_log(BlamLogKind::Good, format!("{label}: {summary}")),
                Err(error) => {
                    failures += 1;
                    blam.push_log(BlamLogKind::Error, format!("{label} FAILED: {error}"));
                }
            }
        }
        let tally = if outcomes.is_empty() {
            "Nothing was ticked, so nothing ran".to_owned()
        } else if failures == 0 {
            format!("Imported {created_count} tag(s)")
        } else {
            format!("Imported {created_count} tag(s), {failures} pipeline(s) failed")
        };
        let blam = &mut self.views[view].blam;
        blam.push_log(
            if failures == 0 && created_count > 0 {
                BlamLogKind::Good
            } else {
                BlamLogKind::Info
            },
            tally.clone(),
        );
        blam.status.clone_from(&tally);
        if kit_index == self.model.active {
            self.model.info(format!("Blam! — {tally}"));
        }
    }

    /// File the tags a run wrote: the browser lists them, whoever shows one
    /// hears of it, and an open copy takes the new file, or it would go on
    /// showing, and could save, the bytes from before the import. One with
    /// unsaved edits keeps them and is offered the new file; the labels of
    /// those come back.
    fn adopt_created_tags(&mut self, kit_index: usize, created: Vec<(TagEntry, TagFile)>) -> Vec<String> {
        let kit = &mut self.model.kits[kit_index];
        let folder_seeds = kit.folder_seeds();
        let Some(source) = kit.source.as_mut() else {
            return Vec::new();
        };
        let mut entries = Vec::with_capacity(created.len());
        let mut files = Vec::with_capacity(created.len());
        let mut reads = Vec::with_capacity(created.len());
        let mut is_new = false;
        for (entry, tag) in created {
            let TagEntryLocation::LooseFile(file) = &entry.location else {
                continue;
            };
            is_new |= source.entry_for_key(&entry.key).is_none();
            let stamp = TagFileStamp::of_file(file).unwrap_or_else(|_| TagFileStamp::unknown());
            let read = TagHandle {
                tag: Arc::new(tag),
                key: tag_key(&source.tags, &entry),
                version: TagVersion::File(stamp),
            };
            reads.push((entry.key.clone(), read));
            files.push(file.clone());
            entries.push(entry);
        }
        if entries.is_empty() {
            return Vec::new();
        }
        source.upsert_entries(entries, &folder_seeds);
        if is_new {
            kit.entries_changed();
        }
        self.files_written(kit_index, &files, ChangeCause::Import);
        let mut kept = Vec::new();
        for (key, read) in reads {
            if self.reload_document(kit_index, &key, None, read, ChangeCause::Import) == RewrittenTag::LeftAlone {
                kept.push(self.model.tag_path_label(&key));
            }
        }
        // What the new tags reference and say is not known yet. The folder
        // watch leaves Baboon's own files alone, so the refresh that reads
        // them, on a worker, is asked for here.
        let ctx = self.egui_ctx.clone();
        self.refresh_entry_index_soon(kit_index, &ctx);
        kept
    }
}

fn progress(tx: &Sender<WorkerMessage>, stamp: KitStamp, ctx: &egui::Context, message: String) {
    let _ = tx.send(WorkerMessage::BlamImportProgress {
        stamp,
        kind: BlamLogKind::Info,
        message,
    });
    crate::app::ui_kit::pace::answer(ctx);
}

/// File a built tag among those created, and its summary with how long it took.
fn landed(
    created: &mut Vec<(TagEntry, TagFile)>,
    summary: &str,
    entry: TagEntry,
    tag: TagFile,
    started: std::time::Instant,
) -> String {
    created.push((entry, tag));
    timed(summary, started)
}

/// Append `({seconds}s)` so every finished pipeline says what it cost.
fn timed(summary: &str, started: std::time::Instant) -> String {
    format!("{summary} ({:.1}s)", started.elapsed().as_secs_f32())
}

/// Each pipeline's label and outcome, and the tags the import created.
type BlamImportResults = (Vec<(String, Result<String, String>)>, Vec<(TagEntry, TagFile)>);

/// Run every ticked pipeline in kit order. One pipeline failing does not stop
/// the others: each reports its own outcome.
fn run_blam_import(
    job: &BlamImportJob,
    tx: &Sender<WorkerMessage>,
    stamp: KitStamp,
    ctx: &egui::Context,
) -> BlamImportResults {
    let mut outcomes = Vec::new();
    let mut created = Vec::new();

    if job.render {
        let label = if job.prt { "render + PRT" } else { "render" };
        let started = std::time::Instant::now();
        let result = import_jms_pipeline(job, tx, stamp, ctx, "render", "render_model", |jms, schema| {
            let mut options = blam_tags::render_import::RenderOptions::default();
            if !job.prt {
                options.prt_samples = None;
            }
            if let Some(samples) = options.prt_samples {
                progress(
                    tx,
                    stamp,
                    ctx,
                    format!("render_model: building, solving ambient PRT at {samples} rays a vertex…"),
                );
            } else {
                progress(tx, stamp, ctx, "render_model: building (no PRT)…".to_owned());
            }
            let (tag, report) =
                blam_tags::render_import::render_model_from_jms(jms, schema, &options)
                    .map_err(|error| error.to_string())?;
            Ok((
                tag,
                format!(
                    "{} meshes, {} regions, {} materials, {} nodes",
                    report.meshes, report.regions, report.materials, report.nodes
                ),
            ))
        })
        .map(|(summary, entry, tag)| landed(&mut created, &summary, entry, tag, started));
        outcomes.push((label.to_owned(), result));
    }
    if job.collision {
        let started = std::time::Instant::now();
        let result = import_jms_pipeline(
            job,
            tx,
            stamp,
            ctx,
            "collision",
            "collision_model",
            |jms, schema| {
                progress(
                    tx,
                    stamp,
                    ctx,
                    "collision_model: building the collision BSP…".to_owned(),
                );
                let (tag, report) = blam_tags::collision_import::collision_model_from_jms(
                    jms,
                    schema,
                    &blam_tags::collision_import::CollisionOptions::default(),
                )
                .map_err(|error| error.to_string())?;
                Ok((
                    tag,
                    format!(
                        "{} regions, {} materials, {} surfaces",
                        report.regions, report.materials, report.surfaces
                    ),
                ))
            },
        )
        .map(|(summary, entry, tag)| landed(&mut created, &summary, entry, tag, started));
        outcomes.push(("collision".to_owned(), result));
    }
    if job.physics {
        let started = std::time::Instant::now();
        let result = import_jms_pipeline(
            job,
            tx,
            stamp,
            ctx,
            "physics",
            "physics_model",
            |jms, schema| {
                progress(
                    tx,
                    stamp,
                    ctx,
                    "physics_model: building rigid bodies and shapes…".to_owned(),
                );
                let (tag, report) = blam_tags::physics_import::physics_model_from_jms(
                    jms,
                    schema,
                    &blam_tags::physics_import::PhysicsOptions::default(),
                )
                .map_err(|error| error.to_string())?;
                Ok((
                    tag,
                    format!(
                        "{} rigid bodies, {} materials, {} regions",
                        report.rigid_bodies, report.materials, report.regions
                    ),
                ))
            },
        )
        .map(|(summary, entry, tag)| landed(&mut created, &summary, entry, tag, started));
        outcomes.push(("physics".to_owned(), result));
    }
    if job.structure {
        let started = std::time::Instant::now();
        let result = import_structures(job, tx, stamp, ctx, &mut created)
            .map(|summary| timed(&summary, started));
        outcomes.push(("structure".to_owned(), result));
    }
    (outcomes, created)
}

/// Pick the JMS the kit's own filing implies: the folder's only `.jms`, or
/// among several the one named after the asset.
fn jms_source(dir: &Path, asset_name: &str) -> Result<PathBuf, String> {
    let mut files = source_files(dir, "jms")?;
    match files.len() {
        0 => Err(format!("no .jms file in {}", dir.display())),
        1 => Ok(files.remove(0)),
        n => files
            .iter()
            .find(|path| {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem.eq_ignore_ascii_case(asset_name))
            })
            .cloned()
            .ok_or_else(|| {
                format!(
                    "{} holds {n} .jms files and none is named {asset_name}.jms — \
                     merging several JMS files is not supported yet",
                    dir.display()
                )
            }),
    }
}

/// Every file in `dir` with `extension`, sorted so runs are deterministic.
fn source_files(dir: &Path, extension: &str) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
        })
        .collect();
    files.sort();
    Ok(files)
}

/// One JMS pipeline: find the source, parse it, build the tag through
/// `build`, verify the bytes parse back, and file it as
/// `tags\<asset>\<asset_name>.<group>`.
fn import_jms_pipeline(
    job: &BlamImportJob,
    tx: &Sender<WorkerMessage>,
    stamp: KitStamp,
    ctx: &egui::Context,
    folder: &str,
    group: &str,
    build: impl FnOnce(&blam_tags::jms::JmsFile, &Path) -> Result<(TagFile, String), String>,
) -> Result<(String, TagEntry, TagFile), String> {
    let dir = job.data_dir.join(folder);
    if !dir.is_dir() {
        return Err(format!("no {folder} folder in {}", job.data_dir.display()));
    }
    let source = jms_source(&dir, &job.asset_name)?;
    let file_name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    progress(tx, stamp, ctx, format!("{group}: parsing {file_name}…"));
    let schema = schema_path(&job.schema_dir, group)?;
    let text = std::fs::read_to_string(&source)
        .map_err(|error| format!("could not read {}: {error}", source.display()))?;
    let (jms, version) =
        blam_tags::jms::JmsFile::parse(&text).map_err(|error| format!("{file_name}: {error}"))?;
    progress(
        tx,
        stamp,
        ctx,
        format!(
            "{group}: {file_name} is JMS v{version}, {} vertices, {} triangles",
            jms.vertices.len(),
            jms.triangles.len()
        ),
    );
    let (tag, summary) = build(&jms, &schema).map_err(|error| format!("{file_name}: {error}"))?;
    progress(
        tx,
        stamp,
        ctx,
        format!(
            "{group}: verifying and writing {}\\{}.{group}…",
            job.asset_rel, job.asset_name
        ),
    );
    let (entry, tag) = file_tag(job, &tag, &job.asset_name, group)?;
    Ok((summary, entry, tag))
}

/// The structure pipeline: every `.ass` in the folder becomes its own
/// `scenario_structure_bsp` named after the file, since a level can carry
/// several BSPs.
fn import_structures(
    job: &BlamImportJob,
    tx: &Sender<WorkerMessage>,
    stamp: KitStamp,
    ctx: &egui::Context,
    created: &mut Vec<(TagEntry, TagFile)>,
) -> Result<String, String> {
    let dir = job.data_dir.join("structure");
    if !dir.is_dir() {
        return Err(format!("no structure folder in {}", job.data_dir.display()));
    }
    let sources = source_files(&dir, "ass")?;
    if sources.is_empty() {
        return Err(format!("no .ass file in {}", dir.display()));
    }
    let schema = schema_path(&job.schema_dir, "scenario_structure_bsp")?;
    // Read once for every BSP: the kit's `shader_collections.txt` and the
    // shader tags under each collection, which tool searches for each
    // material's shader.
    progress(tx, stamp, ctx, "scenario_structure_bsp: indexing the kit's shader collections…".to_owned());
    let groups: Vec<(&str, u32)> =
        job.render_method_groups.iter().map(|(name, group)| (name.as_str(), *group)).collect();
    let shaders = blam_tags::shader_collections::ShaderCollections::read(&job.tags_root, &groups);
    // Each BSP stands alone, so one that fails does not stop the rest: the
    // ones already filed stay filed, and the summary says which failed.
    let mut summaries = Vec::new();
    let mut failures = Vec::new();
    for source in sources {
        match import_structure(job, tx, stamp, ctx, &schema, &shaders, &source) {
            Ok((summary, entry, tag)) => {
                summaries.push(summary);
                created.push((entry, tag));
            }
            Err(error) => failures.push(error),
        }
    }
    structure_summary(&summaries, &failures)
}

/// What a structure run reports: the BSPs built, then the ones that failed.
/// An error only when nothing was built at all.
fn structure_summary(summaries: &[String], failures: &[String]) -> Result<String, String> {
    if summaries.is_empty() {
        return Err(failures.join("; "));
    }
    let mut message = summaries.join(", ");
    if !failures.is_empty() {
        message.push_str("; failed ");
        message.push_str(&failures.join("; "));
    }
    Ok(message)
}

/// One `.ass` file built into its `scenario_structure_bsp` and filed.
fn import_structure(
    job: &BlamImportJob,
    tx: &Sender<WorkerMessage>,
    stamp: KitStamp,
    ctx: &egui::Context,
    schema: &Path,
    shaders: &blam_tags::shader_collections::ShaderCollections,
    source: &Path,
) -> Result<(String, TagEntry, TagFile), String> {
    let file_name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(job.asset_name.as_str())
        .to_owned();
    progress(
        tx,
        stamp,
        ctx,
        format!("scenario_structure_bsp: parsing {file_name}…"),
    );
    let text = std::fs::read_to_string(source)
        .map_err(|error| format!("could not read {}: {error}", source.display()))?;
    let (ass, version) =
        blam_tags::ass_parse::parse(&text).map_err(|error| format!("{file_name}: {error}"))?;
    progress(
        tx,
        stamp,
        ctx,
        format!(
            "scenario_structure_bsp: {file_name} is ASS v{version}, building the sealed world…"
        ),
    );
    // Each material's shader resolved as H3 tool resolves it: through the
    // kit's shader collections, else `shaders\invalid`, which the report
    // names.
    let (tag, report) = blam_tags::sbsp_import::structure_bsp_from_ass_resolving(
        &ass,
        schema,
        blam_tags::sbsp_import::SbspOptions::default(),
        shaders,
    )
    .map_err(|error| format!("{file_name}: {error}"))?;
    progress(
        tx,
        stamp,
        ctx,
        format!(
            "scenario_structure_bsp: verifying and writing {}\\{stem}.scenario_structure_bsp…",
            job.asset_rel
        ),
    );
    let (entry, tag) = file_tag(job, &tag, &stem, "scenario_structure_bsp")?;
    let mut summary = format!(
        "{stem}: {} vertices, {} triangles, {} portals",
        report.vertices, report.triangles, report.portals_written
    );
    push_material_notes(&mut summary, &report);
    Ok((summary, entry, tag))
}

/// Append the report's notes about materials to `summary`: shaders tool
/// would not find (written as `shaders\invalid`), unknown material types,
/// and materials given no sbsp material. The report's `not_written` is
/// blocks this importer does not fill, the same for every BSP, and stays
/// out of the summary.
fn push_material_notes(summary: &mut String, report: &blam_tags::sbsp_import::SbspReport) {
    use std::fmt::Write as _;
    for note in &report.material_notes {
        let _ = write!(summary, "; {note}");
    }
}

/// Every group descended from `render_method` in `game`, with the name its
/// tag files take as their extension.
/// Every `rm  ` child group (`shader`, `shader_terrain`, ...) of `game`, as
/// its name and tag: the groups a shader collection search looks for.
pub(in crate::app) fn render_method_groups(definitions_root: &Path, game: GameId) -> Vec<(String, u32)> {
    let render_method = u32::from_be_bytes(*b"rm  ");
    let hierarchy = crate::core::group_hierarchy::group_hierarchy(Some(definitions_root), Some(game));
    hierarchy
        .expand(&[render_method])
        .into_iter()
        .filter(|&group| group != render_method)
        .filter_map(|group| Some((hierarchy.name(group)?.to_owned(), group)))
        .collect()
}

fn schema_path(schema_dir: &Path, group: &str) -> Result<PathBuf, String> {
    let schema = schema_dir.join(format!("{group}.json"));
    if !schema.is_file() {
        return Err(format!("schema not found: {}", schema.display()));
    }
    Ok(schema)
}

/// Serialise, prove the bytes parse back, and write the tag where the kit
/// files it. The parsed-back tag is what gets registered, so the document in
/// the editor is exactly what is on disk.
fn file_tag(
    job: &BlamImportJob,
    tag: &TagFile,
    stem: &str,
    group: &str,
) -> Result<(TagEntry, TagFile), String> {
    let bytes = tag
        .write_atomic_bytes()
        .map_err(|error| format!("the built {group} would not serialise: {error}"))?;
    let reread = TagFile::read_from_bytes(&bytes)
        .map_err(|error| format!("the built {group} would not parse back: {error}"))?;
    let output = job
        .tags_root
        .join(tag_path::to_relative(&job.asset_rel))
        .join(format!("{stem}.{group}"));
    // Saved as an edit is: this can be overwriting a kit tag, and the running
    // game notices the new one by its checksum.
    crate::core::fs_atomic::save_tag_from_bytes(tag, &output, &bytes)
        .map_err(|error| format!("could not write {}: {error}", output.display()))?;
    // Built the way the folder scan builds it: a bare display-path key cannot
    // be read back out of the entry index, and never matches a tab the user
    // opened from the browser.
    let entry = loose_file_entry(&job.tags_root, &output, &job.names)
        .map_err(|error| format!("could not inspect {}: {error:#}", output.display()))?
        .ok_or_else(|| format!("{} does not read back as a tag", output.display()))?;
    Ok((entry, reread))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bsp_summary_names_its_unresolved_shaders_and_not_the_unfilled_blocks() {
        let report = blam_tags::sbsp_import::SbspReport {
            material_notes: vec![blam_tags::sbsp_import::MaterialNote::ShaderNotFound { shaders: vec!["rock".to_owned()] }],
            not_written: vec!["decorators".to_owned()],
            ..Default::default()
        };
        let mut summary = "bsp: 4 vertices".to_owned();
        push_material_notes(&mut summary, &report);
        assert!(summary.starts_with("bsp: 4 vertices; "), "{summary}");
        assert!(summary.contains("unable to find shader (rock)"), "{summary}");
        assert!(!summary.contains("decorators"), "{summary}");
        assert_eq!(summary.matches("; ").count(), 1, "{summary}");
    }

    #[test]
    fn render_method_groups_are_the_shader_types_not_render_method_itself() {
        let root = crate::core::game_cache::bundled_definitions_root();
        let groups = render_method_groups(root, GameId::Halo3);
        let rmsh = u32::from_be_bytes(*b"rmsh");
        assert!(groups.iter().any(|(name, group)| name == "shader" && *group == rmsh), "{groups:?}");
        assert!(!groups.iter().any(|(_, group)| *group == u32::from_be_bytes(*b"rm  ")));
    }

    #[test]
    fn one_failing_bsp_does_not_hide_the_ones_that_were_built() {
        let built = ["a: 1 vertices, 1 triangles, 0 portals".to_owned()];
        let failed = ["b.ass: bad header".to_owned()];
        let message = structure_summary(&built, &failed).expect("one was built");
        assert!(message.contains("a: 1 vertices") && message.contains("failed b.ass: bad header"));
        assert_eq!(structure_summary(&[], &failed), Err("b.ass: bad header".to_owned()));
    }

    #[test]
    fn a_blam_runs_progress_survives_a_generation_bump_but_not_a_new_source() {
        let mut app = Baboon::for_test();
        let id = app.model.kits[0].id;
        app.views[id].blam.run_session = app.model.kits[0].source_session;
        let stamp = app.model.kit_stamp();
        app.model.kits[0].entries_changed();
        app.handle_blam_import_progress(stamp, BlamLogKind::Info, "step".to_owned());
        assert_eq!(app.views[id].blam.status, "step");
        app.model.kits[0].source_session = app.model.kits[0].source_session.wrapping_add(1);
        app.handle_blam_import_progress(stamp, BlamLogKind::Info, "late".to_owned());
        assert_eq!(app.views[id].blam.status, "step", "a new source's run drops the old one's progress");
    }

    /// A tag that is open while a run builds it again shows the new file,
    /// unless it has unsaved edits: those stay, and the file is offered.
    #[test]
    fn a_tag_built_again_is_taken_into_its_open_document_unless_it_was_edited() {
        use crate::app::documents::DiskNotice;
        use crate::app::loose_fixture::{LooseKit, app, edit_field, real_of};
        const DISTANCE: &str = "disappear distance";

        let fixture = LooseKit::new("blam-built-again", "halo3_mcc");
        for name in ["crate", "barrel"] {
            fixture.write_mcc(name, "model", |_| {});
        }
        let mut app = app();
        fixture.install(&mut app);
        let clean = fixture.open(&mut app, "crate.model");
        let edited = fixture.open(&mut app, "barrel.model");
        edit_field(&mut app, &edited, DISTANCE, "3");
        let id = app.model.kits[0].id;
        app.views[id].blam.run_session = app.model.kits[0].source_session;
        let generation = app.model.kits[0].generation;

        let created = ["crate", "barrel"].map(|name| {
            let path = fixture.write_mcc(name, "model", |tag| {
                tag.root_mut().field_mut(DISTANCE).unwrap().set(TagFieldData::Real(7.5)).unwrap();
            });
            let entry = loose_file_entry(&fixture.root, &path, &fixture.names()).unwrap().expect("a tag");
            (entry, TagFile::read(&path).unwrap())
        });
        let stamp = app.model.kit_stamp();
        app.handle_blam_import_finished(stamp, &[], Vec::from(created));

        let kit = &app.model.kits[0];
        assert_eq!(real_of(kit.parsed_tags[&clean].tag(), DISTANCE), Some(7.5));
        assert!(!kit.parsed_tags[&clean].dirty.is_set());
        assert_eq!(real_of(kit.parsed_tags[&edited].tag(), DISTANCE), Some(3.0));
        assert!(matches!(kit.disk.notices.get(&edited), Some(DiskNotice::Changed(_))), "the new file was not offered");
        assert_eq!(kit.generation, generation, "no entry came or went");
    }

    #[test]
    fn a_blam_asset_path_that_leaves_the_data_folder_is_refused() {
        let mut app = Baboon::for_test();
        let id = app.model.kits[0].id;
        app.views[id].blam.asset_path = "..\\..\\outside".to_owned();
        app.begin_blam_import(0, &egui::Context::default());
        assert!(!app.views[id].blam.running);
        assert!(app.views[id].blam.status.contains("leaves the kit's data folder"), "{}", app.views[id].blam.status);
    }

    /// Root of a real H3EK install: the folder above `BLAM_TEST_H3EK`'s tags
    /// folder. Skips (like the other kit-dependent tests) when absent.
    fn h3ek_root() -> Option<PathBuf> {
        let root = crate::core::test_kits::h3ek_tags().parent()?.to_path_buf();
        root.join("data").is_dir().then_some(root)
    }

    fn scratch_dir(name: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_dir(name)
    }

    fn run_job(
        job: &BlamImportJob,
    ) -> BlamImportResults {
        let (tx, _rx) = std::sync::mpsc::channel();
        let stamp = KitStamp {
            kit: KitId(0),
            generation: 0,
        };
        run_blam_import(job, &tx, stamp, &egui::Context::default())
    }

    fn assert_written_and_rereadable(created: &[(TagEntry, TagFile)]) {
        for (entry, _tag) in created {
            let TagEntryLocation::LooseFile(path) = &entry.location else {
                panic!("an imported tag must be a loose file");
            };
            assert!(path.is_file(), "{} was not written", path.display());
            TagFile::read(path)
                .unwrap_or_else(|error| panic!("{} does not re-read: {error}", path.display()));
        }
    }

    /// A built tag is filed as an edit is saved: with the checksum the running
    /// game compares, and never over a read-only tag.
    #[test]
    fn a_built_tag_is_filed_with_its_checksum_and_not_over_a_read_only_one() {
        let tags_root = crate::core::test_kits::guarded_temp_dir("blam-import-file");
        let schema_dir = locate_definitions_root().join("halo3_mcc");
        let tag = TagFile::new(schema_dir.join("render_model.json")).unwrap();
        let job = BlamImportJob {
            data_dir: tags_root.path().to_path_buf(),
            tags_root: tags_root.path().to_path_buf(),
            asset_rel: "objects\\crate".to_owned(),
            asset_name: "crate".to_owned(),
            schema_dir,
            names: TagNameIndex::default(),
            render_method_groups: Vec::new(),
            render: true,
            prt: false,
            collision: false,
            physics: false,
            structure: false,
        };
        let path = tags_root.path().join("objects").join("crate").join("crate.render_model");
        file_tag(&job, &tag, "crate", "render_model").expect("the tag is filed");
        let filed = std::fs::read(&path).unwrap();
        assert_eq!(filed, tag.write_atomic_bytes().unwrap());
        assert_ne!(TagFile::read(&path).unwrap().header.checksum, 0);

        std::fs::write(&path, b"the kit's own").unwrap();
        let writable = std::fs::metadata(&path).unwrap().permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&path, locked).unwrap();
        let refused = file_tag(&job, &tag, "crate", "render_model");
        std::fs::set_permissions(&path, writable).unwrap();
        assert!(refused.is_err_and(|error| error.contains("read-only")));
        assert_eq!(std::fs::read(&path).unwrap(), b"the kit's own");
    }

    /// The full worker pass over a stock asset: render, collision and physics
    /// from the kit's own source files, written into a scratch tags root so
    /// the real kit is untouched. PRT stays off here for speed — the solver
    /// itself is proven in blam-tags' own corpus tests.
    #[test]
    fn a_stock_asset_imports_all_three_model_tags() {
        let Some(root) = h3ek_root() else {
            eprintln!("skipping: set BLAM_TEST_H3EK_ROOT to a real H3EK install");
            return;
        };
        let asset = "objects/vehicles/ghost_aa";
        let data_dir = root.join("data").join(asset);
        if !data_dir.join("render").is_dir() {
            eprintln!("skipping: no {asset} sources in this kit's data");
            return;
        }
        let tags_root = scratch_dir("blam-import");
        let job = BlamImportJob {
            data_dir,
            tags_root: tags_root.clone(),
            asset_rel: asset.to_owned(),
            asset_name: "ghost_aa".to_owned(),
            schema_dir: locate_definitions_root().join("halo3_mcc"),
            names: TagNameIndex::default(),
            render_method_groups: render_method_groups(&locate_definitions_root(), GameId::Halo3),
            render: true,
            prt: false,
            collision: true,
            physics: true,
            structure: false,
        };
        let (outcomes, created) = run_job(&job);
        for (label, result) in &outcomes {
            assert!(result.is_ok(), "{label} failed: {result:?}");
        }
        assert_eq!(created.len(), 3, "render, collision and physics tags");
        assert_written_and_rereadable(&created);
        assert!(
            tags_root
                .join(asset)
                .join("ghost_aa.render_model")
                .is_file(),
            "the render_model must be filed where the kit files it",
        );
        std::fs::remove_dir_all(&tags_root).unwrap();
    }

    /// The structure pipeline routes every `.ass` in the folder to its own
    /// BSP, named after the file. One small shipped level file, staged into a
    /// scratch data folder so only that one imports.
    #[test]
    fn a_shipped_level_ass_becomes_a_structure_bsp() {
        let Some(root) = h3ek_root() else {
            eprintln!("skipping: set BLAM_TEST_H3EK_ROOT to a real H3EK install");
            return;
        };
        let source = root.join("data/levels/solo/070_waste/structure/070_bsp_011.ass");
        if !source.is_file() {
            eprintln!("skipping: no 070_bsp_011.ass in this kit's data");
            return;
        }
        let scratch = scratch_dir("blam-sbsp");
        let data_dir = scratch.join("data/levels/test_level");
        std::fs::create_dir_all(data_dir.join("structure")).unwrap();
        std::fs::copy(&source, data_dir.join("structure/070_bsp_011.ass")).unwrap();
        let tags_root = scratch.join("tags");
        let job = BlamImportJob {
            data_dir,
            tags_root: tags_root.clone(),
            asset_rel: "levels/test_level".to_owned(),
            asset_name: "test_level".to_owned(),
            schema_dir: locate_definitions_root().join("halo3_mcc"),
            names: TagNameIndex::default(),
            render_method_groups: render_method_groups(&locate_definitions_root(), GameId::Halo3),
            render: false,
            prt: false,
            collision: false,
            physics: false,
            structure: true,
        };
        let (outcomes, created) = run_job(&job);
        for (label, result) in &outcomes {
            assert!(result.is_ok(), "{label} failed: {result:?}");
        }
        assert_eq!(created.len(), 1);
        assert!(
            tags_root
                .join("levels/test_level/070_bsp_011.scenario_structure_bsp")
                .is_file(),
            "the BSP must be named after its .ass, not the level folder",
        );
        assert_written_and_rereadable(&created);
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A filed tag's entry must be the one the folder scan would make for the
    /// same file. It used to be keyed by its bare display path, which the entry
    /// index cannot read back and no browser-opened tab ever matches.
    #[test]
    fn a_filed_tag_is_keyed_like_the_folder_scan() {
        let scratch = scratch_dir("blam-file-tag");
        let tags_root = scratch.join("tags");
        let schema_dir = locate_definitions_root().join("halo3_mcc");
        let job = BlamImportJob {
            data_dir: scratch.join("data/objects/test"),
            tags_root: tags_root.clone(),
            asset_rel: "objects/test".to_owned(),
            asset_name: "test".to_owned(),
            schema_dir: schema_dir.clone(),
            names: TagNameIndex::default(),
            render_method_groups: render_method_groups(&locate_definitions_root(), GameId::Halo3),
            render: false,
            prt: false,
            collision: false,
            physics: false,
            structure: false,
        };
        let tag = TagFile::new(schema_path(&schema_dir, "render_model").unwrap()).unwrap();

        let (entry, _) = file_tag(&job, &tag, "test", "render_model").unwrap();
        let scanned = crate::core::source::scan_folder_subtree_entries(
            &tags_root,
            Path::new(""),
            &TagNameIndex::default(),
        )
        .unwrap();

        std::fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(scanned.len(), 1);
        assert_eq!(entry.key, scanned[0].key);
        assert_eq!(entry.display_path, scanned[0].display_path);
    }
}

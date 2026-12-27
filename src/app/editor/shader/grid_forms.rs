//! What the shader grids of a page need of other tags, read on a worker: the
//! render method definition and its options, Reach's shader templates, Halo 2's
//! shader templates and the material shaders of the later games.
//!
//! A tag is opened together with its forms, so its first frame has the grid.
//! They are read again when a tag they were made from changes, and when an edit
//! names a tag they do not have yet; until then the page keeps the grid it has.
//! Building a grid from them reads nothing.

use super::material_tag::{MaterialParameterLabels, NamedMaterialShader, material_parameter_labels, named_material_shader};
use super::*;
use crate::app::documents::changes::ChangeBatch;
use crate::app::kits::{Kit, KitStamp};
use blam_sim::render_methods::render_method_definitions_halo2::H2ShaderTemplate;
use blam_sim::tag_files::Tags;
use blam_tags::material::MaterialShader;
use blam_tags::tag_files::TagFileName;
use blam_tags::{ChangedParts, TagLoadError, TagName, TagReadList};
use std::collections::BTreeMap;
use std::sync::{LazyLock, PoisonError};

/// All that a shader grid needs of other tags, made on a worker. Immutable,
/// shared.
#[derive(Default)]
pub(in crate::app) struct GridForms {
    /// By the reference as the tag spells it, lower case. `Err`: why it is not
    /// there (shown in the notice above the grid).
    pub(in crate::app) definitions: HashMap<TagName, Result<Arc<RenderMethodDefinition>, TagLoadError>>,
    pub(in crate::app) options: HashMap<TagName, Result<Arc<RenderMethodOption>, TagLoadError>>,
    /// Reach's shader templates, with the chain of templates above them. Each
    /// keeps its raw tag: a new override starts as a copy of the template's
    /// own element.
    pub(in crate::app) templates: HashMap<TagName, Arc<ShaderTemplate>>,
    pub(in crate::app) h2_templates: HashMap<TagName, Result<Arc<H2ShaderTemplate>, TagLoadError>>,
    pub(in crate::app) material_shaders: HashMap<TagName, Result<Arc<MaterialShader>, TagLoadError>>,
    /// The templates asked for that are not in `templates`, by group.
    missing_templates: HashSet<(u32, TagName)>,
    /// The labels of each material shader's parameters, by element.
    parameter_labels: HashMap<TagName, Vec<MaterialParameterLabels>>,
    /// The documentation of the tag's own definition, for its materials.
    docs: Option<Arc<DefDocs>>,
    h2_definitions: Option<&'static H2GridDefinitions>,
    /// The group and game the tag was read as. Not every tag's header says its
    /// group (Halo 5's do not).
    group: Option<u32>,
    game: Option<GameId>,
    /// Why there is nothing in here: reading it panicked.
    failure: Option<String>,
}

/// The tags one grid of a page names itself. `None` where it names none.
enum GridNeeds {
    RenderMethod { definition: String, template: Option<(u32, String)> },
    Halo2 { template: Option<String> },
    Material { shader: Option<String> },
}

impl GridNeeds {
    /// `None` for a render method without a definition, which has no grid.
    fn render_method(method: RenderMethod) -> Option<Self> {
        (!method.definition_path.is_empty()).then(|| Self::RenderMethod {
            definition: method.definition_path,
            template: method.reference.filter(|(_, path)| !path.is_empty()),
        })
    }

    fn material(root: TagStruct<'_>) -> Self {
        Self::Material {
            shader: match named_material_shader(&root) {
                NamedMaterialShader::Named(path) => Some(path),
                NamedMaterialShader::None | NamedMaterialShader::Unresolved(_) => None,
            },
        }
    }
}

/// What the grids of `tag`'s page name: a shader's or material's own grid, or
/// those of the shaders the tag embeds.
fn grid_needs(tag: &TagFile, group: u32, game: Option<GameId>) -> Vec<GridNeeds> {
    let root = tag.root();
    if group == u32::from_be_bytes(*b"mat ") {
        return vec![GridNeeds::material(root)];
    }
    if is_h2ek_shader_family_group(group) {
        return vec![GridNeeds::Halo2 { template: h2_shader_template_reference(H2ShaderFields::SHADER, root) }];
    }
    if !embeds_shader(group, game) {
        return RenderMethod::from_tag(tag).ok().and_then(GridNeeds::render_method).into_iter().collect();
    }
    // Only Halo 2's particle has this field.
    if root.field(H2ShaderFields::PARTICLE.template).is_some() {
        return vec![GridNeeds::Halo2 { template: h2_shader_template_reference(H2ShaderFields::PARTICLE, root) }];
    }
    let mut needs = Vec::new();
    embedded_needs(root, game, &mut needs);
    needs
}

/// What the shaders embedded in `tag_struct` and everything below it name.
fn embedded_needs(tag_struct: TagStruct<'_>, game: Option<GameId>, needs: &mut Vec<GridNeeds>) {
    for field in tag_struct.fields_all() {
        if let Some(nested) = field.as_struct() {
            match embedded_shader_in(nested, game) {
                Some(EmbeddedShader::RenderMethod { .. }) => {
                    needs.extend(RenderMethod::from_struct(&nested).ok().and_then(GridNeeds::render_method));
                }
                Some(EmbeddedShader::Material) => needs.push(GridNeeds::material(nested)),
                Some(EmbeddedShader::Halo2Particle) => {}
                None => embedded_needs(nested, game, needs),
            }
        } else if let Some(block) = field.as_block() {
            for element in block.iter() {
                embedded_needs(element, game, needs);
            }
        } else if let Some(array) = field.as_array() {
            for element in array.iter() {
                embedded_needs(element, game, needs);
            }
        }
    }
}

impl GridForms {
    /// Forms that could not be made, because reading them panicked with `why`.
    fn failed(why: String) -> Self {
        Self { failure: Some(why), ..Self::default() }
    }

    /// Whether everything this state of the tag refers to is in here. False
    /// after an edit of a reference: the page loads again and keeps drawing
    /// the old model.
    pub(in crate::app) fn cover(&self, tag: &TagFile) -> bool {
        self.failure.is_none()
            && grid_needs(tag, self.group.unwrap_or(tag.header.group_tag), self.game).iter().all(|need| self.has(need))
    }

    /// Whether a page of `tag` waits for forms that a load brings.
    pub(in crate::app::editor) fn awaited_by(&self, tag: &TagFile) -> bool {
        self.failure.is_none() && !self.cover(tag)
    }

    fn has(&self, need: &GridNeeds) -> bool {
        match need {
            GridNeeds::RenderMethod { definition, template } => {
                self.definitions.get(&TagName::new(definition)).is_some_and(|definition| {
                    match definition {
                        Ok(definition) => option_paths(definition).all(|path| self.options.contains_key(&TagName::new(path))),
                        Err(_) => true,
                    }
                })
                    && template.as_ref().is_none_or(|(group, path)| self.knows_template(*group, &TagName::new(path)))
            }
            GridNeeds::Halo2 { template } => {
                template.as_ref().is_none_or(|path| self.h2_templates.contains_key(&TagName::new(path)))
            }
            GridNeeds::Material { shader } => {
                shader.as_ref().is_none_or(|path| self.material_shaders.contains_key(&TagName::new(path)))
            }
        }
    }

    fn load(&mut self, tags: &Tags, group: u32, need: GridNeeds) {
        match need {
            GridNeeds::RenderMethod { definition, template } => {
                self.load_definition(tags, &definition);
                if let Some(reference) = template {
                    self.load_templates(tags, reference);
                }
            }
            GridNeeds::Halo2 { template } => {
                self.h2_definitions = Some(h2_read_definitions());
                if let Some(path) = template {
                    self.h2_templates
                        .entry(TagName::new(&path))
                        .or_insert_with(|| tags.runtime((b"stem", path.as_str()), &()));
                }
            }
            GridNeeds::Material { shader } => {
                if self.docs.is_none() {
                    self.docs = definition_docs(tags, group);
                }
                if let Some(path) = shader {
                    self.load_material_shader(tags, &path);
                }
            }
        }
    }

    /// The definition at `path` with its global options and every option of
    /// every category: picking another option builds its rows from here.
    fn load_definition(&mut self, tags: &Tags, path: &str) {
        let name = TagName::new(path);
        if self.definitions.contains_key(&name) {
            return;
        }
        let definition = tags.runtime::<RenderMethodDefinition>((b"rmdf", path), &());
        if let Ok(definition) = &definition {
            for option in option_paths(definition) {
                self.options.entry(TagName::new(option)).or_insert_with(|| tags.runtime((b"rmop", option), &()));
            }
        }
        self.definitions.insert(name, definition);
    }

    /// The template `reference` names, and those above it.
    fn load_templates(&mut self, tags: &Tags, reference: (u32, String)) {
        let mut next = Some(reference);
        while let Some((group, path)) = next.take().filter(|(_, path)| !path.is_empty()) {
            let name = TagName::new(&path);
            if self.knows_template(group, &name) {
                return;
            }
            let template =
                tags.raw((group, path.as_str())).ok().and_then(|handle| ShaderTemplate::new(handle.tag));
            match template {
                Some(template) if !self.templates.contains_key(&name) => {
                    next.clone_from(&template.method().reference);
                    self.templates.insert(name, Arc::new(template));
                }
                // It did not load, or its name is another group's template.
                Some(_) | None => {
                    self.missing_templates.insert((group, name));
                }
            }
        }
    }

    fn knows_template(&self, group: u32, name: &TagName) -> bool {
        self.templates.get(name).is_some_and(|template| template.tag().header.group_tag == group)
            || self.missing_templates.contains(&(group, name.clone()))
    }

    fn load_material_shader(&mut self, tags: &Tags, path: &str) {
        let name = TagName::new(path);
        if self.material_shaders.contains_key(&name) {
            return;
        }
        let shader = tags.runtime::<MaterialShader>((b"mats", path), &());
        if shader.is_ok()
            && let Ok(tag) = tags.raw((b"mats", path))
        {
            self.parameter_labels.insert(name.clone(), material_parameter_labels(&tag));
        }
        self.material_shaders.insert(name, shader);
    }

    /// The render method definition `path` names; `None` for one these forms
    /// were not loaded for.
    pub(super) fn definition(&self, path: &str) -> Option<Result<&Arc<RenderMethodDefinition>, &TagLoadError>> {
        self.definitions.get(&TagName::new(path)).map(Result::as_ref)
    }

    pub(super) fn option(&self, path: &str) -> Option<Result<&Arc<RenderMethodOption>, &TagLoadError>> {
        self.options.get(&TagName::new(path)).map(Result::as_ref)
    }

    /// The Reach shader template of `group` that `path` names, if it loaded.
    pub(super) fn template(&self, group: u32, path: &str) -> Option<&ShaderTemplate> {
        self.templates
            .get(&TagName::new(path))
            .map(|template| &**template)
            .filter(|template| template.tag().header.group_tag == group)
    }

    pub(super) fn h2_template(&self, path: &str) -> Option<Result<&Arc<H2ShaderTemplate>, &TagLoadError>> {
        self.h2_templates.get(&TagName::new(path)).map(Result::as_ref)
    }

    pub(super) fn h2_definitions(&self) -> Option<&'static H2GridDefinitions> {
        self.h2_definitions
    }

    pub(super) fn material_shader(&self, path: &str) -> Option<Result<&Arc<MaterialShader>, &TagLoadError>> {
        self.material_shaders.get(&TagName::new(path)).map(Result::as_ref)
    }

    /// The labels of the parameters of the material shader `path` names, by
    /// element.
    pub(super) fn parameter_labels(&self, path: &str) -> &[MaterialParameterLabels] {
        self.parameter_labels.get(&TagName::new(path)).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The documentation of the tag's definition; `None` where the tag has no
    /// material, or its kit no definitions beside it.
    pub(super) fn docs(&self) -> Option<&DefDocs> {
        self.docs.as_deref()
    }

    pub(super) fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Whether both give every grid the same rows, so that what was built from
    /// one need not be built again from the other.
    fn same(&self, other: &Self) -> bool {
        same_results(&self.definitions, &other.definitions)
            && same_results(&self.options, &other.options)
            && same_results(&self.h2_templates, &other.h2_templates)
            && same_results(&self.material_shaders, &other.material_shaders)
            && self.templates.len() == other.templates.len()
            && self
                .templates
                .iter()
                .all(|(name, template)| other.templates.get(name).is_some_and(|other| template.same_tag(other)))
            && self.missing_templates == other.missing_templates
            && self.parameter_labels == other.parameter_labels
            && self.docs.as_ref().map(Arc::as_ptr) == other.docs.as_ref().map(Arc::as_ptr)
            && self.h2_definitions.is_some() == other.h2_definitions.is_some()
            && self.failure == other.failure
    }
}

fn same_results<T: PartialEq>(
    a: &HashMap<TagName, Result<Arc<T>, TagLoadError>>,
    b: &HashMap<TagName, Result<Arc<T>, TagLoadError>>,
) -> bool {
    a.len() == b.len()
        && a.iter().all(|(name, a)| match (a, b.get(name)) {
            (Ok(a), Some(Ok(b))) => Arc::ptr_eq(a, b) || a == b,
            (Err(a), Some(Err(b))) => a == b,
            (Ok(_), Some(Err(_))) | (Err(_), Some(Ok(_))) | (_, None) => false,
        })
}

/// The options `definition` names: the global ones, then each category's.
pub(super) fn option_paths(definition: &RenderMethodDefinition) -> impl Iterator<Item = &str> {
    std::iter::once(definition.global_options_path.as_str())
        .chain(
            definition
                .categories
                .iter()
                .flat_map(|category| category.options.iter().map(|option| option.option_path.as_str())),
        )
        .filter(|path| !path.is_empty())
}

/// The documentation of `group`'s definition, which keeps the markup (`*`,
/// `!`) a material's own layout has lost. As in the field page, only tags of a
/// loose folder have it.
fn definition_docs(tags: &Tags, group: u32) -> Option<Arc<DefDocs>> {
    /// By definitions folder, game and group. The files stay as they are while
    /// the app runs.
    type Kept = HashMap<(PathBuf, GameId, Arc<str>), Arc<DefDocs>>;
    static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);
    let backend = tags.kit().store().backend();
    let file = backend.tag_file_path(&TagFileName::new(0, "tag", "tag"))?;
    if !file.starts_with(backend.root_directory_path()) {
        return None;
    }
    let at = (tags.kit().definitions_root().to_path_buf(), tags.game()?, tags.group_name(group)?);
    let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner).get(&at).cloned();
    if kept.is_some() {
        return kept;
    }
    let docs = Arc::new(build_def_docs(&at.0, at.1, &at.2));
    Some(KEPT.lock().unwrap_or_else(PoisonError::into_inner).entry(at).or_insert(docs).clone())
}

/// The whole closure: definition, global options, every option of every
/// category, templates, embedded shaders. Worker only. The caller calls
/// `tags.finish()`.
pub(in crate::app) fn load_grid_forms(tags: &Tags, tag: &TagFile, group: u32) -> GridForms {
    let mut forms = GridForms { group: Some(group), game: tags.game(), ..GridForms::default() };
    for need in grid_needs(tag, group, forms.game) {
        forms.load(tags, group, need);
    }
    forms
}

/// Whether pages of this group show a grid.
pub(in crate::app) fn has_shader_grid(group: u32, game: Option<GameId>) -> bool {
    group == u32::from_be_bytes(*b"mat ")
        || is_h2ek_shader_family_group(group)
        || embeds_shader(group, game)
        || bundled_group_hierarchy(game).is_a(group, u32::from_be_bytes(*b"rm  "))
}

/// Whether tags of `group` embed the shader they draw with, by the game's
/// definitions (the structs [`embedded_shader_in`] names).
fn embeds_shader(group: u32, game: Option<GameId>) -> bool {
    let embedding: &[&[u8; 4]] = match game {
        Some(GameId::HaloCe | GameId::HaloCeSpeartest | GameId::CampaignEvolved) => &[],
        Some(GameId::Halo2) => &[b"prt3"],
        Some(GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach) => &[b"beam", b"cntl", b"decs", b"ltvl", b"prt3"],
        Some(GameId::Halo4 | GameId::Halo2Amp) => &[b"decs", b"licn", b"ltvl", b"mdsv", b"prt3", b"trac", b"vmdx"],
        Some(GameId::Halo5) => &[b"decs", b"licn", b"ltvl", b"mdsv", b"prt3", b"trac"],
        None => &[b"beam", b"cntl", b"decs", b"licn", b"ltvl", b"mdsv", b"prt3", b"trac", b"vmdx"],
    };
    embedding.iter().any(|known| u32::from_be_bytes(**known) == group)
}

/// What a page keeps; in `EditorCaches::grids` by tag key.
pub(in crate::app) struct GridInputs {
    pub(in crate::app) forms: Arc<GridForms>,
    /// What the forms were made from.
    pub(in crate::app) reads: TagReadList,
    /// Grows with each new `forms`; part of [`DrawRevision`].
    pub(in crate::app) number: u64,
}

/// How far the forms of one page are.
#[derive(Clone, Copy, Default)]
struct PageLoad {
    /// The document and the [`GridInputs::number`] last compared: nothing to
    /// ask until one of them moves.
    compared: Option<(ContentStamp, u64)>,
    running: bool,
    /// A tag or the document changed while the load ran, which may have read
    /// it before.
    again: bool,
}

/// The loads of one kit's pages, by tag key.
#[derive(Clone, Default)]
struct PageLoads(BTreeMap<String, PageLoad>);

fn page_loads_id(stamp: KitStamp) -> egui::Id {
    egui::Id::unique(("shader_grid_loads", stamp.kit, stamp.generation))
}

fn with_page_load<R>(ctx: &egui::Context, stamp: KitStamp, key: &str, change: impl FnOnce(&mut PageLoad) -> R) -> R {
    let id = page_loads_id(stamp);
    ctx.data_mut(|data| {
        let pages = &mut data.get_temp_mut_or_default::<PageLoads>(id).0;
        match pages.get_mut(key) {
            Some(page) => change(page),
            None => change(pages.entry(key.to_owned()).or_default()),
        }
    })
}

/// The group the page of `doc` is drawn as.
fn page_group(kit: &Kit, key: &str, doc: &TagDocument) -> u32 {
    kit.entry_for_key(key).map_or(doc.tag().header.group_tag, |entry| entry.group_tag)
}

impl Baboon {
    /// Read the grids' forms again whose tags changed. A page that is not
    /// drawn right now has them ready when it is.
    pub(in crate::app) fn shader_grids_changed(&mut self, batch: &ChangeBatch, ctx: &egui::Context) {
        let Some(kit_index) = self.model.kit_index(batch.kit) else { return };
        let changed = batch.changes.iter().any(|change| change.settled && change.parts != ChangedParts::Nothing);
        let kit = &self.model.kits[kit_index];
        let documents = &kit.parsed_tags;
        let id = page_loads_id(KitStamp { kit: kit.id, generation: kit.generation });
        ctx.data_mut(|data| {
            let pages = &mut data.get_temp_mut_or_default::<PageLoads>(id).0;
            pages.retain(|key, page| page.running || documents.contains_key(key));
            for page in pages.values_mut().filter(|page| page.running) {
                page.again |= changed;
            }
        });
        let mut stale = Vec::new();
        for (key, shown) in &mut self.views[batch.kit].caches.grids {
            if batch.concerns(&shown.reads) {
                stale.push(key.clone());
                continue;
            }
            // Only the version is new (a save): the forms are up to date.
            for change in &batch.changes {
                if change.parts == ChangedParts::Nothing && shown.reads.affected_by(change) {
                    shown.reads.set(&change.tag, change.to.clone());
                }
            }
        }
        stale.sort_unstable();
        for key in stale {
            self.load_page_forms(kit_index, &key, ctx);
        }
    }

    /// Starts a load if `grids[key]` is missing or does not cover the
    /// document. Called when a page is about to be drawn; the answer is
    /// `WorkerMessage::GridFormsLoaded`.
    pub(in crate::app) fn ensure_grid_forms(&mut self, kit_index: usize, key: &str, ctx: &egui::Context) {
        let Some(kit) = self.model.kits.get(kit_index) else { return };
        let (Some(source), Some(doc)) = (&kit.source, kit.parsed_tags.get(key)) else { return };
        if !has_shader_grid(page_group(kit, key, doc), source.game) {
            return;
        }
        let shown = self.views[kit.id].caches.grids.get(key);
        let now = (doc.content_stamp(), shown.map_or(0, |shown| shown.number));
        // Compared once, also if a load brings no forms for it: it would be
        // asked for in every frame.
        let stamp = KitStamp { kit: kit.id, generation: kit.generation };
        if with_page_load(ctx, stamp, key, |page| page.compared.replace(now) == Some(now)) {
            return;
        }
        if !shown.is_some_and(|shown| shown.forms.cover(doc.tag())) {
            self.load_page_forms(kit_index, key, ctx);
        }
    }

    /// Load the forms of the page `key` from its document as it is now. While
    /// a load of them runs, the next one waits for it.
    fn load_page_forms(&self, kit_index: usize, key: &str, ctx: &egui::Context) {
        let Some(kit) = self.model.kits.get(kit_index) else { return };
        let (Some(source), Some(doc)) = (&kit.source, kit.parsed_tags.get(key)) else { return };
        let stamp = KitStamp { kit: kit.id, generation: kit.generation };
        let was_running = with_page_load(ctx, stamp, key, |page| {
            page.again = page.running;
            std::mem::replace(&mut page.running, true)
        });
        if was_running {
            return;
        }
        let landed = move |key, forms, reads| WorkerMessage::GridFormsLoaded { stamp, key, forms: Box::new(forms), reads };
        let group = page_group(kit, key, doc);
        let (tag, _) = doc.share();
        let tags = source.tags.clone();
        let (loaded_key, failed_key) = (key.to_owned(), key.to_owned());
        self.spawn_job(
            move || {
                let job = tags.tags();
                let forms = load_grid_forms(&job, &tag, group);
                landed(loaded_key, forms, job.finish())
            },
            move |why| landed(failed_key, GridForms::failed(why), TagReadList::default()),
        );
    }

    /// Takes in what a load of [`Self::ensure_grid_forms`] or
    /// [`Self::shader_grids_changed`] brought.
    pub(in crate::app) fn handle_grid_forms_loaded(
        &mut self,
        stamp: KitStamp,
        key: &str,
        forms: GridForms,
        reads: TagReadList,
        ctx: &egui::Context,
    ) {
        let kit_index =
            self.model.resolve_stamp(stamp).filter(|index| self.model.kits[*index].parsed_tags.contains_key(key));
        let again = with_page_load(ctx, stamp, key, |page| {
            page.running = false;
            // Read from a source the kit no longer has, or for a page closed
            // since: one that is open asks again.
            if kit_index.is_none() {
                page.compared = None;
            }
            std::mem::take(&mut page.again)
        });
        let Some(kit_index) = kit_index else { return };
        let document = &self.model.kits[kit_index].parsed_tags[key];
        if again || forms.awaited_by(document.tag()) {
            self.load_page_forms(kit_index, key, ctx);
            return;
        }
        let content = document.content_stamp();
        let grids = &mut self.views[stamp.kit].caches.grids;
        match grids.get_mut(key) {
            Some(shown) if shown.forms.same(&forms) => shown.reads = reads,
            Some(shown) => *shown = GridInputs { forms: Arc::new(forms), reads, number: shown.number + 1 },
            None => {
                grids.insert(key.to_owned(), GridInputs { forms: Arc::new(forms), reads, number: 1 });
            }
        }
        let number = grids[key].number;
        with_page_load(ctx, stamp, key, |page| page.compared = Some((content, number)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::source::store::loose_tags;

    const SHADER: u32 = u32::from_be_bytes(*b"rmsh");

    /// A Halo 3 shader that names the render method definition `definition`.
    fn shader(definition: &str) -> TagFile {
        let mut tag = TagFile::new(crate::core::test_kits::definitions().join("halo3_mcc/shader.json")).unwrap();
        let path = append_field_path(&render_method_edit_prefix(&tag), "definition");
        crate::core::document::apply::apply_field_edit_in_game(
            &mut tag,
            &path,
            &format!("{definition}.render_method_definition"),
            Some(GameId::Halo3),
        )
        .unwrap();
        tag
    }

    fn load(tag: &TagFile) -> GridForms {
        let root = crate::core::test_kits::unique_temp_path("grid-forms");
        let tags = loose_tags(root, GameId::Halo3, crate::core::test_kits::definitions());
        load_grid_forms(&tags, tag, SHADER)
    }

    /// Forms cover the tag they were loaded for, also where a tag it names is
    /// not there: the page says so rather than asking for it again. A tag that
    /// names another definition is not covered.
    #[test]
    fn forms_cover_what_the_tag_names() {
        let tag = shader("shaders\\missing");
        let forms = load(&tag);
        assert!(forms.definition("Shaders\\Missing").is_some_and(|definition| definition.is_err()));
        assert!(forms.cover(&tag));
        assert!(!forms.cover(&shader("shaders\\other")));
        assert!(!GridForms::default().cover(&tag), "nothing was loaded");
        assert!(!GridForms::failed("no".to_owned()).cover(&tag));
    }

    /// Forms read again that say the same leave the page's grid as it is.
    #[test]
    fn forms_read_again_are_the_same() {
        let tag = shader("shaders\\missing");
        let mut forms = load(&tag);
        assert!(!forms.same(&load(&shader("shaders\\other"))));
        let name = TagName::new("shaders\\missing");
        let definition = || Ok(Arc::new(RenderMethodDefinition { version: 3, ..Default::default() }));
        forms.definitions.insert(name.clone(), definition());
        let mut again = load(&tag);
        assert!(!forms.same(&again), "the definition came");
        again.definitions.insert(name, definition());
        assert!(forms.same(&again));
    }

    /// The groups with a grid: a shader by its ancestry, a material, and what
    /// embeds a shader in that game.
    #[test]
    fn the_groups_that_show_a_grid() {
        let shows = |group: &[u8; 4], game| has_shader_grid(u32::from_be_bytes(*group), Some(game));
        assert!(shows(b"rmsh", GameId::Halo3) && shows(b"shad", GameId::Halo2) && shows(b"mat ", GameId::Halo4));
        assert!(shows(b"prt3", GameId::Halo2) && shows(b"beam", GameId::HaloReach) && shows(b"trac", GameId::Halo2Amp));
        assert!(!shows(b"prt3", GameId::HaloCe) && !shows(b"beam", GameId::Halo4) && !shows(b"weap", GameId::Halo3));
    }
}

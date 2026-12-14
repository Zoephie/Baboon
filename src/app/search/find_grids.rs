//! Find in shader grids: a walk of a tag's fields leaves a
//! [`FindTargetKind::GridPlaceholder`] where the page draws a shader grid (a shader
//! page's own, or a shader the tag embeds), and the search finishes here, on the UI
//! thread, where the grids are built and remembered for drawing. Each placeholder
//! becomes the matches in the texts its grid paints ([`visit_shader_grid_texts`]); a
//! grid that cannot be built shows its fields instead, so those are searched.

use super::*;
use crate::app::editor::{
    DrawRevision, EmbeddedShader, GRID_SEGMENT, GridBuild, H2ShaderFields, OpenDocuments, OpenTags, ShaderEditorModel,
    embedded_grid_model, embedded_shader_in, page_grid_model, row_value_text, shader_grid_find_root,
    shader_grid_row_at, shader_row_replace_ops, visit_shader_grid_texts,
};

impl Baboon {
    /// `occurrences` with each grid placeholder in the active kit replaced by its grid's
    /// matches for the query as it stands. A placeholder for a tag that is not open
    /// (none should reach here) is dropped.
    pub(in crate::app) fn search_find_grids(&mut self, occurrences: Vec<FindOccurrence>) -> Vec<FindOccurrence> {
        if !occurrences.iter().any(|hit| hit.kind == FindTargetKind::GridPlaceholder) {
            return occurrences;
        }
        let mut out = Vec::with_capacity(occurrences.len());
        // The field walk of the last tag a grid fell back to: a tag's placeholders
        // come together, and each failing grid needs only its part of one walk.
        let mut walked = None;
        for hit in occurrences {
            if hit.kind == FindTargetKind::GridPlaceholder {
                self.search_find_grid(&hit, &mut walked, &mut out);
            } else {
                out.push(hit);
            }
        }
        out
    }

    /// The matches in the grid `placeholder` stands for, appended to `out`. Where the
    /// grid doesn't build, the fields under it are searched, from `walked` when it holds
    /// this tag's walk.
    fn search_find_grid(
        &mut self,
        placeholder: &FindOccurrence,
        walked: &mut Option<(String, Vec<FindOccurrence>)>,
        out: &mut Vec<FindOccurrence>,
    ) {
        let path = placeholder.field_path.as_str();
        let which = match &*placeholder.text {
            GridPlaceholder::PAGE => GridAt::Page,
            GridPlaceholder::STRUCT => GridAt::Struct,
            GridPlaceholder::H2_TEMPLATE | GridPlaceholder::H2_PARAMETERS => GridAt::H2Particle,
            _ => return,
        };
        let expert_mode = self.model.prefs.expert_mode;
        match self.find_grid_model(&placeholder.tag_key, which, path) {
            // The template's row draws the grid, which shows the parameters too.
            Some(_) if &*placeholder.text == GridPlaceholder::H2_PARAMETERS => {}
            Some((model, at)) => collect_grid_occurrences(
                &model,
                &crate::app::editor::shader_grid_find_root(at),
                &placeholder.tag_key,
                (&self.search.find.query, expert_mode),
                out,
            ),
            None if walked.as_ref().is_some_and(|(key, _)| *key == placeholder.tag_key) => {
                let found = walked.as_ref().map_or(&[][..], |(_, found)| found.as_slice());
                out.extend(found.iter().filter(|hit| under_path(hit, path)).cloned());
            }
            None => {
                // The page shows the fields: search them, those at or under the placeholder.
                let kit_index = self.model.active;
                let Some(entry) = self.model.entry_for_key(&placeholder.tag_key).cloned() else { return };
                let docs = self.def_docs_for_entry(kit_index, &entry);
                let query = &self.search.find.query;
                let kit = &self.model.kits[kit_index];
                let Some(doc) = kit.parsed_tags.get(&placeholder.tag_key) else { return };
                let source = kit.source.as_ref();
                let labels = FindLabels {
                    definitions_root: source.and_then(|source| source.source.definitions_root()),
                    game: source.and_then(|source| source.game),
                    grids: false,
                };
                let search = FindSearch {
                    query: &query.text,
                    look_in: query.look_in,
                    match_case: query.match_case,
                    whole_word: query.whole_word,
                    expert_mode,
                    limit: None,
                };
                let found = collect_find_occurrences(
                    FindSource {
                        tag: doc.tag(),
                        tag_key: &placeholder.tag_key,
                        names: &kit.names,
                        docs: docs.as_deref(),
                        labels: Some(labels),
                    },
                    &search,
                );
                out.extend(found.iter().filter(|hit| under_path(hit, path)).cloned());
                *walked = Some((placeholder.tag_key.clone(), found));
            }
        }
    }

    /// The grid the open tag `tag_key` in the active kit draws `which` way at `path`, and
    /// the path its texts are found under (see [`shader_grid_find_root`]); `None` where
    /// the page shows fields there instead. Built once for drawing and Find both.
    fn find_grid_model<'p>(
        &mut self,
        tag_key: &str,
        which: GridAt,
        path: &'p str,
    ) -> Option<(std::sync::Arc<ShaderEditorModel>, &'p str)> {
        let kit_index = self.model.active;
        let entry = self.model.entry_for_key(tag_key).cloned()?;
        let docs = self.def_docs_for_entry(kit_index, &entry);
        let kit = &self.model.kits[kit_index];
        let doc = kit.parsed_tags.get(tag_key)?;
        let tag = doc.tag();
        let source = kit.source.as_ref();
        let game = source.and_then(|source| source.game);
        let caches = &mut self.views[kit.id].caches;
        let revision = DrawRevision::of(kit, caches.render_method_epoch, doc);
        let open_documents = source.and_then(|source| match &source.source {
            TagSource::LooseFolder { root, .. } => Some(OpenDocuments { documents: &kit.parsed_tags, root: root.as_path() }),
            _ => None,
        });
        let build = GridBuild {
            models: &mut caches.shader_models,
            render_methods: &mut caches.render_methods,
            tag_key,
            revision,
            tag,
            source: source.map(|source| &source.source),
            names: &kit.names,
            open_tags: open_documents.as_ref().map(|open| open as &dyn OpenTags),
            docs: docs.as_deref(),
        };
        match which {
            GridAt::Page => page_grid_model(build, &entry).0.map(|model| (model, "")),
            GridAt::Struct => tag
                .root()
                .field_path(path)
                .and_then(|field| field.as_struct())
                .and_then(|embedded| embedded_shader_in(embedded, game))
                .and_then(|shader| embedded_grid_model(build, path, shader))
                .map(|model| (model, path)),
            GridAt::H2Particle => {
                let at = H2ShaderFields::PARTICLE.template;
                embedded_grid_model(build, at, EmbeddedShader::Halo2Particle).map(|model| (model, at))
            }
        }
    }

    /// The edit replacing `group`'s matches (all in one grid row, `group[0]`'s) with
    /// `replacement`, as typing the result into the row's box would: Replace's half of a
    /// grid match. Refused where the row has changed since the search
    /// or Replace leaves it alone (see [`shader_row_replace_ops`]).
    pub(super) fn grid_replace_ops(
        &mut self,
        group: &[FindOccurrence],
        replacement: &str,
    ) -> Result<crate::core::document::apply::DeferredOps, String> {
        let hit = &group[0];
        let path = hit.field_path.as_str();
        let root = if path.starts_with(&format!("{GRID_SEGMENT}/")) {
            ""
        } else {
            path.split_once(&format!("/{GRID_SEGMENT}/")).ok_or("The match is not in a shader grid.")?.0
        };
        let which = if root.is_empty() {
            GridAt::Page
        } else if root == H2ShaderFields::PARTICLE.template {
            GridAt::H2Particle
        } else {
            GridAt::Struct
        };
        let (model, at) = self.find_grid_model(&hit.tag_key, which, root).ok_or("The shader grid no longer builds.")?;
        let expert_mode = self.model.prefs.expert_mode;
        let changed = "Search results changed. Run Find again.";
        let row = shader_grid_row_at(&model, expert_mode, &shader_grid_find_root(at), &hit.field_path).ok_or(changed)?;
        let current = row_value_text(row).ok_or(changed)?;
        if *current != *hit.text {
            return Err(changed.to_owned());
        }
        let input = super::replace::replace_ranges(current, group, replacement)?;
        let structure_locked = self
            .model
            .kits[self.model.active]
            .parsed_tags
            .get(&hit.tag_key)
            .is_some_and(|doc| doc.tag().is_halo5());
        shader_row_replace_ops(row, &input, structure_locked).ok_or_else(|| "This value can't be replaced.".to_owned())?
    }
}

/// Which grid a page draws where Find met it.
#[derive(Clone, Copy)]
enum GridAt {
    /// The shader or material page's own.
    Page,
    /// A shader the tag embeds in a struct (a render method or material).
    Struct,
    /// A Halo 2 particle's template and parameters.
    H2Particle,
}

/// Whether `hit` is at or under the field `path` (the whole tag for an empty path).
fn under_path(hit: &FindOccurrence, path: &str) -> bool {
    path.is_empty()
        || hit.field_path.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The matches for `query` in the texts `model`'s grid paints, its texts found under
/// `root`, in the order the grid paints them. Look In picks what is searched as it does
/// in the field tree: row, category and flag names with Field Names, the values shown
/// and options chosen with Field Values, section headings with Blocks.
pub(in crate::app) fn collect_grid_occurrences(
    model: &ShaderEditorModel,
    root: &str,
    tag_key: &str,
    (query, expert_mode): (&FindQuery, bool),
    out: &mut Vec<FindOccurrence>,
) {
    visit_shader_grid_texts(model, expert_mode, |place, kind, text| {
        let wanted = match kind {
            FindTargetKind::Block => query.look_in.includes_blocks(),
            FindTargetKind::Label => query.look_in.includes_field_names(),
            _ => query.look_in.includes_values(),
        };
        if !wanted {
            return;
        }
        let mut path: Option<String> = None;
        let mut shared: Option<std::sync::Arc<str>> = None;
        for range in find_text_matches(text, &query.text, query.match_case, query.whole_word) {
            out.push(FindOccurrence {
                tag_key: tag_key.to_owned(),
                field_path: path.get_or_insert_with(|| place.path(root)).clone(),
                kind,
                text: shared.get_or_insert_with(|| text.into()).clone(),
                range,
            });
        }
    });
}

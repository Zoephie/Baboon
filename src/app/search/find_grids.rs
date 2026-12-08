//! Find in shader grids: a walk of a tag's fields leaves a
//! [`FindTargetKind::GridPlaceholder`] where the page draws a shader grid (a shader
//! page's own, or a shader the tag embeds), and the search finishes here, on the UI
//! thread, where the grids are built and remembered for drawing. Each placeholder
//! becomes the matches in the texts its grid paints ([`visit_shader_grid_texts`]); a
//! grid that cannot be built shows its fields instead, so those are searched.

use super::*;
use crate::app::editor::{
    DrawRevision, EmbeddedShader, GridBuild, H2ShaderFields, OpenDocuments, OpenTags, ShaderEditorModel,
    embedded_grid_model, embedded_shader_in, page_grid_model, visit_shader_grid_texts,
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
        for hit in occurrences {
            if hit.kind == FindTargetKind::GridPlaceholder {
                self.search_find_grid(&hit, &mut out);
            } else {
                out.push(hit);
            }
        }
        out
    }

    /// The matches in the grid `placeholder` stands for, appended to `out`.
    fn search_find_grid(&mut self, placeholder: &FindOccurrence, out: &mut Vec<FindOccurrence>) {
        let kit_index = self.model.active;
        let Some(entry) = self.model.entry_for_key(&placeholder.tag_key).cloned() else { return };
        let docs = self.def_docs_for_entry(kit_index, &entry);
        let query = &self.search.find.query;
        let expert_mode = self.model.prefs.expert_mode;
        let kit = &self.model.kits[kit_index];
        let Some(doc) = kit.parsed_tags.get(&placeholder.tag_key) else { return };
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
            tag_key: &placeholder.tag_key,
            revision,
            tag,
            source: source.map(|source| &source.source),
            names: &kit.names,
            open_tags: open_documents.as_ref().map(|open| open as &dyn OpenTags),
            docs: docs.as_deref(),
        };
        let path = placeholder.field_path.as_str();
        // The grid and where its texts are found, or `None` where the page shows fields.
        let grid: Option<(std::sync::Arc<ShaderEditorModel>, &str)> = match &*placeholder.text {
            GridPlaceholder::PAGE => page_grid_model(build, &entry).0.map(|model| (model, "")),
            GridPlaceholder::STRUCT => tag
                .root()
                .field_path(path)
                .and_then(|field| field.as_struct())
                .and_then(|embedded| embedded_shader_in(embedded, game))
                .and_then(|shader| embedded_grid_model(build, path, shader))
                .map(|model| (model, path)),
            GridPlaceholder::H2_TEMPLATE | GridPlaceholder::H2_PARAMETERS => {
                let at = H2ShaderFields::PARTICLE.template;
                match embedded_grid_model(build, at, EmbeddedShader::Halo2Particle) {
                    // The template's row draws the grid, which shows the parameters too.
                    Some(_) if &*placeholder.text == GridPlaceholder::H2_PARAMETERS => return,
                    Some(model) => Some((model, at)),
                    None => None,
                }
            }
            _ => None,
        };
        match grid {
            Some((model, at)) => collect_grid_occurrences(
                &model,
                &crate::app::editor::shader_grid_find_root(at),
                &placeholder.tag_key,
                (query, expert_mode),
                out,
            ),
            None => {
                // The page shows the fields: search them, those at or under the placeholder.
                let labels = FindLabels {
                    definitions_root: source.and_then(|source| source.source.definitions_root()),
                    game,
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
                    FindSource { tag, tag_key: &placeholder.tag_key, names: &kit.names, docs: docs.as_deref(), labels: Some(labels) },
                    &search,
                );
                out.extend(found.into_iter().filter(|hit| {
                    path.is_empty()
                        || hit.field_path.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                }));
            }
        }
    }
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

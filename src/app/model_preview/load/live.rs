//! The Material Editor's edits, drawn as they are made: when a shader the
//! preview's editor holds changes, its materials alone are resolved again
//! from the document, on a worker, and swapped in. A load of the whole model
//! (seconds, for a Spartan) is never what an edit costs.
//!
//! The textures that come back share every image the materials before them
//! had (the resolve's caches live across these resolves, and the materials
//! not edited are the same ones), so the renderer uploads only what the edit
//! changed (`TexturePool`).

use super::super::super::Baboon;
use super::super::material_editor::{DrawnFrom, editor_materials};
use super::super::materials::{MaterialEdit, MaterialTextures, resolve_caches, resolve_model_materials};
use super::super::{KitStamp, WorkerMessage, egui, spawn_worker};
use std::sync::{Arc, Mutex};

impl Baboon {
    /// Start resolving again the materials of a shader the preview of `key`
    /// holds, if one has changed since its materials were resolved. One at a
    /// time; cheap to call every frame.
    pub(in crate::app) fn maybe_request_material_resolve(
        &mut self,
        kit_index: usize,
        key: &str,
        ctx: &egui::Context,
    ) -> bool {
        self.drop_stale_draft(kit_index, key);
        self.reload_for_render_model(kit_index, key);
        let kit = &self.model.kits[kit_index];
        let Some(state) = self.views[kit.id].caches.model_previews.get(key) else {
            return false;
        };
        let live = &state.material_live;
        if live.in_flight || live.documents.is_empty() || state.textures_pending || state.needs_preview_load(key) {
            return false;
        }
        let Some(Ok(data)) = state.data.as_ref() else {
            return false;
        };
        let Some(textures) = data.textures.clone() else {
            return false;
        };
        // The first held document whose document is not what was drawn.
        let mut clean = Vec::new();
        let mut changed = None;
        for (material, document) in &live.documents {
            let Ok(document) = document else { continue };
            let held = kit.held_documents.get(document).is_some_and(|holders| holders.contains(key));
            if !held || kit.loading_tags.contains(document) {
                continue;
            }
            let now = kit.parsed_tags.get(document);
            let draft = live.draft.as_ref().filter(|draft| &draft.document == document && now.is_some());
            let wanted = DrawnFrom {
                stamp: now.map(|document| document.content_stamp()),
                draft: draft.map_or(0, |draft| draft.seq),
            };
            match live.drawn.get(document) {
                Some(drawn) if *drawn == wanted => {}
                // Drawn from its file, which a clean document is.
                None if draft.is_none() && now.is_some_and(|document| !document.dirty.is_set()) => {
                    clean.push((document.clone(), wanted))
                }
                _ => {
                    if changed.is_none() {
                        changed = Some((material.clone(), document.clone(), wanted, draft.map(|draft| draft.ops.clone())));
                    }
                }
            }
        }
        let Some((material, document, stamp, draft)) = changed else {
            if !clean.is_empty()
                && let Some(state) = self.views[kit.id].caches.model_previews.get_mut(key)
            {
                state.material_live.drawn.extend(clean);
            }
            return false;
        };
        let Some(indices) = editor_materials(&data.preview)
            .into_iter()
            .find(|listed| listed.key == material)
            .map(|listed| listed.indices)
        else {
            return false;
        };
        let Some(source) = kit.source.as_ref().map(|source| source.source.clone()) else {
            return false;
        };
        let kit_root = kit.source.as_ref().and_then(|source| source.kit_layout()).map(|layout| layout.root);
        // A clean document is its file; edits go to the worker as bytes, and
        // a picker's draft as the edits to make over them.
        let bytes = kit
            .parsed_tags
            .get(&document)
            .filter(|document| document.dirty.is_set() || draft.is_some())
            .map(|document| document.tag.write_to_bytes().map_err(|error| error.to_string()));
        let group = material.group;
        let preview = Arc::clone(&data.preview);
        let textures_id = data.textures_id;
        let game_shaders = data.textures_game_shaders;
        let reads = state.reads.clone();
        let stamp_of_kit = KitStamp { kit: kit.id, generation: kit.generation };
        let kit_id = kit.id;
        let state = self.views[kit_id].caches.model_previews.get_mut(key).expect("checked above");
        let caches = match &state.material_live.caches {
            Some((basis, caches)) if *basis == data_basis(state) => Arc::clone(caches),
            _ => {
                let caches = Arc::new(Mutex::new(resolve_caches(&source)));
                state.material_live.caches = Some((data_basis(state), Arc::clone(&caches)));
                caches
            }
        };
        state.material_live.in_flight = true;
        let (key, panic_key, panic_document) = (key.to_owned(), key.to_owned(), document.clone());
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let _recording = crate::core::source::reads::record_reads(&reads);
                let definitions_root = source
                    .definitions_root()
                    .map_or_else(crate::core::bundled::locate_definitions_root, std::path::Path::to_path_buf);
                let shader = match edited_shader(bytes, draft, source.game(), &definitions_root, group) {
                    Ok(shader) => shader,
                    // Not drawn from the file in its place: that would show
                    // the saved shader as though it were the edit.
                    Err(error) => {
                        return WorkerMessage::MaterialsResolved {
                            stamp: stamp_of_kit,
                            key,
                            textures_id,
                            document,
                            drawn: stamp,
                            textures: Err(error),
                        };
                    }
                };
                let mut caches = caches.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let textures = resolve_model_materials(
                    &source,
                    kit_root,
                    &preview.materials,
                    MaterialEdit {
                        previous: &textures,
                        indices: &indices,
                        shader: shader.as_ref(),
                    },
                    game_shaders,
                    &mut caches,
                );
                WorkerMessage::MaterialsResolved {
                    stamp: stamp_of_kit,
                    key,
                    textures_id,
                    document,
                    drawn: stamp,
                    textures: Ok(textures),
                }
            },
            move |panic| WorkerMessage::MaterialsResolved {
                stamp: stamp_of_kit,
                key: panic_key,
                textures_id,
                document: panic_document,
                drawn: stamp,
                textures: Err(format!("resolving it crashed: {panic}")),
            },
        );
        true
    }

    /// Load the preview of `key` again when the render model its Material
    /// Editor switches shaders in has changed: a slot given another shader
    /// is the model's own, as Refresh Model would read it.
    fn reload_for_render_model(&mut self, kit_index: usize, key: &str) {
        let kit = &self.model.kits[kit_index];
        let Some(state) = self.views[kit.id].caches.model_previews.get(key) else { return };
        let Some(model) = &state.material_live.render_model else { return };
        let Ok(document) = &model.key else { return };
        if kit.loading_tags.contains(document) {
            return;
        }
        let now = kit.parsed_tags.get(document).map(|document| document.content_stamp());
        let changed = model.drawn.is_some_and(|drawn| drawn != now);
        let kit_id = kit.id;
        let Some(state) = self.views[kit_id].caches.model_previews.get_mut(key) else { return };
        if let Some(model) = state.material_live.render_model.as_mut() {
            model.drawn = Some(now);
        }
        if changed {
            state.invalidate_load();
        }
    }

    /// Drop the draft of the preview of `key` when the picker that made it
    /// is gone (another took its place before it could say so) or its
    /// document's layout has moved since it opened.
    fn drop_stale_draft(&mut self, kit_index: usize, key: &str) {
        use crate::app::editor::{ColorPopupWindow, FunctionPopupWindow};
        // A live function editor's colour from a picker another replaced: that
        // picker never said it stopped, and the editor's draft would keep a
        // colour OK does not write.
        let tentative_from = self
            .dialogs
            .get::<FunctionPopupWindow>()
            .and_then(|window| window.popup.as_ref()?.tentative_from);
        if let Some(from) = tentative_from
            && !self.dialogs.any::<ColorPopupWindow>(|window| window.live.as_ref().is_some_and(|live| live.draft_id == from))
            && let Some(popup) = self.dialogs.get_mut::<FunctionPopupWindow>().and_then(|window| window.popup.as_mut())
        {
            popup.set_tentative_color(None);
        }
        let kit = &self.model.kits[kit_index];
        let Some(state) = self.views[kit.id].caches.model_previews.get(key) else { return };
        let Some(draft) = &state.material_live.draft else { return };
        let id = draft.draft_id;
        let open = self.dialogs.any::<ColorPopupWindow>(|window| window.live.as_ref().is_some_and(|live| live.draft_id == id))
            || self.dialogs.any::<FunctionPopupWindow>(|window| window.live.as_ref().is_some_and(|live| live.draft_id == id));
        let layout = kit.parsed_tags.get(&draft.document).map(|document| document.layout_stamp());
        let moved = draft.layout_stamp.is_some_and(|stamp| Some(stamp) != layout);
        if !open || moved {
            let kit_id = kit.id;
            if let Some(state) = self.views[kit_id].caches.model_previews.get_mut(key) {
                state.material_live.draft = None;
            }
        }
    }

    /// Applies `WorkerMessage::MaterialsResolved`: the materials of
    /// `document`'s shader, resolved from it as `drawn` says, in place of
    /// those drawn, unless the model loaded again meanwhile. An error says
    /// why the edit could not be drawn, as a note on the preview.
    pub(in crate::app) fn handle_materials_resolved(
        &mut self,
        stamp: KitStamp,
        key: &str,
        textures_id: u64,
        document: String,
        drawn: DrawnFrom,
        textures: Result<Vec<MaterialTextures>, String>,
    ) -> bool {
        let Some(kit_index) = self.model.resolve_kit(stamp.kit) else {
            return true;
        };
        let stale = self.model.resolve_stamp(stamp).is_none();
        let Some(state) = self.views[self.model.kits[kit_index].id].caches.model_previews.get_mut(key) else {
            return true;
        };
        state.material_live.in_flight = false;
        let Some(Ok(data)) = state.data.as_mut() else {
            return true;
        };
        if stale || data.textures_id != textures_id {
            return true;
        }
        // A resolve that failed leaves the materials as they were, noted as
        // drawn so it isn't tried again until the shader changes, and says
        // why in one note per shader, kept while its edit cannot be drawn.
        let prefix = undrawn_note_prefix(&document);
        data.notes.retain(|note| !note.starts_with(&prefix));
        match textures {
            Ok(textures) => {
                let game_shaders = data.textures_game_shaders;
                data.set_textures(textures, game_shaders);
            }
            Err(error) => data.notes.push(format!("{prefix}{error}")),
        }
        state.material_live.drawn.insert(document, drawn);
        true
    }
}

/// How a note that `document`'s edit is not drawn begins.
fn undrawn_note_prefix(document: &str) -> String {
    format!("The Material Editor's edit to {document} is not drawn: ")
}

/// The shader a live resolve draws with: the editor's document read back
/// from `bytes`, with `draft`'s edits made on a copy, as OK will make them on
/// the document. `Ok(None)` for a clean document, drawn from its file. `Err`
/// says why the edit cannot be drawn: the document would not write or read
/// back, or the draft's edits were refused.
fn edited_shader(
    bytes: Option<Result<Vec<u8>, String>>,
    draft: Option<crate::core::document::apply::DeferredOps>,
    game: Option<crate::core::game::GameId>,
    definitions_root: &std::path::Path,
    group: u32,
) -> Result<Option<Arc<blam_tags::TagFile>>, String> {
    let Some(bytes) = bytes else { return Ok(None) };
    let bytes = bytes.map_err(|error| format!("it would not write: {error}"))?;
    let tag = crate::core::source::read_tag_from_bytes(&bytes, game, Some(definitions_root), group)
        .map_err(|error| format!("it would not read back: {error}"))?;
    let Some(ops) = draft else { return Ok(Some(Arc::new(tag))) };
    let mut copy = crate::core::document::TagDocument::clean(tag);
    // The same game the tag was read with, so a reference the preview drafts
    // resolves to the group OK will write.
    let applied = crate::core::document::apply::apply_deferred_ops(&mut copy, ops, "Material Editor preview", game);
    let refused: Vec<String> = applied
        .outcomes
        .iter()
        .filter_map(|outcome| outcome.result.as_ref().err().map(|error| format!("{}: {error}", outcome.path)))
        .collect();
    if !refused.is_empty() {
        return Err(format!("its edits were refused ({})", refused.join("; ")));
    }
    Ok(Some(Arc::new(copy.tag)))
}

/// What the editor's caches belong to: the load the drawn textures came
/// from. A new load starts them over.
fn data_basis(state: &super::super::ModelPreviewState) -> u64 {
    match &state.data {
        Some(Ok(data)) => data.geometry_id,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::edited_shader;

    /// A clean document is drawn from its file; an edited one that will not
    /// write or read back is an error, never the file in its place.
    #[test]
    fn an_edit_that_will_not_read_back_is_an_error_not_the_saved_shader() {
        let definitions = crate::core::bundled::locate_definitions_root();
        assert!(matches!(edited_shader(None, None, None, &definitions, 0), Ok(None)));
        let unwritten = edited_shader(Some(Err("disk full".to_owned())), None, None, &definitions, 0);
        assert!(unwritten.is_err_and(|error| error.contains("disk full")));
        let garbage = edited_shader(Some(Ok(vec![0xAB; 16])), None, None, &definitions, u32::from_be_bytes(*b"rmsh"));
        assert!(garbage.is_err_and(|error| error.contains("read back")));
    }
}

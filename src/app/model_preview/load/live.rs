//! A value on its way into a tag, for the previews: what a text box, a color
//! or function window would write now ([`LiveDraft`]).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use blam_tags::{ChangeCause, ChangedParts, OpenTag, TagChange, TagKey, TagVersion};
use eframe::egui;

use super::changes::Sessions;
use super::jobs::note_tab_changes;
use crate::app::model_preview::state::PreviewTab;
use crate::app::{Baboon, GameId};
use crate::core::document::{PARTS_LIMIT, TagDocument};
use crate::core::document::apply::{DeferredOps, apply_ops_to_tag};
use crate::core::source::store::tag_key;

/// The newest state of an editing session (text being typed, a color or
/// function window held open) that is not in the document yet. Never an undo
/// step: [`Baboon::previews_draft`](crate::app::Baboon::previews_draft) lays
/// it over a copy, and the document, search and save never see it.
#[derive(Clone)]
pub(in crate::app) struct LiveDraft {
    pub(in crate::app) tag: TagKey,
    /// One number per session.
    pub(in crate::app) session: u64,
    /// All of the session's edits, on the document as it stands, so a lost
    /// draft costs nothing. `None`: Escape, or the text no longer parses.
    pub(in crate::app) ops: Option<Arc<DeferredOps>>,
}

impl Baboon {
    pub(in crate::app) fn previews_draft(&mut self, draft: &LiveDraft, ctx: &egui::Context) {
        let unsaved = self.model.prefs.viewport.unsaved_edits;
        for kit in &self.model.kits {
            let Some(source) = kit.source.as_ref().filter(|source| source.tags.store().id() == draft.tag.store) else { continue };
            let document = kit.parsed_tags.iter().find(|(key, _)| {
                kit.entry_for_key(key).is_some_and(|entry| tag_key(&source.tags, entry) == draft.tag)
            });
            let held = document.and_then(|(edited, _)| kit.held_documents.get(edited));
            for (key, tab) in &mut self.views[kit.id].caches.model_previews {
                let Some(entry) = kit.entry_for_key(key) else { continue };
                let own = tag_key(&source.tags, entry);
                let shows = unsaved || own == draft.tag || held.is_some_and(|holders| holders.contains(key));
                let change = match document {
                    Some((_, document)) => draft_for_page(tab, draft, document, source.game, shows),
                    None if draft.ops.is_none() => close_draft(tab, &draft.tag),
                    None => None,
                };
                if let Some(change) = change {
                    note_tab_changes(tab, &own, &[change]);
                }
            }
        }
        self.start_visible_refreshes(ctx);
    }

    pub(in crate::app) fn previews_unsaved_edits_switched(&mut self, ctx: &egui::Context) {
        let unsaved = self.model.prefs.viewport.unsaved_edits;
        for kit in &self.model.kits {
            let Some(source) = &kit.source else { continue };
            let documents: Vec<_> = kit.parsed_tags.iter().filter_map(|(key, document)| {
                Some((tag_key(&source.tags, kit.entry_for_key(key)?), key, document))
            }).collect();
            for (key, tab) in &mut self.views[kit.id].caches.model_previews {
                let Some(entry) = kit.entry_for_key(key) else { continue };
                let own = tag_key(&source.tags, entry);
                for (tag, edited, document) in &documents {
                    if tag == &own || kit.held_documents.get(*edited).is_some_and(|holders| holders.contains(key)) {
                        continue;
                    }
                    follow_document(tab, &own, tag, document, unsaved);
                }
            }
        }
        self.start_visible_refreshes(ctx);
    }
}

fn close_draft(tab: &mut PreviewTab, tag: &TagKey) -> Option<TagChange> {
    let shown = tab.changes.drafts().iter().find(|(drafted, _)| drafted == tag).map(|(_, draft)| draft.version.clone());
    tab.changes.set_sessions(tag, None);
    tab.changes.set_draft(tag, None);
    Some(TagChange {
        tag: tag.clone(),
        from: shown?,
        to: TagVersion::Missing,
        parts: ChangedParts::Whole,
        cause: ChangeCause::Close,
        settled: true,
    })
}

fn draft_for_page(
    tab: &mut PreviewTab,
    draft: &LiveDraft,
    document: &TagDocument,
    game: Option<GameId>,
    shows: bool,
) -> Option<TagChange> {
    let version = document.version();
    let mut sessions = tab.changes.sessions().get(&draft.tag)
        .filter(|previous| previous.over.same(&version))
        .cloned()
        .unwrap_or_else(|| Sessions { ops: BTreeMap::new(), over: version });
    match &draft.ops {
        Some(ops) => { sessions.ops.insert(draft.session, Arc::clone(ops)); }
        None => {
            sessions.ops.remove(&draft.session);
        }
    }
    let old = tab.changes.draft_of(&draft.tag).cloned();
    let new = make_draft(&sessions, document, game);
    tab.changes.set_sessions(&draft.tag, (!sessions.ops.is_empty()).then_some(sessions));
    tab.changes.put_draft(&draft.tag, new.clone(), shows);
    if !shows || (old.is_none() && new.is_none()) {
        return None;
    }
    let same = || OpenTag { tag: document.share().0, version: document.version() };
    let old = old.unwrap_or_else(same);
    let new = new.unwrap_or_else(same);
    Some(TagChange {
        tag: draft.tag.clone(),
        from: old.version,
        to: new.version,
        parts: ChangedParts::between(&old.tag, &new.tag, PARTS_LIMIT),
        cause: ChangeCause::Edit,
        settled: false,
    })
}

fn make_draft(sessions: &Sessions, document: &TagDocument, game: Option<GameId>) -> Option<OpenTag> {
    if sessions.ops.is_empty() {
        return None;
    }
    let mut tag = document.share().0;
    for ops in sessions.ops.values() {
        apply_ops_to_tag(Arc::make_mut(&mut tag), DeferredOps::clone(ops), game).ok()?;
    }
    if ChangedParts::between(document.tag(), &tag, PARTS_LIMIT) == ChangedParts::Nothing {
        return None;
    }
    // Drafts are private documents; their versions must never alias a committed document or an earlier value.
    static DRAFTS: AtomicU64 = AtomicU64::new(0);
    let revision = DRAFTS.fetch_add(1, Ordering::Relaxed);
    Some(OpenTag { tag, version: TagVersion::Document { id: u64::MAX, revision } })
}

/// The registry now has a committed state. A matching draft only changes the version.
pub(super) fn committed_for_page(
    tab: &mut PreviewTab,
    change: &TagChange,
    document: Option<&TagDocument>,
    game: Option<GameId>,
) -> TagChange {
    let Some(old) = tab.changes.draft_of(&change.tag).cloned() else { return change.clone() };
    let shows = tab.changes.drafts().iter().any(|(tag, _)| tag == &change.tag);
    let mut new = None;
    if let Some(document) = document {
        let same = ChangedParts::between(&old.tag, document.tag(), PARTS_LIMIT) == ChangedParts::Nothing;
        if !same && !matches!(change.cause, ChangeCause::Undo | ChangeCause::Rename | ChangeCause::Delete)
            && let Some(sessions) = tab.changes.sessions().get(&change.tag)
        {
            let mut sessions = sessions.clone();
            sessions.over = document.version();
            new = make_draft(&sessions, document, game);
            tab.changes.set_sessions(&change.tag, Some(sessions));
        } else {
            tab.changes.set_sessions(&change.tag, None);
        }
    } else {
        tab.changes.set_sessions(&change.tag, None);
    }
    tab.changes.put_draft(&change.tag, new.clone(), shows);
    if !shows {
        return change.clone();
    }
    let comparison = new.as_ref().map(|new| &*new.tag).or_else(|| document.map(TagDocument::tag));
    let parts = comparison.map_or(ChangedParts::Whole, |tag| ChangedParts::between(&old.tag, tag, PARTS_LIMIT));
    TagChange {
        from: old.version,
        to: new.map_or_else(|| change.to.clone(), |new| new.version),
        parts,
        ..change.clone()
    }
}

pub(super) fn follow_document(tab: &mut PreviewTab, own: &TagKey, tag: &TagKey, document: &TagDocument, shows: bool) {
    let draft = tab.changes.draft_of(tag).cloned();
    let edited = draft.as_ref().map_or_else(|| document.version(), |draft| draft.version.clone());
    let stored = document.stored().clone();
    tab.changes.put_draft(tag, draft, shows);
    if edited.same(&stored) {
        return;
    }
    let (from, to) = if shows { (stored, edited) } else { (edited, stored) };
    let change = TagChange { tag: tag.clone(), from, to, parts: ChangedParts::Whole, cause: ChangeCause::Edit, settled: true };
    note_tab_changes(tab, own, &[change]);
}

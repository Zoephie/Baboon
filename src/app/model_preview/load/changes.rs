//! What a page has not taken in yet of the tags it was made from
//! ([`TagChanges`]), and the drafts it draws in place of their documents.

use std::collections::BTreeMap;
use std::sync::Arc;

use blam_tags::{ChangedParts, OpenTag, TagChange, TagKey, TagReadList, TagVersion};

use crate::core::document::PARTS_LIMIT;
use crate::core::document::apply::DeferredOps;

/// What the editing sessions of one tag would write over its document.
#[derive(Clone)]
pub(super) struct Sessions {
    /// Of each session, by its number: in that order they are laid over it.
    pub(super) ops: BTreeMap<u64, Arc<DeferredOps>>,
    /// The version of the document they were laid over.
    pub(super) over: TagVersion,
}

/// Tag changes this page has not taken in: one a tag, from the version the
/// page was made from to the newest. The next refresh takes all that waits.
///
/// A level tab gives its changes to its `LiveSync` and uses only
/// [`Self::all`] and the drafts. The HUD page is made from other tags than the
/// object's and keeps their list itself: it takes every change of the kit
/// ([`Self::take_for_hud`]) and asks its list.
#[derive(Default)]
pub(in crate::app) struct TagChanges {
    pending: Vec<TagChange>,
    everything: bool,
    /// A load or refresh is under way, which comes back with a list of its
    /// own: what changes `meanwhile` is asked of that one.
    under_way: bool,
    meanwhile: Vec<TagChange>,
    /// `None` until the HUD page has asked: before, nothing is made from tags.
    for_hud: Option<Vec<TagChange>>,
    everything_for_hud: bool,
    drafts: Vec<(TagKey, OpenTag)>,
    /// Drafts of other documents than the page's while Show Unsaved Edits is
    /// off.
    withheld: Vec<(TagKey, OpenTag)>,
    /// What the drafts are laid of, shown or not.
    sessions: BTreeMap<TagKey, Sessions>,
}

/// What a refresh has to take in.
pub(in crate::app) enum DueChanges {
    Tags(Vec<TagChange>),
    Everything,
}

impl TagChanges {
    /// Sort in what changed: a tag of `reads`, or the page's `own` tag while
    /// nothing is loaded. One whose content is what the page has (a save) only
    /// gets its new version noted in `reads`; all else waits here.
    pub(in crate::app) fn note(&mut self, changes: &[TagChange], own: &TagKey, reads: &mut TagReadList) {
        for change in changes {
            if self.under_way {
                put(&mut self.meanwhile, change.clone());
            } else {
                self.sort_in(change.clone(), own, reads);
            }
        }
    }

    /// All of it has to be loaded again: the tags come from elsewhere now.
    pub(in crate::app) fn all(&mut self) {
        self.everything = true;
        self.everything_for_hud = true;
        self.under_way = false;
        self.pending.clear();
        self.meanwhile.clear();
    }

    /// Take what waits. `None`: nothing does.
    pub(in crate::app) fn take(&mut self) -> Option<DueChanges> {
        let changes = std::mem::take(&mut self.pending);
        if std::mem::take(&mut self.everything) {
            return Some(DueChanges::Everything);
        }
        (!changes.is_empty()).then_some(DueChanges::Tags(changes))
    }

    /// Whether [`Self::take`] has something to give.
    pub(in crate::app::model_preview) fn is_waiting(&self) -> bool {
        self.everything || !self.pending.is_empty()
    }

    /// Whether it is [`DueChanges::Everything`].
    pub(super) fn wants_everything(&self) -> bool {
        self.everything
    }

    /// `changes` were taken, and what took them had to leave them: they wait
    /// again, before what came since.
    pub(super) fn give_back(&mut self, changes: Vec<TagChange>) {
        let since = std::mem::replace(&mut self.pending, changes);
        for change in since {
            put(&mut self.pending, change);
        }
    }

    /// A load or refresh begins, from the tags as they are now.
    pub(super) fn begins(&mut self) {
        self.under_way = true;
    }

    /// It ended. `reads` is the list of what is on show now: all that waits is
    /// asked of it again.
    pub(super) fn landed(&mut self, own: &TagKey, reads: &mut TagReadList) {
        self.under_way = false;
        let waited = std::mem::take(&mut self.pending);
        let meanwhile = std::mem::take(&mut self.meanwhile);
        for change in waited.into_iter().chain(meanwhile) {
            self.sort_in(change, own, reads);
        }
    }

    /// Whether something changed since the running work began that is a reason
    /// to leave it and take that in first.
    pub(super) fn interrupts(&self, reads: &TagReadList) -> bool {
        self.is_waiting()
            || self.meanwhile.iter().any(|change| {
                reads.affected_by(change)
                    && (change.parts != ChangedParts::Nothing
                        || reads.get(&change.tag).is_some_and(|version| !version.same(&change.from)))
            })
    }

    fn sort_in(&mut self, change: TagChange, own: &TagKey, reads: &mut TagReadList) {
        let read = reads.get(&change.tag).cloned();
        if read.is_none() && !(reads.is_empty() && change.tag == *own) {
            return;
        }
        let earlier = self.pending.iter().position(|earlier| earlier.tag == change.tag).map(|at| self.pending.remove(at));
        let change = match (earlier, &read) {
            (Some(earlier), _) => followed_by(earlier, change),
            (None, Some(read)) => seen_from(read, change),
            (None, None) => change,
        };
        match read {
            // Back at what the page was made from.
            Some(read) if read.same(&change.to) => {}
            _ if change.parts != ChangedParts::Nothing => self.pending.push(change),
            Some(_) => reads.set(&change.tag, change.to),
            None => {}
        }
    }

    /// Every change of the kit, for the HUD page.
    pub(super) fn note_for_hud(&mut self, changes: &[TagChange]) {
        if let Some(waiting) = &mut self.for_hud {
            for change in changes {
                put(waiting, change.clone());
            }
        }
    }

    /// Take what changed in the kit since the HUD page last asked, whatever
    /// the tag is; a change of the version alone is among it
    /// ([`ChangedParts::Nothing`]). Asked at each drawing of the page, from
    /// before its first load on.
    pub(in crate::app) fn take_for_hud(&mut self) -> Option<DueChanges> {
        let changes = self.for_hud.replace(Vec::new()).unwrap_or_default();
        if std::mem::take(&mut self.everything_for_hud) {
            return Some(DueChanges::Everything);
        }
        (!changes.is_empty()).then_some(DueChanges::Tags(changes))
    }

    /// Draft versions this page draws, for `Baboon::page_tags`: every job, and
    /// the pane's own reader, asks with them.
    pub(in crate::app) fn drafts(&self) -> &[(TagKey, OpenTag)] {
        &self.drafts
    }

    pub(in crate::app) fn set_draft(&mut self, tag: &TagKey, draft: Option<OpenTag>) {
        self.put_draft(tag, draft, true);
    }

    /// As [`Self::set_draft`]; one that is not `shown` is kept for when Show
    /// Unsaved Edits is switched on.
    pub(super) fn put_draft(&mut self, tag: &TagKey, draft: Option<OpenTag>, shown: bool) {
        self.drafts.retain(|(other, _)| other != tag);
        self.withheld.retain(|(other, _)| other != tag);
        if let Some(draft) = draft {
            let list = if shown { &mut self.drafts } else { &mut self.withheld };
            list.push((tag.clone(), draft));
        }
    }

    /// The draft of `tag`, shown or withheld.
    pub(super) fn draft_of(&self, tag: &TagKey) -> Option<&OpenTag> {
        let mut drafts = self.drafts.iter().chain(&self.withheld);
        drafts.find(|(other, _)| other == tag).map(|(_, draft)| draft)
    }

    pub(super) fn sessions(&self) -> &BTreeMap<TagKey, Sessions> {
        &self.sessions
    }

    pub(super) fn set_sessions(&mut self, tag: &TagKey, sessions: Option<Sessions>) {
        match sessions {
            Some(sessions) => {
                self.sessions.insert(tag.clone(), sessions);
            }
            None => {
                self.sessions.remove(tag);
            }
        }
    }
}

/// Add `change` to `list`, which has one a tag.
pub(super) fn put(list: &mut Vec<TagChange>, change: TagChange) {
    match list.iter().position(|earlier| earlier.tag == change.tag) {
        Some(at) => {
            let earlier = list.remove(at);
            list.push(followed_by(earlier, change));
        }
        None => list.push(change),
    }
}

/// Two changes of one tag, one after the other, as one. It is settled when the
/// later one is.
fn followed_by(earlier: TagChange, later: TagChange) -> TagChange {
    let later = seen_from(&earlier.to, later);
    let cause = if later.parts != ChangedParts::Nothing || earlier.parts == ChangedParts::Nothing { later.cause } else { earlier.cause };
    TagChange { from: earlier.from, parts: united(earlier.parts, later.parts), cause, ..later }
}

/// A change describes two versions. A reader that has neither cannot assume
/// anything about which fields differ; for example, a save replaces an older
/// file for views that did not draw the unsaved document.
fn seen_from(had: &TagVersion, change: TagChange) -> TagChange {
    if !had.same(&change.from) && !had.same(&change.to) {
        TagChange { parts: ChangedParts::Whole, ..change }
    } else {
        change
    }
}

/// What two changes, one after the other, changed.
fn united(earlier: ChangedParts, later: ChangedParts) -> ChangedParts {
    match (earlier, later) {
        (ChangedParts::Nothing, parts) | (parts, ChangedParts::Nothing) => parts,
        (ChangedParts::Whole, _) | (_, ChangedParts::Whole) => ChangedParts::Whole,
        (ChangedParts::Fields(mut paths), ChangedParts::Fields(more)) => {
            for path in more {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
            if paths.len() > PARTS_LIMIT { ChangedParts::Whole } else { ChangedParts::Fields(paths) }
        }
    }
}

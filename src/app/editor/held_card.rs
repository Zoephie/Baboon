//! A sidebar card that edits a tag other than its page's: the Model
//! Preview's Materials card and the HUD Preview's Details card.
//!
//! The preview's sidebar leaves the card's room ([`CardSlot`]), and the tag
//! pane fills it once its own drawing is done ([`CardSlot::ui`]), since the
//! card draws a tag with the pane's own machinery. That tag's document is
//! open without a tab and held for the page (`Kit::held_documents`), so it
//! is checked against its file and asked about when the page closes; left
//! clean, it goes when the card stops showing it. Pressing in the card
//! makes its document the one Undo steps ([`claim_undo`]).

use super::*;
use crate::app::help::DefDocs;
use crate::app::shell::AppAction;

/// The HUD groups the Details card edits: Reach's and Halo 3's
/// `chud_definition`, Halo 2's `new_hud_definition`, and CE's unit, weapon
/// and grenade HUDs.
const HUD_GROUPS: [u32; 5] = [
    u32::from_be_bytes(*b"chdt"),
    u32::from_be_bytes(*b"nhdt"),
    u32::from_be_bytes(*b"unhi"),
    u32::from_be_bytes(*b"wphi"),
    u32::from_be_bytes(*b"grhi"),
];

/// The height a card lays out in: more than any tag's fields take, finite
/// so nothing sized to what is left grows forever.
const UNBOUNDED_HEIGHT: f32 = 100_000.0;

/// Which card holds a document. A biped's page has both, each with its own
/// documents held under the page's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum HeldCard {
    /// The Model Preview's Materials card: shaders, and the render model
    /// that names them.
    Materials,
    /// The HUD Preview's Details card: HUD definitions.
    HudDetails,
}

impl HeldCard {
    /// The groups it looks for a tag in, where the page doesn't say which.
    pub(super) const fn hud_groups() -> [u32; 5] {
        HUD_GROUPS
    }

    /// What it calls the tag it edits.
    fn noun(self) -> &'static str {
        match self {
            Self::Materials => "shader",
            Self::HudDetails => "HUD definition",
        }
    }

    /// Whether the document at `key`, held for `page`, is this card's. A
    /// scenario's page has neither card: what it holds are the tags its
    /// placements live in, held until it closes. Counted as a card's, they
    /// were let go of and read again every frame.
    fn holds(self, kit: &crate::app::kits::Kit, page: &str, key: &str) -> bool {
        const SCENARIO: u32 = u32::from_be_bytes(*b"scnr");
        if kit.entry_for_key(page).is_some_and(|entry| entry.group_tag == SCENARIO) {
            return false;
        }
        let hud = kit.entry_for_key(key).is_some_and(|entry| HUD_GROUPS.contains(&entry.group_tag));
        hud == (self == Self::HudDetails)
    }

    /// Whether it holds a document for `page` with no unsaved edits, to be
    /// let go of. The other card's don't count: letting go of nothing every
    /// frame would keep the app repainting.
    pub(super) fn has_clean(self, kit: &crate::app::kits::Kit, page: &str) -> bool {
        kit.holds_clean_document_for(page, |key| self.holds(kit, page, key))
    }
}

/// What a card asks for the documents it holds.
pub(in crate::app) enum HeldCardCommand {
    /// Save the documents at `keys`, each where its tag saves.
    Save { kit: KitId, card: HeldCard, keys: Vec<String> },
    /// Throw away the unsaved edits of the documents at `keys`.
    Reset { kit: KitId, card: HeldCard, keys: Vec<String> },
}

impl Baboon {
    pub(in crate::app) fn apply_held_card_command(&mut self, command: HeldCardCommand, ctx: &egui::Context) {
        match command {
            HeldCardCommand::Save { kit, card, keys } => {
                let Some(index) = self.model.kit_index(kit) else { return };
                // The save paths act on the active kit.
                self.focus_kit(index);
                let total = keys.len();
                let mut saved = 0;
                let mut failure = None;
                for key in keys {
                    match self.save_tag_routed(&key) {
                        Ok(_) => saved += 1,
                        // One refused stops the rest, as a disk conflict
                        // opens its window and waits on it.
                        Err(error) => {
                            failure = Some(error);
                            break;
                        }
                    }
                }
                let kind = if failure.is_some() { StatusKind::Error } else { StatusKind::Info };
                self.model.set_status(Status::new(kind, save_status(card, saved, total, failure.as_deref())));
            }
            HeldCardCommand::Reset { kit, card, keys } => {
                let Some(index) = self.model.kit_index(kit) else { return };
                for key in &keys {
                    // Discarding forgets what the kit kept for the tag, its
                    // preview tab among it: a HUD definition's own page
                    // keeps its HUD Preview open, with what was picked, and
                    // reads the tag again as its file has it.
                    let tab = self.views[kit].caches.model_previews.remove(key);
                    self.discard_tag_changes_keeping_selection(index, key, ctx);
                    if let Some(tab) = tab {
                        self.views[kit].caches.model_previews.insert(key.clone(), tab);
                    }
                }
                if keys.len() > 1 {
                    self.model.info(format!("Discarded the unsaved changes to {} {}s", keys.len(), card.noun()));
                }
            }
        }
    }

    /// Open the document at `key` for `page`, held there with no tab, when
    /// it isn't open. The page's own tag is its tab's.
    pub(super) fn hold_for_card(&mut self, index: usize, key: &str, page: &str, ctx: &egui::Context) {
        if key != page {
            self.model.kits[index].hold_document(key, page);
            self.load_tag_in(index, key.to_owned(), ctx, false);
        }
    }

    /// The definitions a held tag's fields take their help from, under its
    /// key: the pane's are the page's own.
    pub(super) fn docs_for_card(&mut self, index: usize, key: &str) -> Option<(String, std::sync::Arc<DefDocs>)> {
        let entry = self.model.entry_for_key_in(index, key)?.clone();
        Some((key.to_owned(), self.def_docs_for_entry(index, &entry)?))
    }

    /// Let go of the clean documents `card` holds for `page`, other than
    /// `keep`.
    pub(super) fn release_for_card(&mut self, index: usize, card: HeldCard, page: &str, keep: &[&str]) {
        let kit = &self.model.kits[index];
        let held: Vec<String> =
            kit.held_documents.iter().filter(|(_, holders)| holders.contains(page)).map(|(key, _)| key.clone()).collect();
        let keep: Vec<&str> =
            held.iter().map(String::as_str).filter(|key| keep.contains(key) || !card.holds(kit, page, key)).collect();
        self.kit_and_view(index).release_clean_documents_held_by(page, &keep);
    }
}

/// The status after saving a card's documents. A failure stops the rest, so
/// it says how many were saved, why the next one wasn't, and how many
/// weren't tried.
fn save_status(card: HeldCard, saved: usize, total: usize, failure: Option<&str>) -> String {
    let noun = card.noun();
    match failure {
        None => format!("Saved {saved} {noun}{}", if saved == 1 { "" } else { "s" }),
        Some(error) if total == 1 => format!("Could not save the {noun}: {error}"),
        Some(error) => {
            let untried = total.saturating_sub(saved + 1);
            format!("Saved {saved} of {total} {noun}s; the next failed: {error}; {untried} not tried")
        }
    }
}

/// Where a sidebar's card left its room this pass.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct CardSlot {
    rect: egui::Rect,
    /// What the sidebar's scroll area shows of it.
    clip: egui::Rect,
    layer: egui::LayerId,
    /// Drawn still, taking no clicks, while its page loads again.
    pub(super) enabled: bool,
}

impl CardSlot {
    /// Room across the card, `height` tall.
    pub(in crate::app) fn reserve(ui: &mut Ui, height: f32) -> Self {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
        Self { rect, clip: ui.clip_rect(), layer: ui.layer_id(), enabled: ui.is_enabled() }
    }

    /// The card's own drawing in its room: laid out at the card's width and
    /// as tall as it needs, which is measured for the room it leaves next
    /// pass, and shown within the room it has now.
    pub(super) fn ui(&self, ui: &mut Ui, id: egui::Id) -> Ui {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id)
                .layer_id(self.layer)
                .max_rect(egui::Rect::from_min_size(self.rect.min, egui::vec2(self.rect.width(), UNBOUNDED_HEIGHT)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.set_clip_rect(self.clip.intersect(self.rect));
        if !self.enabled {
            child.visuals_mut().disabled_alpha = 1.0;
            child.disable();
        }
        child
    }

    /// Keep how tall the card drew as `height`, the room it leaves next
    /// pass. Another height than its room draws again at once in the right
    /// one, so the card never shows cut short or with a gap for a frame.
    pub(super) fn measure(&self, drawn: &Ui, height: &mut Option<f32>, why: &'static str) {
        let tall = drawn.min_rect().height().ceil();
        if self.enabled && *height != Some(tall) {
            *height = Some(tall);
            drawn.ctx().request_discard(why);
        }
    }
}

/// Make the document at `key` the one Undo steps while the last press was in
/// the card `id` (or somewhere `also` counts as its own), as pressing in
/// that tag's own pane does.
pub(super) fn claim_undo(
    cx: &Ctx,
    id: egui::Id,
    slot: &CardSlot,
    kit: KitId,
    key: Option<&str>,
    also: impl Fn(egui::Pos2, Option<egui::LayerId>) -> bool,
) {
    let ctx = cx.egui;
    let active = active_id(id);
    if ctx.input(|input| input.pointer.any_pressed()) {
        let pos = ctx.input(|input| input.pointer.interact_pos());
        let inside = pos.is_some_and(|pos| {
            let layer = ctx.layer_id_at(pos);
            (slot.clip.intersect(slot.rect).contains(pos) && layer == Some(slot.layer)) || also(pos, layer)
        });
        ctx.data_mut(|data| data.insert_temp(active, inside));
        if inside {
            cx.send(AppAction::FocusKit(kit));
        }
    }
    if let Some(key) = key
        && ctx.data(|data| data.get_temp::<bool>(active)).unwrap_or(false)
    {
        crate::app::documents::claim_history_target(ctx, kit, key);
    }
}

/// Count the card `id` as the last place pressed: something outside it
/// edited its document.
pub(super) fn set_active(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|data| data.insert_temp(active_id(id), true));
}

fn active_id(id: egui::Id) -> egui::Id {
    id.with("active")
}

/// The tag a card edits.
pub(super) struct HeldTag<'a, W> {
    pub(super) card: HeldCard,
    /// The page it's held for.
    pub(super) page: &'a str,
    /// What tells it from the card's other tags.
    pub(super) what: W,
    /// What looking it up gave, if it has been.
    pub(super) found: Option<&'a Result<String, String>>,
}

/// `held`, once its document is open: else the card says why not, and asks
/// `hold` to open it.
///
/// A tag that wasn't found, or whose load ended with no document, is asked
/// for again once each time the kit's tags change, never every frame.
pub(super) fn open_document(
    cx: &Ctx,
    ui: &mut Ui,
    kit_index: usize,
    held: &HeldTag<'_, impl std::hash::Hash + std::fmt::Debug>,
    hold: impl Fn(),
) -> Option<TagEntry> {
    let HeldTag { card, page, what, found } = held;
    let kit = &cx.model.kits[kit_index];
    let noun = card.noun();
    let moved = |ui: &Ui| lookup_generation_moved(ui.ctx(), page, what, kit.generation);
    let key = match found {
        None => {
            hold();
            ui.label(RichText::new(format!("Opening the {noun}…")).color(subtle_dark()));
            return None;
        }
        Some(Err(error)) => {
            if moved(ui) == Some(false) {
                hold();
            }
            ui.colored_label(crate::app::ui_kit::panel_error_text(), error);
            return None;
        }
        Some(Ok(key)) => key,
    };
    let Some(entry) = cx.model.entry_for_key_in(kit_index, key) else {
        // The key it found has gone (deleted, or renamed): look the tag up
        // again by its path.
        if moved(ui).is_some() {
            hold();
        }
        ui.colored_label(crate::app::ui_kit::panel_error_text(), format!("The {noun} is no longer in this kit."));
        return None;
    };
    if !kit.parsed_tags.contains_key(key) {
        let due = hold_due(ui.ctx(), kit, page, key);
        if due {
            hold();
        }
        if due || kit.loading_tags.contains(key.as_str()) {
            ui.label(RichText::new(format!("Loading the {noun}…")).color(subtle_dark()));
        } else {
            let failed = format!("The {noun} did not load (see the status line).");
            ui.colored_label(crate::app::ui_kit::panel_error_text(), failed);
        }
        return None;
    }
    Some(entry.clone())
}

/// Whether the document at `key`, not open, should be asked for: it isn't
/// held for `page` (or was dropped, its edits discarded), or its load ended
/// without a document and the kit's tags have changed since.
pub(super) fn hold_due(ctx: &egui::Context, kit: &crate::app::kits::Kit, page: &str, key: &str) -> bool {
    !kit.held_documents.contains_key(key)
        || (!kit.loading_tags.contains(key) && load_retry_due(ctx, page, key, kit.generation))
}

/// Whether the kit's tags have changed since the lookup of `what` last came
/// back without a usable document: `None` when they have not, `Some(true)`
/// the first time it is asked, `Some(false)` once the kit's generation has
/// moved on since. The answer is remembered, so each generation asks once
/// and a lookup that fails again is not repeated every frame.
pub(super) fn lookup_generation_moved(
    ctx: &egui::Context,
    page: &str,
    what: impl std::hash::Hash + std::fmt::Debug,
    generation: u64,
) -> Option<bool> {
    let id = egui::Id::unique(("held_card_lookup", page, what));
    let seen = ctx.data(|data| data.get_temp::<u64>(id));
    if seen == Some(generation) {
        return None;
    }
    ctx.data_mut(|data| data.insert_temp(id, generation));
    Some(seen.is_none())
}

/// Whether a held document that is neither open nor loading should be asked
/// for again: once for each `generation` of the kit's tags, so a load that
/// fails is not sent again every frame.
fn load_retry_due(ctx: &egui::Context, page: &str, key: &str, generation: u64) -> bool {
    let id = egui::Id::unique(("held_card_load_retry", page, key));
    let due = ctx.data(|data| data.get_temp::<u64>(id)) != Some(generation);
    if due {
        ctx.data_mut(|data| data.insert_temp(id, generation));
    }
    due
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failed lookup is tried again once each time the kit's tags change,
    /// never every frame: a tag created after it was picked is found.
    #[test]
    fn a_failed_lookup_retries_once_per_kit_generation() {
        let ctx = egui::Context::default();
        let what = (u32::from_be_bytes(*b"rmsh"), r"shaders\missing");
        assert_eq!(lookup_generation_moved(&ctx, "model", what, 3), Some(true));
        assert_eq!(lookup_generation_moved(&ctx, "model", what, 3), None);
        assert_eq!(lookup_generation_moved(&ctx, "model", what, 4), Some(false));
        assert_eq!(lookup_generation_moved(&ctx, "model", what, 4), None);
        assert_eq!(lookup_generation_moved(&ctx, "other model", what, 4), Some(true));
    }

    /// A held tag whose load ended without a document is asked for again
    /// once per kit generation, not on every frame.
    #[test]
    fn a_failed_load_retries_once_per_kit_generation() {
        let ctx = egui::Context::default();
        assert!(load_retry_due(&ctx, "model", "file:a.shader", 3));
        assert!(!load_retry_due(&ctx, "model", "file:a.shader", 3));
        assert!(load_retry_due(&ctx, "model", "file:b.shader", 3));
        assert!(load_retry_due(&ctx, "model", "file:a.shader", 4));
        assert!(!load_retry_due(&ctx, "model", "file:a.shader", 4));
    }

    #[test]
    fn a_failed_save_says_what_was_saved_and_what_was_not_tried() {
        assert_eq!(save_status(HeldCard::Materials, 2, 2, None), "Saved 2 shaders");
        assert_eq!(save_status(HeldCard::HudDetails, 1, 1, None), "Saved 1 HUD definition");
        assert_eq!(
            save_status(HeldCard::Materials, 1, 4, Some("disk full")),
            "Saved 1 of 4 shaders; the next failed: disk full; 2 not tried"
        );
        assert_eq!(save_status(HeldCard::HudDetails, 0, 1, Some("disk full")), "Could not save the HUD definition: disk full");
    }
}

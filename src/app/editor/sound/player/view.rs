//! The timeline's stored view and region per clip, and the per-tag ids the player keeps its state under.

use super::*;
use crate::app::kits::kit::KitId;

/// A player's state follows its tab across layouts and windows.
pub(in crate::app::editor::sound) type PlayerKey<'a> = (Option<KitId>, &'a str);

pub(super) fn player_key<'a>(edit: &FieldEditContext<'a>) -> PlayerKey<'a> {
    (edit.kit, edit.tag_key)
}

/// The part of a clip the timeline shows, in seconds. `follow` pages it
/// along with the playhead while playing; panning or zooming by hand turns
/// it off until playing starts again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app::editor::sound) struct View {
    pub(in crate::app::editor::sound) start: f64,
    pub(in crate::app::editor::sound) span: f64,
    pub(in crate::app::editor::sound) follow: bool,
}

impl View {
    pub(super) fn fit(duration: f64) -> Self {
        Self {
            start: 0.0,
            span: duration.max(0.0),
            follow: true,
        }
    }

    /// Kept within the clip and between `min_span` and the whole of it.
    pub(super) fn clamped(self, duration: f64, min_span: f64) -> Self {
        let span = self.span.clamp(min_span.min(duration), duration.max(0.0));
        Self {
            start: self.start.clamp(0.0, (duration - span).max(0.0)),
            span,
            follow: self.follow,
        }
    }

    pub(super) fn zoomed(self, factor: f64, around: f64, duration: f64, min_span: f64) -> Self {
        let fraction = if self.span > 0.0 {
            ((around - self.start) / self.span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let span = (self.span / factor).clamp(min_span.min(duration), duration);
        Self {
            start: around - fraction * span,
            span,
            follow: false,
        }
        .clamped(duration, min_span)
    }

    pub(super) fn whole(&self, duration: f64) -> bool {
        self.span >= duration - 1e-9
    }
}

/// The edit revision a tab's player last asked for a preview at, by the open
/// document's id: two workspaces can have the same tag open.
pub(super) type PreviewsAsked = std::collections::HashMap<u64, u64>;

pub(super) fn previews_asked_id(key: PlayerKey<'_>) -> egui::Id {
    egui::Id::unique(("clip_player_previews_asked", key))
}

/// Whether a preview that failed is to be asked for again: the document was
/// edited or reimported since, or the kit's files changed
/// ([`forget_unplayable_previews`]).
pub(super) fn preview_due_again(ui: &Ui, key: PlayerKey<'_>, (document, revision): (u64, u64)) -> bool {
    ui.data_mut(|data| {
        let asked = data.get_temp_mut_or_default::<PreviewsAsked>(previews_asked_id(key));
        asked.get(&document) != Some(&revision)
    })
}

/// Have every open player ask once more for a preview that failed. A looping
/// or dialogue clip plays another `.sound`, which can appear or change on
/// disk while this document stays as it was; the index refresh that sees the
/// files change calls this, so such a clip gets its waveform without the tab
/// being opened again.
pub(in crate::app) fn forget_unplayable_previews(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        let players = data.get_temp_mut_or_default::<HashSet<RegisteredPlayer>>(players_id());
        let ids: Vec<_> = players.iter().map(|(_, kit, tag)| previews_asked_id((*kit, tag))).collect();
        for id in ids {
            data.remove::<PreviewsAsked>(id);
        }
    });
}

pub(super) fn was_playing_id(key: PlayerKey<'_>) -> egui::Id {
    egui::Id::unique(("clip_player_was_playing", key))
}

pub(super) fn drag_anchor_id(key: PlayerKey<'_>) -> egui::Id {
    egui::Id::unique(("clip_player_drag_anchor", key))
}

/// Whether the lanes drag under way has gone far enough across to draw a
/// region.
pub(super) fn drag_widened_id(key: PlayerKey<'_>) -> egui::Id {
    egui::Id::unique(("clip_player_drag_widened", key))
}

/// Whether the press held on the timeline scrubs (`true`) or selects.
pub(super) fn scrub_gesture_id(key: PlayerKey<'_>) -> egui::Id {
    egui::Id::unique(("clip_player_scrub_gesture", key))
}

/// Every player drawn, as (player salt, kit, tag), so a closed tab's can be forgotten.
type RegisteredPlayer = (String, Option<KitId>, String);

fn players_id() -> egui::Id {
    egui::Id::unique("clip_players")
}

pub(super) fn register_player(ctx: &egui::Context, id_salt: &str, (kit, tag): PlayerKey<'_>) {
    ctx.data_mut(|data| {
        // Looked up by borrowed names: this runs for every player drawn,
        // every frame, and is almost always already there.
        let players = data.get_temp_mut_or_default::<HashSet<RegisteredPlayer>>(players_id());
        if !players.iter().any(|(salt, owner, key)| salt == id_salt && *owner == kit && key == tag) {
            players.insert((id_salt.to_owned(), kit, tag.to_owned()));
        }
    });
}

/// Forget each closed tab's selection, region, view and deck. Called on
/// committed close and during reconciliation with the open tabs.
pub(in crate::app) fn forget_closed_players(ctx: &egui::Context, is_open: impl Fn(Option<KitId>, &str) -> bool) {
    // Only the closed ones are copied out, not the whole set every frame.
    // `is_open` reads the app's kits, never the context, so it is safe to
    // call while the context's data is locked.
    let closed: Vec<RegisteredPlayer> = ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<HashSet<RegisteredPlayer>>(players_id())
            .iter()
            .filter(|(_, kit, tag)| !is_open(*kit, tag))
            .cloned()
            .collect()
    });
    if closed.is_empty() {
        return;
    }
    ctx.data_mut(|data| {
        for (id_salt, kit, tag) in &closed {
            let key = (*kit, tag.as_str());
            data.remove::<String>(selection_id_for(id_salt, key));
            data.remove::<(String, f64, f64)>(clip_region_id(key));
            data.remove::<(String, View)>(clip_view_id(key));
            data.remove::<PreviewsAsked>(previews_asked_id(key));
            data.remove::<bool>(was_playing_id(key));
            data.remove::<f64>(drag_anchor_id(key));
            data.remove::<bool>(scrub_gesture_id(key));
            data.remove::<bool>(drag_widened_id(key));
            data.remove::<std::sync::Arc<PlayerDeck>>(deck_id(key));
        }
        let players = data.get_temp_mut_or_default::<HashSet<RegisteredPlayer>>(players_id());
        for player in &closed {
            players.remove(player);
        }
    });
}

pub(super) fn clip_view_id(key: PlayerKey<'_>) -> egui::Id {
    egui::Id::unique(("clip_player_view", key))
}

/// The view a tab's player has on `clip`: the whole clip until zoomed.
pub(in crate::app::editor::sound) fn load_view(ui: &Ui, key: PlayerKey<'_>, clip: &str, duration: f64, min_span: f64) -> View {
    ui.data(|data| data.get_temp::<(String, View)>(clip_view_id(key)))
        .filter(|(view_clip, _)| view_clip == clip)
        .map(|(_, view)| view.clamped(duration, min_span))
        .unwrap_or_else(|| View::fit(duration))
}

/// Keep a zoomed or scrolled view. The whole clip is not kept: it is what a
/// clip shows by default, and a length not known yet (a referenced sound
/// before its preview decodes) would otherwise be kept as a zero-length view
/// that the real length later clamps to the narrowest zoom.
pub(super) fn store_view(ui: &Ui, key: PlayerKey<'_>, clip: &str, view: View, duration: f64) {
    ui.data_mut(|data| {
        if duration <= 0.0 || view.whole(duration) {
            data.remove::<(String, View)>(clip_view_id(key));
        } else {
            data.insert_temp(clip_view_id(key), (clip.to_owned(), view));
        }
    });
}

/// The narrowest view: about eight points a sample, or a millisecond when
/// the rate is not known yet.
pub(super) fn min_view_span(sample_rate: Option<u32>, width: f32) -> f64 {
    match sample_rate {
        Some(rate) if rate > 0 => f64::from(width.max(1.0) / 8.0) / f64::from(rate),
        _ => 0.001,
    }
}

/// Where a tab's player keeps its region: the clip it is on, and its start
/// and end in seconds.
pub(super) fn clip_region_id(key: PlayerKey<'_>) -> egui::Id {
    egui::Id::unique(("clip_player_region", key))
}

/// The region a tab's player has on `clip`, if any.
pub(super) fn stored_region(ui: &Ui, key: PlayerKey<'_>, clip: &str) -> Option<(f64, f64)> {
    ui.data(|data| data.get_temp::<(String, f64, f64)>(clip_region_id(key)))
        .filter(|(region_clip, _, _)| region_clip == clip)
        .map(|(_, start, end)| (start, end))
}

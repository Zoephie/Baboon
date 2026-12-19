//! C16 Sound (P2-D, view): sound scenery with its distances, acoustic
//! spaces (Halo 3, ODST), acoustic sectors and transitions and atmosphere /
//! weather dumplings (Reach, Halo 4), their overlay toggles
//! (`overlay::sound`), and audition (a Baboon extra): the selected sound
//! scenery's looping sound plays through Baboon's sound player
//! (`editor::draw_sound_looping_player`, the player a `sound_looping` tag's
//! own tab shows; it follows the default output device). Editing (height
//! handle, import) is P4's; Enable acoustic is a P5 owner call.
//!
//! Scene sound (the unified sound engine, `crate::app::audio::scene`): its
//! toggle and preview settings, and what the tab's playback world is doing
//! (owners making sound, their tracks, live requests, the environment, the
//! session's requests by state and recent outcomes with their reasons), and
//! the selected placed object's animation audition (a preview override).

use std::sync::{Arc, Mutex, PoisonError};

use blam_tags::TagFile;
use eframe::egui;

use super::lighting::{leaf, note, subject_rows};
use super::{CardCx, CardDef, GameSet, ToolbarMenu};
use crate::app::model_preview::next::editor::selection::EditorTabState;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use crate::app::model_preview::next::overlay::lights;
use blam_sim::sound::sound_acoustics_definitions::AcousticKind;
use blam_sim::sound::sound_scenery::{SoundData, SoundSceneryMarker};
use crate::app::model_preview::next::overlay::sound;
use crate::app::model_preview::next::overlay::{self, CARD_SOUND, count_line, element_list, element_text};
use crate::app::ui_kit::button_icons::ButtonIcon;

pub const CARD: CardDef = CardDef {
    id: CARD_SOUND,
    title: "Sound",
    icon: ButtonIcon::Volume,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
};

/// The looping sound loaded for audition: its path and the tag (or why it
/// did not read).
type Audition = Option<(String, Result<TagFile, String>)>;

/// The tab's audition slot (the tag lives behind a lock: tab state must be
/// `Sync`).
#[derive(Clone, Default)]
struct AuditionState(Arc<Mutex<Audition>>);

fn start(cx: &CardCx<'_, '_>, force: bool) {
    let Some(loaded) = cx.loaded.clone() else { return };
    let tags_root = cx.edit.as_ref().and_then(|edit| edit.tags_root);
    let definitions_root = cx.edit.as_ref().and_then(|edit| edit.definitions_root);
    sound::start_read(&cx.ctx, cx.tab_key, &loaded, force, || lights::request_for(&loaded, tags_root, definitions_root, cx.tag));
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    start(cx, true);
    overlay::card_toggles(ui, cx, CARD_SOUND);
    draw_scene_sound(ui, cx);
    let Some(loaded) = cx.loaded.clone() else { return };
    let Some(data) = sound::data(&cx.ctx, &loaded) else {
        if cx.edit.as_ref().and_then(|edit| edit.tags_root).is_none() {
            note(ui, "The sound scenery's sounds are read from the kit's tags folder, which this tab has none of.");
        } else {
            note(ui, "Reading the sound scenery's sounds…");
        }
        return;
    };
    draw_data(ui, cx, &data);
}

/// The Scene sound section: the tab's playback world is keyed by its kit and
/// tag (none in a headless view, which plays nothing).
fn draw_scene_sound(ui: &mut egui::Ui, cx: &CardCx<'_, '_>) {
    use crate::app::audio::scene;
    ui.separator();
    let key = cx.edit.as_ref().and_then(|edit| edit.kit).map(|kit| scene::PlaybackKey { kit, key: cx.tab_key.to_owned() });
    scene::draw_scene_sound(ui, key.as_ref(), cx.game);
    if let (Some(key), Some(loaded)) = (&key, &cx.loaded) {
        let rows_ready = cx.view.rows_ready() && !super::super::panel::placement_rows_pending(&cx.ctx, cx.tab_key);
        let object = if rows_ready { selected_level_object(cx) } else { None };
        let pose_stamp = cx.edit.as_ref().and_then(|edit| {
            let game = cx.game.filter(|&game| game == blam_tags::game::GameId::Halo2)?;
            Some(scene::PoseDocuments::of(game, edit.tags_root?, edit.sound.pose_documents).stamp(0))
        });
        scene::draw_animation_audition(ui, key, object, rows_ready.then_some(loaded.id), pose_stamp);
    }
    ui.separator();
}

/// The level object (`Level::objects` index) the selection's anchor is, if
/// it is a placed object the level created.
fn selected_level_object(cx: &CardCx<'_, '_>) -> Option<u32> {
    let anchor = cx.tab_state::<EditorTabState, _>(|editor| editor.selection.anchor())?;
    let SubjectRef::Placement { source, kind, block_index } = anchor else { return None };
    let loaded = cx.loaded.as_ref()?;
    let level = &loaded.level;
    let index = level.objects.iter().position(|object| {
        level.scenario.placements.get(object.placement as usize).is_some_and(|p| {
            p.kind == kind && p.block_index == block_index && blam_sim::scenario::scenario_subjects::SubjectSource::from(p.source) == source
        })
    })?;
    if let Some(patch) = cx.view.live.patch(loaded) {
        let placement = level.objects[index].placement;
        let original = level.scenario.placements.get(placement as usize)?;
        let edited = patch.placements.get(placement as usize)?;
        if patch.deleted.contains(&placement) || original.definition != edited.definition || original.variant != edited.variant {
            return None;
        }
    }
    u32::try_from(index).ok()
}

/// A sound scenery's row text: its distances as the engine resolves them
/// (`overlay::sound::resolve_scenery_distances`, class defaults included),
/// so one with none resolved says so rather than "not read".
fn scenery_summary(s: &SoundSceneryMarker) -> String {
    if s.distance.is_none() && s.definition.is_some() {
        return "no distance resolves (its sounds and classes give no maximum)".to_owned();
    }
    s.summary()
}

/// The sound scenery the selection's anchor is, if it is one.
fn selected_scenery<'d>(cx: &CardCx<'_, '_>, data: &'d SoundData) -> Option<&'d SoundSceneryMarker> {
    let anchor = cx.tab_state::<EditorTabState, _>(|editor| editor.selection.anchor())?;
    data.scenery.iter().find(|s| s.subject == anchor)
}

fn draw_data(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, data: &Arc<SoundData>) {
    count_line(ui, "Sound scenery", data.scenery.len());
    let rows: Vec<(SubjectRef, String, [f32; 3])> = data
        .scenery
        .iter()
        .map(|s| {
            let index = s.subject.index().unwrap_or(0);
            let name = s.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| format!("sound scenery {index}"));
            let definition = s.definition.as_deref().map_or(String::new(), |d| format!(" · {}", leaf(d)));
            (s.subject, format!("{name}: {}{definition}", scenery_summary(s)), s.position)
        })
        .collect();
    egui::CollapsingHeader::new("Sound scenery").id_salt(("scenario-sound-scenery", cx.tab_key)).default_open(true).show(ui, |ui| {
        subject_rows(ui, cx, "sound-scenery", &rows);
    });
    draw_audition(ui, cx, data);
    for kind in [AcousticKind::Space, AcousticKind::Sector, AcousticKind::AtmosphereDumpling, AcousticKind::WeatherDumpling] {
        let count = data.count(kind);
        if count == 0 {
            continue;
        }
        count_line(ui, kind.label(), count);
        egui::CollapsingHeader::new(kind.label()).id_salt(("scenario-sound-volumes", cx.tab_key, kind.label())).show(ui, |ui| {
            element_list(ui, cx, kind.block(), &|e| element_text(kind.label().trim_end_matches('s'), e));
        });
    }
    if !data.transitions.is_empty() {
        count_line(ui, "Acoustic transitions", data.transitions.len());
    }
    if !data.warnings.is_empty() {
        egui::CollapsingHeader::new(format!("Warnings ({})", data.warnings.len())).id_salt(("scenario-sound-warnings", cx.tab_key)).show(ui, |ui| {
            for warning in &data.warnings {
                note(ui, warning);
            }
        });
    }
}

/// Audition: for the selected sound scenery, a button per looping sound of
/// its definition; the one loaded plays through the sound player.
fn draw_audition(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, data: &SoundData) {
    ui.separator();
    ui.label(egui::RichText::new("Audition").strong());
    let Some(selected) = selected_scenery(cx, data).cloned() else {
        note(ui, "Select a sound scenery (in the view or the list) to hear its looping sound.");
        return;
    };
    if selected.loops.is_empty() {
        note(ui, "Its definition attaches no looping sound.");
        return;
    }
    let slot = cx.tab_state::<AuditionState, _>(|state| Arc::clone(&state.0));
    let loaded_path = slot.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|(path, _)| path.clone());
    for path in &selected.loops {
        let current = loaded_path.as_deref() == Some(path.as_str());
        if ui.selectable_label(current, format!("Load {}", leaf(path))).on_hover_text(path.as_str()).clicked() && !current {
            let read = read_looping(cx, path);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((path.clone(), read));
        }
    }
    let guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
    let Some((path, read)) = guard.as_ref().filter(|(path, _)| selected.loops.contains(path)) else { return };
    match read {
        Err(error) => note(ui, &format!("{}: {error}", leaf(path))),
        Ok(tag) => match cx.edit.as_deref_mut() {
            Some(edit) => crate::app::editor::draw_sound_looping_player(ui, tag, edit),
            None => note(ui, "The sound player needs the tab's editor (not in a headless view)."),
        },
    }
}

/// Read the looping sound `path` from the tab's kit.
fn read_looping(cx: &CardCx<'_, '_>, path: &str) -> Result<TagFile, String> {
    let loaded = cx.loaded.as_ref().ok_or("The level is not loaded.")?;
    let tags_root = cx.edit.as_ref().and_then(|edit| edit.tags_root);
    let definitions_root = cx.edit.as_ref().and_then(|edit| edit.definitions_root);
    let request = lights::request_for(loaded, tags_root, definitions_root, cx.tag).ok_or("There is no tags folder to read it from.")?;
    lights::provider_for(&request).read_tag("sound_looping", path).map_err(|error| error.to_string())
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_SOUND);
    if menu == ToolbarMenu::View {
        start(cx, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::scenario::scenario_subjects::SubjectBlockId;

    /// Every sound kind's toggle is on this card, and sound scenery is
    /// every game's.
    #[test]
    fn every_sound_kind_is_on_this_card() {
        for kind in sound::KINDS {
            assert_eq!(kind.card, CARD.id, "{}", kind.key.0);
            assert!(overlay::kind(kind.key.0).is_some());
        }
        let scenery = overlay::kind(sound::SOUND_SCENERY.0).expect("registered");
        assert_eq!(scenery.games, GameSet::ALL);
        let _ = SubjectBlockId::Object(ObjectType::SoundScenery);
    }
}

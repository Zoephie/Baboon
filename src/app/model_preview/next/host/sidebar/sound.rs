//! Sound: the scene's sound (its switch and preview settings, and what the
//! page's playback world is doing), the selected object's sounds to try
//! (`crate::app::audio::scene`); then sound scenery with its distances,
//! acoustic spaces (Halo 3, ODST), acoustic sectors and transitions and
//! atmosphere / weather dumplings (Reach, Halo 4), their overlay toggles
//! (`overlay::sound`), and audition (a Baboon extra): the selected sound
//! scenery's looping sound plays through Baboon's sound player, the one a
//! `sound_looping` tag's own tab shows.

use std::sync::Arc;

use blam_sim::animations::clip_poses::ObjectClips;
use blam_sim::objects::object_placement::ObjectIndex;
use blam_sim::sound::sound_acoustics_definitions::AcousticKind;
use blam_sim::sound::sound_scenery::{SoundData, SoundSceneryMarker};
use blam_sim::tag_files::TagKit;
use blam_tags::TagFile;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu, element_rows, leaf, note, subject_rows};
use crate::app::audio::scene::{draw_object_sounds, draw_scene_sound};
use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::app::model_preview::next::overlay::sound;
use crate::app::model_preview::next::overlay::{self, CARD_SOUND, OverlayDataCx, count_line, element_text};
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
    reset: None,
    shown: None,
};

/// What the card keeps between frames.
#[derive(Default)]
pub(super) struct SoundCardState {
    /// The clips of the level's animation graphs, and the level's generation
    /// they were opened at.
    clips: Option<(u64, ObjectClips)>,
    audition: Option<Audition>,
}

impl SoundCardState {
    fn clips(&mut self, generation: u64, tags: &TagKit) -> ObjectClips {
        if let Some((of, clips)) = &self.clips
            && *of == generation
        {
            return clips.clone();
        }
        let clips = ObjectClips::new(&tags.tags());
        self.clips = Some((generation, clips.clone()));
        clips
    }
}

/// The looping sound picked for audition.
struct Audition {
    path: String,
    tag: AuditionTag,
}

enum AuditionTag {
    Reading(LoadJob<Arc<TagFile>>),
    Read(Result<Arc<TagFile>, String>),
}

impl Audition {
    fn start(ctx: &egui::Context, tags: &TagKit, path: &str) -> Self {
        let (tags, name) = (tags.clone(), path.to_owned());
        let job = LoadJob::start(ctx, JobKind::Small, true, move |_| Ok(Arc::clone(tags.tags().tag((b"lsnd", name.as_str()))?.arc())));
        Audition { path: path.to_owned(), tag: AuditionTag::Reading(job) }
    }

    /// The tag, or why it did not read; `None` while it is read.
    fn tag(&mut self) -> Option<&Result<Arc<TagFile>, String>> {
        if let AuditionTag::Reading(job) = &mut self.tag {
            let answer = job.poll()?;
            self.tag = AuditionTag::Read(answer.map_err(|error| error.to_string()));
        }
        match &self.tag {
            AuditionTag::Reading(_) => None,
            AuditionTag::Read(read) => Some(read),
        }
    }
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    overlay::card_toggles(ui, cx, CARD_SOUND);
    ui.separator();
    let game = cx.game();
    draw_scene_sound(ui, &mut cx.tab.sound, game);
    draw_selected_object(ui, cx);
    ui.separator();
    let Some(shown) = cx.shown() else { return };
    let read = sound::sound(&mut cx.tab.overlays, &OverlayDataCx { ctx: &cx.ctx, shown: &shown, tags: cx.page.tags });
    match read {
        Some(data) => draw_data(ui, cx, &data),
        None => note(ui, "Reading the sound scenery's sounds…"),
    }
}

/// What the selected object can be made to sound like. Not while the rows of
/// the document and the level differ: the object could be another one.
fn draw_selected_object(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    if !cx.tab.rows_ready() {
        return;
    }
    let (Some(object), Some(shown)) = (selected_object(cx), cx.shown()) else { return };
    let clips = cx.tab.cards.sound.clips(shown.generation, cx.page.tags);
    draw_object_sounds(ui, &mut cx.tab.sound, object, &clips);
}

/// The object the selection's anchor is, if it is a placement that the level
/// created.
fn selected_object(cx: &CardCx<'_, '_>) -> Option<ObjectIndex> {
    let anchor = cx.tab.editor.selection.anchor()?;
    cx.facts.subjects.iter().find(|fact| fact.subject == anchor)?.object
}

/// A sound scenery's row text: its distances as the engine resolves them
/// (class defaults included), so one with none resolved says so.
fn scenery_summary(s: &SoundSceneryMarker) -> String {
    if s.distance.is_none() && s.definition.is_some() {
        return "no distance resolves (its sounds and classes give no maximum)".to_owned();
    }
    s.summary()
}

fn draw_data(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, data: &SoundData) {
    count_line(ui, "Sound scenery", data.scenery.len());
    let row = |at: usize| {
        let s = &data.scenery[at];
        let index = s.subject.index().unwrap_or(0);
        let name = s.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| format!("sound scenery {index}"));
        let definition = s.definition.as_deref().map_or(String::new(), |d| format!(" · {}", leaf(d)));
        (s.subject, format!("{name}: {}{definition}", scenery_summary(s)))
    };
    egui::CollapsingHeader::new("Sound scenery").id_salt("scenario-sound-scenery").default_open(true).show(ui, |ui| {
        subject_rows(ui, cx, "sound-scenery", data.scenery.len(), &row);
    });
    draw_audition(ui, cx, data);
    for kind in [AcousticKind::Space, AcousticKind::Sector, AcousticKind::AtmosphereDumpling, AcousticKind::WeatherDumpling] {
        let count = data.count(kind);
        if count == 0 {
            continue;
        }
        count_line(ui, kind.label(), count);
        egui::CollapsingHeader::new(kind.label()).id_salt(("scenario-sound-volumes", kind.label())).show(ui, |ui| {
            element_rows(ui, cx, kind.block(), &|e| element_text(kind.label().trim_end_matches('s'), e));
        });
    }
    if !data.transitions.is_empty() {
        count_line(ui, "Acoustic transitions", data.transitions.len());
    }
    if !data.warnings.is_empty() {
        egui::CollapsingHeader::new(format!("Warnings ({})", data.warnings.len())).id_salt("scenario-sound-warnings").show(ui, |ui| {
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
    let anchor = cx.tab.editor.selection.anchor();
    let Some(selected) = data.scenery.iter().find(|s| Some(s.subject) == anchor) else {
        note(ui, "Select a sound scenery (in the view or the list) to hear its looping sound.");
        return;
    };
    if selected.loops.is_empty() {
        note(ui, "Its definition attaches no looping sound.");
        return;
    }
    let slot = &mut cx.tab.cards.sound.audition;
    for path in &selected.loops {
        let current = slot.as_ref().is_some_and(|audition| audition.path == *path);
        if ui.selectable_label(current, format!("Load {}", leaf(path))).on_hover_text(path.as_str()).clicked() && !current {
            *slot = Some(Audition::start(&cx.ctx, cx.page.tags, path));
        }
    }
    let Some(audition) = slot.as_mut().filter(|audition| selected.loops.contains(&audition.path)) else { return };
    let name = leaf(&audition.path).to_owned();
    match (audition.tag(), cx.edit.as_deref_mut()) {
        (None, _) => note(ui, format!("Reading {name}…")),
        (Some(Err(error)), _) => note(ui, format!("{name}: {error}")),
        (Some(Ok(tag)), Some(edit)) => crate::app::editor::draw_sound_looping_player(ui, tag, edit),
        (Some(Ok(_)), None) => note(ui, "Waiting for the level…"),
    }
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_SOUND);
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}

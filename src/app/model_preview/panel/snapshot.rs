//! The snapshot's controls: the camera of an object's header, which copies
//! what the viewport shows without its background, and its scale menu; and
//! the same menu for a level's View menu, whose snapshot keeps the scene
//! (`model_preview::snapshot`).

use blam_render::main::preview_load::LoadedPreview;
use blam_render::main::screenshot::SnapshotBackground;
use blam_render::render::views::render_view::ViewportResources;
use eframe::egui::{self, RichText, Ui};

use crate::app::model_preview::next::host::state::host;
use crate::app::model_preview::next::host::view::ViewHost;
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::model_preview::snapshot::{
    LARGE_SNAPSHOT_BYTES, NOTHING_DRAWN, SnapshotPhase, gigabytes, picture_size, snapshot_bytes, snapshot_size,
};
use crate::app::model_preview::state::PreviewTab;
use crate::app::status::Status;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, split_icon_dropdown_button};
use crate::app::ui_kit::style::{subtle_dark, text_dark};

/// The slider's reach; the number box takes any scale above 0.
const SLIDER_SCALES: std::ops::RangeInclusive<f32> = 0.1..=10.0;

/// The snapshot's split button for an object: the camera with the scale on
/// its main half, which copies the picture on screen, and a chevron that
/// opens the scale menu.
pub(in crate::app::model_preview) fn draw_snapshot_controls(ui: &mut Ui, tab: &mut PreviewTab, prefs: &mut ViewportPrefs) {
    draw_snapshot_controls_for(ui, tab, None, prefs);
}

pub(super) fn draw_snapshot_controls_for(
    ui: &mut Ui,
    tab: &mut PreviewTab,
    mesh: Option<&LoadedPreview>,
    prefs: &mut ViewportPrefs,
) {
    let picture = picture_size(&tab.views);
    let size = picture.map(|picture| snapshot_size(picture, prefs.snapshot_scale));
    let ready = size.is_some() && !tab.snapshot.busy();
    let label = scale_label(prefs.snapshot_scale);
    let (response, chevron, _) = split_icon_dropdown_button(ui, ButtonIcon::Camera, &label, ready, |ui| {
        ui.set_width(MENU_WIDTH);
        draw_progress(ui, &mut tab.snapshot);
        draw_scale_menu(ui, picture, &mut prefs.snapshot_scale, None);
    });
    let chevron = chevron.on_hover_text("The snapshot's size, as a scale of the viewport's");
    // Icons paint no text for a test to find them by.
    #[cfg(test)]
    ui.ctx().data_mut(|data| data.insert_temp(snapshot_chevron_id(), chevron.rect));
    #[cfg(not(test))]
    let _ = chevron;
    let response = match (progress(&tab.snapshot), size) {
        (Some(progress), _) => response.on_disabled_hover_text(progress),
        (None, None) => response.on_disabled_hover_text(NOTHING_DRAWN),
        (None, Some([width, height])) => {
            response.on_hover_text(format!("Copy the frame to the clipboard, without its background ({width} × {height})"))
        }
    };
    if response.clicked()
        && let Some(size) = size
    {
        // Out of the tab while it reads the rest of it.
        let mut phase = std::mem::take(&mut tab.snapshot);
        let said = phase.press(&tab.views, mesh.or_else(|| tab.shown()), size, prefs.snapshot_scale, SnapshotBackground::Transparent);
        tab.snapshot = phase;
        if said.is_some() {
            tab.asks.status = said;
        }
    }
}

/// The parts of a tab a level's snapshot works on.
pub(in crate::app::model_preview) struct LevelSnapshot<'a> {
    pub(in crate::app::model_preview) phase: &'a mut SnapshotPhase,
    /// The tab's `asks.status`.
    pub(in crate::app::model_preview) status: &'a mut Option<Status>,
    pub(in crate::app::model_preview) views: &'a ViewHost,
    pub(in crate::app::model_preview) shown: Option<&'a LoadedPreview>,
}

/// The items of a level's View menu for its snapshot: the scale, and the
/// button that copies the view as it stands, sky and all. It goes up to the
/// largest texture the device makes.
pub(in crate::app::model_preview) fn draw_level_snapshot_menu(ui: &mut Ui, of: &mut LevelSnapshot<'_>, prefs: &mut ViewportPrefs) {
    ui.set_width(MENU_WIDTH);
    draw_progress(ui, of.phase);
    let picture = picture_size(of.views);
    let most = host(ui.ctx()).and_then(|host| host.with_viewport(ViewportResources::snapshot_max_side));
    draw_scale_menu(ui, picture, &mut prefs.snapshot_scale, most);
    let busy = of.phase.busy();
    let Some(picture) = picture else {
        ui.add_enabled(false, egui::Button::new("Copy the view")).on_disabled_hover_text(NOTHING_DRAWN);
        return;
    };
    let scale = held_scale(picture, prefs.snapshot_scale, most);
    let size = snapshot_size(picture, scale);
    let text = format!("Copy the view ({} × {})", size[0], size[1]);
    if ui.add_enabled(!busy, egui::Button::new(text)).clicked() {
        let said = of.phase.press(of.views, of.shown, size, scale, SnapshotBackground::Scene);
        // One that asks for a second press has it here, in the open menu.
        if !matches!(of.phase, SnapshotPhase::Confirming(_)) {
            close_menu(ui);
        }
        if said.is_some() {
            *of.status = said;
        }
    }
    if matches!(of.phase, SnapshotPhase::Confirming(asked) if *asked == size) {
        ui.label(RichText::new("Press again to copy it").color(text_dark()).small());
    }
}

const MENU_WIDTH: f32 = 240.0;

/// `scale`, or the largest below it that keeps both sides of a snapshot of
/// `picture` within `most` pixels.
fn held_scale(picture: [u32; 2], scale: f32, most: Option<u32>) -> f32 {
    most.map_or(scale, |most| scale.min(most as f32 / picture[0].max(picture[1]).max(1) as f32))
}

/// What is happening to the snapshot on its way, if one is.
fn progress(phase: &SnapshotPhase) -> Option<String> {
    match phase {
        SnapshotPhase::Drawing { done, total, .. } => Some(format!("Drawing the snapshot: {done} of {total} tiles")),
        SnapshotPhase::Saving(_) => Some("Copying the last snapshot…".to_owned()),
        SnapshotPhase::Idle | SnapshotPhase::Confirming(_) | SnapshotPhase::Message(_) => None,
    }
}

/// How far the snapshot on its way is, and the button that stops it while it
/// is still being drawn.
fn draw_progress(ui: &mut Ui, phase: &mut SnapshotPhase) {
    let Some(text) = progress(phase) else { return };
    let mut cancel = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).color(text_dark()).small());
        cancel = matches!(phase, SnapshotPhase::Drawing { .. }) && ui.small_button("Cancel").clicked();
    });
    if cancel {
        *phase = SnapshotPhase::Idle;
    }
    ui.separator();
}

/// Where the snapshot's chevron was last drawn, for a test to press it.
#[cfg(test)]
pub(in crate::app) fn snapshot_chevron_id() -> egui::Id {
    egui::Id::unique("snapshot_chevron")
}

/// "1×", "2.5×", "0.25×": the scale as the menu's button shows it.
pub(in crate::app::model_preview) fn scale_label(scale: f32) -> String {
    let rounded = (scale * 100.0).round() / 100.0;
    format!("{rounded}×")
}

/// A scale typed into the number box: a finite number above 0, with or
/// without a trailing "×" or "x"; anything else is refused.
pub(in crate::app::model_preview) fn parse_scale(text: &str) -> Option<f32> {
    let text = text.trim().trim_end_matches(['×', 'x', 'X']).trim();
    text.parse::<f32>().ok().filter(|scale| scale.is_finite() && *scale > 0.0)
}

/// A whole number of pixels typed into a size box: above 0, else refused.
pub(in crate::app::model_preview) fn parse_pixels(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|pixels| *pixels > 0)
}

/// A text box showing `shown`, editable: what was typed, once Enter or a
/// click elsewhere commits it, if it was changed (a box left as it was
/// commits nothing, so a rounded width doesn't nudge the scale). Shows what
/// it was given again after.
fn committed_text(ui: &mut Ui, id: egui::Id, shown: &str, width: f32) -> Option<String> {
    let mut text = ui.data(|data| data.get_temp::<String>(id)).unwrap_or_else(|| shown.to_owned());
    let response = ui.add(egui::TextEdit::singleline(&mut text).desired_width(width).align(egui::Align2::LEFT_CENTER));
    if response.lost_focus() {
        ui.data_mut(|data| data.remove::<String>(id));
        (text.trim() != shown.trim()).then_some(text)
    } else {
        if response.has_focus() {
            ui.data_mut(|data| data.insert_temp(id, text));
        } else {
            ui.data_mut(|data| data.remove::<String>(id));
        }
        None
    }
}

/// The scale menu: a slider from 0.1× to 10×, a number box for any scale,
/// and the image's width and height, each editable, the other following at
/// the ratio of the `picture` on screen (both set the scale). `most`: the
/// longest side the image may have.
fn draw_scale_menu(ui: &mut Ui, picture: Option<[u32; 2]>, scale: &mut f32, most: Option<u32>) {
    ui.label(RichText::new("Snapshot scale").color(subtle_dark()).small());
    // Past its reach, the slider rests at its end; moving it sets the scale.
    let mut slid = scale.clamp(*SLIDER_SCALES.start(), *SLIDER_SCALES.end());
    ui.spacing_mut().slider_width = ui.available_width();
    let slider = ui.add(egui::Slider::new(&mut slid, SLIDER_SCALES).logarithmic(true).show_value(false));
    if slider.changed() {
        *scale = slid;
    }
    let id = ui.scope_id();
    // The labels in one column, so the boxes line up.
    let label = |ui: &mut Ui, text: &str| {
        ui.add_sized([36.0, ui.spacing().interact_size.y], egui::Label::new(text));
    };
    ui.horizontal(|ui| {
        label(ui, "Scale");
        let shown = scale_label(*scale);
        if let Some(typed) = committed_text(ui, id.with("snapshot_scale_box"), &shown, 80.0).as_deref().and_then(parse_scale) {
            *scale = typed;
        }
    });
    let Some(picture) = picture else {
        ui.label(RichText::new("the viewport's size, once it has drawn").color(text_dark()));
        return;
    };
    let held = held_scale(picture, *scale, most);
    let [width, height] = snapshot_size(picture, held);
    ui.horizontal(|ui| {
        label(ui, "Size");
        let typed_width = committed_text(ui, id.with("snapshot_width_box"), &width.to_string(), 60.0);
        ui.label("×");
        let typed_height = committed_text(ui, id.with("snapshot_height_box"), &height.to_string(), 60.0);
        // Either side sets the scale; the other follows at the picture's ratio.
        for (typed, edge) in [typed_width, typed_height].into_iter().zip(picture) {
            if let Some(pixels) = typed.as_deref().and_then(parse_pixels) {
                *scale = pixels as f32 / edge.max(1) as f32;
            }
        }
    });
    let mut notes = Vec::new();
    if let Some(most) = most
        && held < *scale
    {
        notes.push(format!("held to {most} pixels a side"));
    }
    let bytes = snapshot_bytes([width, height]);
    if bytes > LARGE_SNAPSHOT_BYTES {
        notes.push(format!("{}: asks first", gigabytes(bytes)));
    }
    if !notes.is_empty() {
        ui.label(RichText::new(notes.join(", ")).color(subtle_dark()).small());
    }
}

#[cfg(test)]
mod tests {
    use super::{held_scale, parse_pixels, parse_scale, scale_label};

    /// A level's snapshot stops at the device's largest texture, whichever
    /// side is the long one; an object's has no such end.
    #[test]
    fn a_levels_scale_stops_at_the_largest_texture() {
        assert_eq!(held_scale([1600, 900], 20.0, Some(16_000)), 10.0);
        assert_eq!(held_scale([900, 1600], 20.0, Some(16_000)), 10.0);
        assert_eq!(held_scale([1600, 900], 2.0, Some(16_000)), 2.0);
        assert_eq!(held_scale([1600, 900], 20.0, None), 20.0);
    }

    #[test]
    fn a_scale_is_a_number_above_zero() {
        assert_eq!(parse_scale("2"), Some(2.0));
        assert_eq!(parse_scale(" 2.5× "), Some(2.5));
        assert_eq!(parse_scale("40x"), Some(40.0));
        for refused in ["0", "-1", "abc", "", "inf", "NaN"] {
            assert_eq!(parse_scale(refused), None, "{refused:?}");
        }
        assert_eq!(scale_label(1.0), "1×");
        assert_eq!(scale_label(2.5), "2.5×");
        assert_eq!(scale_label(0.333), "0.33×");
        assert_eq!(parse_pixels(" 2160 "), Some(2160));
        for refused in ["0", "-5", "12.5", "abc", ""] {
            assert_eq!(parse_pixels(refused), None, "{refused:?}");
        }
    }
}

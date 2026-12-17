//! The animation player: the clip picker, the transport, the scrubber and its clock.

use crate::app::ui_kit::button_icons::{ButtonIcon, selectable_icon_button};
use crate::app::ui_kit::railed_slider;
use crate::app::ui_kit::style::{BUTTON_HEIGHT, subtle_dark, text_dark};
use blam_sim::game::game_time::AUTHORED_TICK_RATE;
use crate::app::model_preview::state::ModelPreviewState;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use blam_sim::animations::animation_playback::PreviewAnimationPlayback;
use crate::app::ui_kit::picker::{PickerButton, PickerSearch, searchable_picker};
use super::layout::PreviewPanel;
use super::section::{
    ModelPreviewSectionPart, animation_extra_header_height, draw_model_preview_section,
};
use eframe::egui;
use eframe::egui::{FontId, RichText, Ui, Vec2};

pub(in crate::app::model_preview) fn animation_frame_position(
    playback: &PreviewAnimationPlayback,
    pose_frames: usize,
) -> f32 {
    blam_sim::animations::animation_playback::playback_frame_position(playback, pose_frames)
}

pub(in crate::app::model_preview) fn animation_frame_label(
    position: f32,
    pose_frames: usize,
) -> String {
    let frame = if pose_frames > 0 {
        position.floor() as usize + 1
    } else {
        0
    };
    format!("{frame} / {pose_frames}")
}

/// Where each frame lands on the timeline slider in `rect`, whose value runs
/// 0..=`range_end`: along the handle's own travel, which egui insets from the
/// rect by the handle's radius at each end. Ticks closer than 3 points would
/// merge into a bar, so a long animation is ticked every 5th, 10th, 30th…
/// frame instead.
pub(in crate::app::model_preview) fn frame_tick_xs(
    rect: egui::Rect,
    handle_shape: egui::style::HandleShape,
    range_end: f32,
    pose_frames: usize,
) -> Vec<f32> {
    if pose_frames < 2 || range_end <= 0.0 {
        return Vec::new();
    }
    let radius = rect.height() / 2.5;
    let radius = match handle_shape {
        egui::style::HandleShape::Circle => radius,
        egui::style::HandleShape::Rect { aspect_ratio } => radius * aspect_ratio,
    };
    let travel = rect.x_range().shrink(radius);
    let per_frame = travel.span() / range_end;
    let Some(every) = [1usize, 5, 10, 30, 60, 150, 300, 600, 1500]
        .into_iter()
        .find(|&every| per_frame * every as f32 >= 3.0)
    else {
        return Vec::new();
    };
    (0..pose_frames)
        .step_by(every)
        .map(|frame| travel.min + per_frame * frame as f32)
        .collect()
}

pub(in crate::app::model_preview) fn animation_header_group(
    ui: &mut Ui,
    width: f32,
    add_contents: impl FnOnce(&mut Ui),
) {
    ui.allocate_ui_with_layout(
        Vec2::new(width, BUTTON_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        add_contents,
    );
}

#[cfg(test)]
thread_local! {
    /// Clip rows built (labelled and laid out) by the picker, for the test
    /// that an open list builds only the rows in view.
    pub(in crate::app::model_preview) static CLIP_ROWS_BUILT: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// The clip picker. Its search matches names ASCII-case-insensitively in
/// place, so a typed search lowercases no clip name; an open list builds only
/// the rows in view, giving the rest their height alone, as a graph can list
/// thousands of clips.
pub(in crate::app::model_preview) fn draw_animation_combo(
    ui: &mut Ui,
    entry_key: &str,
    animations: &[PreviewAnimationEntry],
    hidden: &std::collections::BTreeSet<usize>,
    playback: &mut PreviewAnimationPlayback,
    width: f32,
) {
    let selected_text = playback
        .selected
        .and_then(|index| animations.get(index))
        .map(|entry| entry.name.as_str())
        .unwrap_or("<None>");
    let popup_id = ui.make_persistent_id(("model_animation_popup", entry_key));
    // The hidden set comes from the graph, read apart from this list.
    let shown = animations.len() - hidden.range(..animations.len()).count();
    let picked = searchable_picker(
        ui,
        PickerButton {
            popup_id,
            label: selected_text,
            count: Some(shown),
            width,
            foreground: text_dark(),
            enabled: shown > 0,
        },
        PickerSearch {
            salt: ANIMATION_SEARCH_SALT,
            hint: "search animations…",
            max_height: 300.0,
            empty: "No animations match.",
            clear_on_open: false,
        },
        |ui, search| {
            let row_height_id = popup_id.with("row_height");
            let row_height: Option<f32> = ui.data(|data| data.get_temp(row_height_id));
            let visible = ui.clip_rect();
            let mut choice = None;
            let mut shown = 0;
            for (index, row) in animations.iter().enumerate() {
                if hidden.contains(&index)
                    || !crate::app::browser::contains_ignore_ascii_case(&row.name, &search.query)
                {
                    continue;
                }
                shown += 1;
                let selected = playback.selected == Some(index);
                // A row out of view takes its height and nothing else; the
                // selected one is built as the list opens, to scroll to it.
                if let Some(height) = row_height
                    && !(search.just_opened && selected)
                {
                    let top = ui.cursor().top();
                    if top > visible.bottom() || top + height < visible.top() {
                        ui.allocate_space(Vec2::new(ui.available_width(), height));
                        continue;
                    }
                }
                #[cfg(test)]
                CLIP_ROWS_BUILT.with(|built| built.set(built.get() + 1));
                let label = if row.playable {
                    format!("{}  ({} · {} frames)", row.name, row.kind, row.frame_count)
                } else {
                    format!("{}  (no data)", row.name)
                };
                let response = ui.add_enabled(row.playable, egui::Button::selectable(selected, label));
                // Measured from the rows built, so a new style or zoom
                // corrects it the next frame.
                if row_height != Some(response.rect.height()) {
                    ui.data_mut(|data| data.insert_temp(row_height_id, response.rect.height()));
                }
                if search.pick(ui, &response, selected) {
                    choice = Some(index);
                }
            }
            (choice, shown)
        },
    );
    if let Some(index) = picked.choice {
        playback.selected = Some(index);
        playback.pose = None;
        playback.time = 0.0;
        playback.playing = false;
        playback.stopped = false;
        // Picked, not carried: it plays from the top.
        playback.resume_on_decode = false;
        playback.error = None;
    }
}

/// Where the clip picker keeps its search, under its popup's id.
pub(in crate::app::model_preview) const ANIMATION_SEARCH_SALT: &str = "entry_search";

/// How far the selected clip runs, for the player's controls.
pub(in crate::app::model_preview) struct ClipFrames {
    pose_frames: usize,
    controls_enabled: bool,
    last_frame: f32,
}

/// The Animation Player body's inner height: the scrubber, and a line for a
/// clip's error under it.
pub(in crate::app::model_preview) const ANIMATION_BODY_HEIGHT: f32 = 44.0;

/// The Animation Player card's fixed height on a page `width` wide: its
/// header, with the rows it wraps to, over its body and the body's margins.
pub(in crate::app::model_preview) fn animation_card_height(width: f32) -> f32 {
    40.0 + animation_extra_header_height(width) + ANIMATION_BODY_HEIGHT + 16.0
}

/// The Animation Player card, docked along the bottom of the panel at a
/// fixed height, the full page width.
pub(in crate::app::model_preview) fn draw_animation_player(
    ui: &mut Ui,
    panel: &PreviewPanel<'_>,
    state: &mut ModelPreviewState,
) {
    let body = Some(ANIMATION_BODY_HEIGHT);
    draw_model_preview_section(ui, "Animation Player", body, |ui, part| {
        let animations = panel
            .data
            .animations
            .as_deref()
            .map_or(&[][..], Vec::as_slice);
        let pose_frames = state
            .animation
            .pose
            .as_ref()
            .map(|pose| pose.frames.len())
            .unwrap_or(0);
        let controls_enabled = state.animation.selected.is_some() && pose_frames > 0;
        let last_frame = pose_frames.saturating_sub(1) as f32;
        let frames = ClipFrames {
            pose_frames,
            controls_enabled,
            last_frame,
        };
        if part == ModelPreviewSectionPart::Header {
            draw_animation_header(ui, panel, animations, state, &frames);
        } else {
            draw_animation_scrubber(ui, state, &frames);
        }
    });
}

/// The Animation Player's header: the clip picker, the transport buttons,
/// the speed and the frame position.
pub(in crate::app::model_preview) fn draw_animation_header(
    ui: &mut Ui,
    panel: &PreviewPanel<'_>,
    animations: &[PreviewAnimationEntry],
    state: &mut ModelPreviewState,
    frames: &ClipFrames,
) {
    let ClipFrames {
        pose_frames,
        controls_enabled,
        last_frame,
        ..
    } = *frames;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        // Wrapped rows a whole header row apart, each centred in its own.
        ui.spacing_mut().item_spacing.y = super::section::HEADER_ROW_HEIGHT - BUTTON_HEIGHT;
        let loading = state.animation.selected.is_some()
            && state.animation.pose.is_none()
            && state.animation.error.is_none();
        let spinner_width = if loading { 20.0 } else { 0.0 };
        let combo_width = if ui.available_width() >= 600.0 {
            340.0
        } else {
            240.0_f32.min((ui.available_width() - spinner_width).max(1.0))
        };
        animation_header_group(ui, combo_width + spinner_width, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_enabled_ui(!animations.is_empty(), |ui| {
                let no_clips = std::collections::BTreeSet::new();
                let hidden = panel
                    .data
                    .own_hidden_clips()
                    .or_else(|| {
                        panel
                            .data
                            .weapons
                            .as_ref()
                            .map(|weapons| &weapons.hidden_clips)
                    })
                    .unwrap_or(&no_clips);
                draw_animation_combo(
                    ui,
                    &panel.entry.key,
                    animations,
                    hidden,
                    &mut state.animation,
                    combo_width,
                );
            });
            if loading {
                ui.spinner();
            }
        });
        animation_header_group(ui, 112.0, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // One button that plays, and pauses while playing.
            let (icon, hover) = if state.animation.playing {
                (ButtonIcon::Pause, "Pause")
            } else {
                (ButtonIcon::Play, "Play")
            };
            if selectable_icon_button(ui, icon, hover, false, controls_enabled).clicked() {
                if state.animation.playing {
                    state.animation.playing = false;
                    state.animation.stopped = false;
                } else {
                    state.animation.playing = true;
                    state.animation.stopped = false;
                    // Play at the end of a non-looping clip restarts it.
                    if !state.animation.looped
                        && state.animation.time * AUTHORED_TICK_RATE >= last_frame
                    {
                        state.animation.time = 0.0;
                    }
                }
            }
            if selectable_icon_button(
                ui,
                ButtonIcon::Stop,
                "Stop and return to the default pose",
                state.animation.stopped,
                controls_enabled,
            )
            .clicked()
            {
                state.animation.playing = false;
                state.animation.stopped = true;
                state.animation.time = 0.0;
            }
            ui.spacing_mut().item_spacing.x = 8.0;
            if selectable_icon_button(
                ui,
                ButtonIcon::Loop,
                "Loop animation",
                state.animation.looped,
                controls_enabled,
            )
            .clicked()
            {
                state.animation.looped = !state.animation.looped;
            }
            if selectable_icon_button(
                ui,
                ButtonIcon::Function,
                "Interpolate between frames (off: step frame by frame)",
                state.animation.interpolate,
                controls_enabled,
            )
            .clicked()
            {
                state.animation.interpolate = !state.animation.interpolate;
            }
        });
        let speed_label_width = ui
            .painter()
            .layout_no_wrap(
                "Speed".to_owned(),
                FontId::proportional(12.0),
                subtle_dark(),
            )
            .size()
            .x;
        animation_header_group(ui, speed_label_width + 4.0 + 48.0, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new("Speed").color(subtle_dark()));
            ui.add_enabled_ui(controls_enabled, |ui| {
                ui.add_sized(
                    Vec2::new(48.0, BUTTON_HEIGHT),
                    egui::DragValue::new(&mut state.animation.speed)
                        .range(0.05..=4.0)
                        .speed(0.02)
                        .max_decimals(2)
                        .suffix("×"),
                );
            });
        });
        let frame_position = animation_frame_position(&state.animation, pose_frames);
        ui.add(
            egui::Label::new(
                RichText::new(animation_frame_label(frame_position, pose_frames))
                    .color(subtle_dark()),
            )
            .wrap_mode(egui::TextWrapMode::Extend),
        );
    });
}

/// The Animation Player's body: the frame scrubber with its ticks, the
/// playback clock, and the clip's error.
pub(in crate::app::model_preview) fn draw_animation_scrubber(
    ui: &mut Ui,
    state: &mut ModelPreviewState,
    frames: &ClipFrames,
) {
    let ClipFrames {
        pose_frames,
        controls_enabled,
        last_frame,
    } = *frames;
    ui.scope(|ui| {
        let mut scrub = animation_frame_position(&state.animation, pose_frames);
        ui.spacing_mut().slider_width = (ui.available_width() - 2.0).max(1.0);
        let mut slider = egui::Slider::new(&mut scrub, 0.0..=last_frame.max(1.0)).show_value(false);
        if !state.animation.interpolate {
            slider = slider.step_by(1.0);
        }
        let handle_shape = ui.style().visuals.handle_shape;
        let response = railed_slider(ui, slider, controls_enabled, |rect| {
            let rail_y = rect.center().y;
            let stroke = egui::Stroke::new(1.0, subtle_dark());
            frame_tick_xs(rect, handle_shape, last_frame.max(1.0), pose_frames)
                .into_iter()
                .map(|x| {
                    egui::Shape::line_segment(
                        [egui::pos2(x, rail_y - 5.0), egui::pos2(x, rail_y + 5.0)],
                        stroke,
                    )
                })
                .collect()
        });
        if response.changed() {
            state.animation.time = scrub / AUTHORED_TICK_RATE;
            state.animation.playing = false;
            state.animation.stopped = false;
        }
        if controls_enabled && state.animation.playing {
            let pass = crate::app::ui_kit::frame_pass(ui.ctx());
            let dt = ui.input(|input| input.stable_dt).min(0.1);
            advance_playback_clock(&mut state.animation, pass, dt, pose_frames, last_frame);
            ui.ctx().request_repaint();
        }
    });
    if let Some(error) = state.animation.error.clone() {
        ui.label(RichText::new(error).color(crate::app::ui_kit::panel_error_text()));
    }
}

/// Move a playing animation's clock on by `dt`, once per egui pass however
/// many panes draw it (they share the state), wrapping or stopping at the end.
pub(in crate::app::model_preview) fn advance_playback_clock(
    playback: &mut PreviewAnimationPlayback,
    pass: u64,
    dt: f32,
    frames: usize,
    last_frame: f32,
) {
    if playback.advanced_in_pass == Some(pass) {
        return;
    }
    playback.advanced_in_pass = Some(pass);
    playback.time += dt * playback.speed.max(0.0);
    if playback.looped {
        // The clip's frame count as it is, not rebuilt from a duration.
        if frames > 0 {
            let position = playback.time * AUTHORED_TICK_RATE;
            playback.time =
                blam_sim::animations::animation_playback::looped_frame_position(playback, position, frames)
                    / AUTHORED_TICK_RATE;
        }
    } else if playback.time * AUTHORED_TICK_RATE >= last_frame {
        playback.time = last_frame / AUTHORED_TICK_RATE;
        playback.playing = false;
    }
}

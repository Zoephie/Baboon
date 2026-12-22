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
use crate::app::audio::scene::{ClipMotion, ClipPlay};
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
    // The clip's frames for scene sound's cue crossings: where a looping
    // clip continues from, or its end for one that does not loop.
    let frame_count = pose_frames as f32;
    let loop_frame = if state.animation.looped {
        state.animation.pose.as_ref().map_or(0, |pose| pose.loop_frame).min(pose_frames.saturating_sub(1)) as f32
    } else {
        frame_count
    };
    // `reverse`: the clip travelled from `to` back to `from` (a scrub to an
    // earlier frame; playback never runs backwards, its speed is clamped
    // at 0). Contract 1: the cues carry the direction.
    // `ended`: a clip that does not loop reached its end and stopped this
    // pass; its terminal frames cross once (`ClipPlay::ended`).
    let clip = |from: f32, to: f32, reverse: bool, ended: bool| ClipPlay { name: String::new(), from, to, frame_count, loop_frame, reverse, ended };
    ui.scope(|ui| {
        let mut scrub = animation_frame_position(&state.animation, pose_frames);
        let scrubbed_from = scrub;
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
            // A scrub crosses no cue (spec §4.3) unless frame audition asks.
            state.scene_sound.clip = ClipMotion::Scrubbed(clip(scrubbed_from.min(scrub), scrubbed_from.max(scrub), scrub < scrubbed_from, false));
        }
        if controls_enabled && state.animation.playing {
            let pass = crate::app::ui_kit::frame_pass(ui.ctx());
            let dt = ui.input(|input| input.stable_dt).min(0.1);
            if let Some((from, to)) = advance_playback_clock(&mut state.animation, pass, dt, pose_frames, last_frame) {
                let ended = played_to_its_end(&state.animation);
                state.scene_sound.clip = ClipMotion::Played(clip(from, to, false, ended));
            }
            ui.ctx().request_repaint();
        }
    });
    if let Some(error) = state.animation.error.clone() {
        ui.label(RichText::new(error).color(crate::app::ui_kit::panel_error_text()));
    }
}

/// Move a playing animation's clock on by `dt`, once per egui pass however
/// many panes draw it (they share the state), wrapping or stopping at the end.
///
/// Returns the frames the clip travelled, **unwrapped** (scene sound's cue
/// crossings, spec `integration.md` "Object player"): from where it was to
/// where it got before wrapping, so a step that wraps reports `to` past the
/// clip's end and the crossings after the loop frame are found on the next
/// lap. A clip that does not loop reports how far its time ran, and the
/// advance that stops it at its end completes it ([`played_to_its_end`]):
/// its terminal frames, the last one's cue among them, cross then, up to its
/// frame count and no further (`ClipPlay::ended`). `None` when the clock
/// had already moved this pass.
pub(in crate::app::model_preview) fn advance_playback_clock(
    playback: &mut PreviewAnimationPlayback,
    pass: u64,
    dt: f32,
    frames: usize,
    last_frame: f32,
) -> Option<(f32, f32)> {
    if playback.advanced_in_pass == Some(pass) {
        return None;
    }
    playback.advanced_in_pass = Some(pass);
    let from = playback.time * AUTHORED_TICK_RATE;
    playback.time += dt * playback.speed.max(0.0);
    let unwrapped = playback.time * AUTHORED_TICK_RATE;
    if playback.looped {
        // The clip's frame count as it is, not rebuilt from a duration.
        if frames > 0 {
            playback.time =
                blam_sim::animations::animation_playback::looped_frame_position(playback, unwrapped, frames)
                    / AUTHORED_TICK_RATE;
        }
        Some((from, unwrapped))
    } else {
        if unwrapped >= last_frame {
            playback.time = last_frame / AUTHORED_TICK_RATE;
            playback.playing = false;
        }
        // The true travel, even past the end: the cue times map over it, and
        // the completion's terminal crossings stop at the clip's end
        // (`ClipPlay::ended`).
        Some((from, unwrapped))
    }
}

/// Whether the clock's advance just now completed the clip naturally: a clip
/// that does not loop stops at its end ([`advance_playback_clock`]), and
/// only that stop leaves it not playing after an advance (`ClipPlay::ended`:
/// the terminal cue fires once, on that completion alone).
pub(in crate::app::model_preview) fn played_to_its_end(playback: &PreviewAnimationPlayback) -> bool {
    !playback.looped && !playback.playing
}

/// Scene sound for the object preview (unified sound engine spec §10.1, the
/// object player): ask for the object's sound plan when the loaded object,
/// its variant, the tab's language or a setting the plan is read with
/// changed (read off the UI thread: the object at the origin, its selected
/// variant's children, its graph's cues, its effect attachments); then step
/// the object's world clock by the frame time (at most 0.1 s, the preview's
/// hitch cap) and publish the step with the orbit camera as the listener
/// and what the clip did: played over an unwrapped interval (its cues
/// cross, on the standalone root), scrubbed (a seek: no cues, unless frame
/// audition), or nothing (paused, stopped). Once a pass, however many panes
/// draw the tab.
///
/// The world's time is not the clip's: a scrub marks the world clock's step
/// a seek at its own tick (`WorldClock::seek` to `now`), so nothing that
/// already happened replays, and the world's time never runs backwards.
pub(in crate::app::model_preview) fn publish_object_sound(
    ctx: &egui::Context,
    panel: &PreviewPanel<'_>,
    state: &mut ModelPreviewState,
    group: Option<&str>,
    edit: &crate::app::editor::FieldEditContext<'_>,
) {
    use crate::app::audio::scene::{self, KitRoots, PlaybackKey, Replace, SceneTick};
    use blam_sim::sound::sound_commands::ListenerState;
    use std::hash::{Hash, Hasher};
    let clip = std::mem::take(&mut state.scene_sound.clip);
    if !scene::enabled(ctx) {
        state.scene_sound = Default::default();
        return;
    }
    let (Some(kit), Some(game), Some(tags_root), Some(definitions_root), Some(group)) =
        (edit.kit, panel.source_game, edit.tags_root, edit.definitions_root, group)
    else {
        return;
    };
    // Only an object has a sound world (a bare model, a render model or a
    // structure has no gameplay owner, spec §5.1).
    if blam_sim::objects::object_types::object_type_of_group(game, group).is_none() {
        return;
    }
    let pass = crate::app::ui_kit::frame_pass(ctx);
    if state.scene_sound.pass == Some(pass) {
        return;
    }
    state.scene_sound.pass = Some(pass);
    let key = PlaybackKey { kit, key: panel.entry.key.clone() };
    let variant = state.selected_variant.and_then(|index| panel.data.variants.get(index)).map(|variant| variant.name.clone());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    panel.data.geometry_id.hash(&mut hasher);
    variant.hash(&mut hasher);
    // The weapons the drawing holds: each is a sound owner of its own under
    // the unit (blam-sim `sound_scene`, `PlannedOwner::held`). Halo CE's is
    // the one `load_ce_object` hung in the hand (a biped's picked weapon,
    // another unit's first); Halo 2 on, the picked primary and secondary
    // the load attached (`attach_unit_weapons`).
    let held: [Option<String>; 2] = if game == blam_tags::game::GameId::HaloCe {
        [panel.data.object.ce.attached.first().map(|attached| attached.path.clone()), None]
    } else {
        [state.loaded.weapon.clone(), state.loaded.secondary_weapon.clone()]
    };
    held.hash(&mut hasher);
    if let Some(stamp) = scene::wants_plan(ctx, &key, hasher.finish(), edit.sound.language) {
        let roots = KitRoots { tags_root: tags_root.to_path_buf(), definitions_root: definitions_root.to_path_buf(), game };
        let path = scene::tag_path_of(&panel.entry.display_path);
        let source = scene::ObjectJobSource { group: group.to_owned(), path, document: panel.tag.clone(), loaded: panel.data.object.clone(), variant, held };
        let job = scene::object_job(roots, source, scene::owner_functions_of(ctx, &key));
        // One object, one root: a new load or variant reconciles (the root
        // keeps its identity; changed children retire, new ones start).
        scene::request_plan(ctx, key.clone(), stamp, Replace::Reconcile, edit.sound.language.map(str::to_owned), job);
    }
    // The listener: the orbit camera's eye, looking along its view.
    let camera = crate::app::model_preview::viewport::camera::PreviewCamera::new(
        panel.data,
        state,
        egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(1.0)),
    );
    let projection = camera.projection();
    let position = blam_sim::camera::orbiting_camera::eye_position(&projection);
    // A jump (a reset, a frame-all): farther than the orbit's diameter.
    let orbit_radius = (0..3).map(|axis| (position[axis] - projection.center[axis]).powi(2)).sum::<f32>().sqrt();
    let listener_teleported = scene::orbit_listener_jumped(state.scene_sound.listener, position, orbit_radius);
    state.scene_sound.listener = Some(position);
    let forward = blam_sim::camera::orbiting_camera::unrotate_view_vector(state.yaw, state.pitch, [0.0, 1.0, 0.0]);
    let up = blam_sim::camera::orbiting_camera::unrotate_view_vector(state.yaw, state.pitch, [0.0, 0.0, 1.0]);
    // The clip's name, for its cues.
    let name = state
        .animation
        .selected
        .and_then(|index| panel.data.animations.as_deref().and_then(|animations| animations.get(index)))
        .map(|entry| entry.name.clone())
        .unwrap_or_default();
    let clip = match clip {
        ClipMotion::Played(clip) if !name.is_empty() => ClipMotion::Played(ClipPlay { name, ..clip }),
        ClipMotion::Scrubbed(clip) if !name.is_empty() => ClipMotion::Scrubbed(ClipPlay { name, ..clip }),
        _ => ClipMotion::None,
    };
    let clock = state.scene_sound.clock.get_or_insert_with(|| blam_sim::game::world_clock::WorldClock::for_game(game));
    if matches!(clip, ClipMotion::Scrubbed(_)) {
        let now = clock.now();
        clock.seek(now);
    }
    let dt = ctx.input(|input| input.stable_dt).clamp(0.0, 0.1);
    let step = clock.accept(f64::from(dt), 0.1);
    // The root's speed over what the clip played (`root_speed`), and
    // whether it moved at all: a step the clip moved in sends the root's
    // pose, so the speed it carries is this step's, never a stale one.
    let speed = root_speed(&clip, state.animation.pose.as_deref(), state.animation.selected);
    let moved = !matches!(clip, ClipMotion::None);
    // Before the root's inputs: both read whether the plan's inputs are new.
    let nested_functions = nested_inputs(ctx, &key, panel.data, state);
    let owners = root_inputs(ctx, &key, panel.data, state, speed, moved);
    scene::publish(
        ctx,
        SceneTick {
            key,
            source: scene::SceneTickSource::Standalone,
            step,
            listener: ListenerState { position, forward, up, velocity: [0.0; 3], scale: 1.0 },
            listener_teleported,
            listener_cluster: Default::default(),
            // A standalone object has no level weather (readiness-reach.md:
            // an isolated object supplies no scenario palette, weather or
            // room).
            weather: None,
            // Nor rain: dry unless the card's Raining override says so.
            raining: None,
            owners,
            // The variant children's and held weapons', by locator
            // (`nested_inputs`).
            nested_functions,
            removed: Vec::new(),
            // The opened object is refreshed every step: nothing hides it
            // from the simulation.
            skipped: Vec::new(),
            clip,
            paused: false,
            focused: edit.sound.has_focus,
        },
    );
}

/// The standalone root's pose for its world when what the plan asks of it
/// changed (`scene::owner_inputs_of`), then its variant children's: its
/// markers where the animated pose puts them (`ce-moving-marker.md`: a
/// marker follows its node; the first of each name among those the region
/// selection shows, as the game finds a marker by name under the drawn
/// permutations), and the object function values its loops read, from the
/// panel's function inputs (an untouched input reads its idle value,
/// `vehicle-inputs.md`). Halo CE's are the object's `A out` … `D out` as
/// the CE panel's inputs and shots evaluate them (`object_states`, the
/// opened object's: `scene::ce_function_values_active`). In every title an
/// inactive one goes as NaN whatever its magnitude. The root stands at the
/// origin. Empty when nothing changed since the last one sent.
///
/// The variant children hang from the root's posed markers
/// (`scene::child_poses`, contract 6): each pose of the root sent moves
/// them with the marker they are mounted on, so they follow its animation.
///
/// `speed` is the root's ground speed this step ([`root_speed`],
/// `OwnerPose::speed`). The sound world keeps the speed of the last pose
/// sent, so a step in which the clip `moved` (played or scrubbed) sends the
/// pose whatever else changed: its foot contacts read this step's speed (or
/// none, for a scrub or a clip without movement), not a previous clip's.
fn root_inputs(
    ctx: &egui::Context,
    key: &crate::app::audio::scene::PlaybackKey,
    data: &crate::app::model_preview::data::ModelPreviewData,
    state: &mut ModelPreviewState,
    speed: Option<f32>,
    moved: bool,
) -> Vec<blam_sim::sound::sound_world::OwnerPose> {
    use blam_sim::sound::sound_world::{OwnerPose, OwnerRef};
    let Some((inputs, revision)) = crate::app::audio::scene::owner_inputs_of(ctx, key) else { return Vec::new() };
    let Some(root) = inputs.iter().find(|inputs| inputs.level_object.is_none()) else { return Vec::new() };
    let fresh = state.scene_sound.inputs_revision != Some(revision);
    let markers = if root.markers { root_posed_markers(data, state) } else { Vec::new() };
    // Node zero where the pose puts it, for an owner that places sound at
    // markers: Halo 2, Halo 3 and ODST play a named marker the model lacks
    // at node zero, not at the object point (`OwnerPose::node_zero`,
    // family-lifetimes.md; blam-sim `sound_world.rs` reads it for those
    // titles only).
    let node_zero = if root.markers { root_node_zero(data, state) } else { None };
    let time = ctx.input(|input| input.time % 3600.0) as f32;
    let functions = root_function_values(data, state, &root.functions, time);
    let sound = &mut state.scene_sound;
    if !fresh && !moved && markers == sound.sent_markers && crate::app::audio::scene::same_functions(&functions, &sound.sent_functions) && node_zero == sound.sent_node_zero {
        return Vec::new();
    }
    sound.inputs_revision = Some(revision);
    sound.sent_markers.clone_from(&markers);
    sound.sent_functions.clone_from(&functions);
    sound.sent_node_zero = node_zero;
    let transform = blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
    let mut poses = Vec::with_capacity(1 + root.children.len());
    if !root.children.is_empty() {
        // The rest markers, for a mount the plan did not find (the root
        // not planned): the model's markers unanimated.
        let rest = if root.children.iter().any(|mount| mount.frame == crate::app::audio::scene::MountFrame::Rest) { root_rest_markers(data, state) } else { Vec::new() };
        poses.extend(crate::app::audio::scene::child_poses(&transform, &markers, &rest, &root.children, fresh));
    }
    poses.insert(0, OwnerPose { owner: OwnerRef::Root, transform, markers, functions, node_zero, teleported: fresh, speed });
    poses
}

/// The opened object's `names` at `time` from the panel's inputs, as
/// [`root_inputs`] says. An inactive one goes as NaN (the sound world's
/// "inactive"): a looping attachment's gate is the active bit, not the
/// value (`values_with_activity`).
fn root_function_values(data: &crate::app::model_preview::data::ModelPreviewData, state: &ModelPreviewState, names: &[String], time: f32) -> Vec<(String, f32)> {
    if names.is_empty() {
        return Vec::new();
    }
    if data.object.ce.functions.is_some() {
        // Halo CE: the opened object's outputs (the first state).
        let states = blam_sim::objects::objects_halo1::object_states(&data.object, data.geometry_id, &state.ce.function_inputs, &state.ce.shots, time);
        return states.first().map_or_else(Vec::new, |own| crate::app::audio::scene::ce_function_values_active(names, own.outputs, own.active));
    }
    let Some(functions) = &data.object_functions else { return Vec::new() };
    functions
        .values_with_activity(&state.function_inputs, data.geometry_id, names, time, 0)
        .into_iter()
        .map(|(name, value, active)| {
            let sample = state.function_inputs.sound_value(data.geometry_id, &name, value, active);
            (name, sample)
        })
        .collect()
}

/// The function values of the standalone object's variant children and held
/// weapons (`OwnerInputs::nested`, owners or not: a silent turret between
/// the opened vehicle and its light answers the light), at the preview's
/// time by locator (`SceneTick::nested_functions`,
/// `SoundWorld::set_object_functions`). The preview keeps no object of
/// their own (their drawing is folded into the root's), so each is the
/// definition the plan's job read by the plan's walk
/// (`scene::rest_functions_of`): its functions under the variant it is made
/// as, a variant child asking its parents for a name it does not answer up
/// to the opened object, whose value the Object Functions card's inputs
/// move (Halo 2 `object_get_function_value` `0x86F2F0`, Ares
/// `objects.cpp:4076`). Halo CE has no variant children, and the weapon in
/// the hand is the one the drawing evaluates (`object_states`' second).
/// Each is sent again only when its values change, or a new plan landed.
fn nested_inputs(
    ctx: &egui::Context,
    key: &crate::app::audio::scene::PlaybackKey,
    data: &crate::app::model_preview::data::ModelPreviewData,
    state: &mut ModelPreviewState,
) -> Vec<crate::app::audio::scene::NestedFunctions> {
    use crate::app::audio::scene;
    let Some((inputs, revision)) = scene::owner_inputs_of(ctx, key) else { return Vec::new() };
    let Some(root) = inputs.iter().find(|inputs| inputs.level_object.is_none()) else { return Vec::new() };
    if state.scene_sound.inputs_revision != Some(revision) {
        state.scene_sound.sent_nested.clear();
    }
    if root.nested.is_empty() {
        return Vec::new();
    }
    let table = scene::rest_functions_of(ctx, key);
    let time = ctx.input(|input| input.time % 3600.0) as f32;
    let mut out = Vec::new();
    for child in &root.nested {
        let values = if child.slots.is_empty() {
            // The opened object itself, answering its children while it
            // makes no sound.
            root_function_values(data, state, &child.functions, time)
        } else if !data.object.ce.attached.is_empty() {
            let states = blam_sim::objects::objects_halo1::object_states(&data.object, data.geometry_id, &state.ce.function_inputs, &state.ce.shots, time);
            states.get(1).map_or_else(Vec::new, |held| scene::ce_function_values_active(&child.functions, held.outputs, held.active))
        } else if let Some(table) = &table {
            let of_root = |name: &str| {
                let values = data.object_functions.as_ref().map(|functions| functions.values_with_activity(&state.function_inputs, data.geometry_id, &[name.to_owned()], time, 0));
                values.and_then(|values| values.first().map(|(_, value, active)| (*value, *active))).unwrap_or((0.0, false))
            };
            table.nested_values(&child.locator, &child.functions, time, &of_root)
        } else {
            continue;
        };
        scene::send_nested(&mut state.scene_sound.sent_nested, &child.locator, values, &mut out);
    }
    out
}

/// The root's ground speed over the step the clip played, world units per
/// second (`OwnerPose::speed`, which `sound_scene::footstep_gait` compares
/// with the game's gait rule: H2 on run above 1.5 world units a second,
/// footfalls.md "Gait"): the clip's horizontal root movement over the
/// frames the step crossed (the summed `dx`, `dy`, `RootMovement::
/// horizontal_speed`) over the clip seconds they take at the authored 30
/// frames a second, so the preview's playback rate does not change the
/// gait.
///
/// **[inferred]**: the game reads the unit's physical speed; the preview
/// plays the clip in place and has none, so the clip's authored root travel
/// stands for it (a locomotion cycle's movement data is the speed it was
/// made for). Horizontal only: whether the native speed counts the vertical
/// was not traced.
///
/// `None` (the animation name stands in, labelled a preview override) for a
/// step that did not play forward (paused, stopped, a scrub or seek), a
/// pose that is not the selected clip's yet, or a clip with no movement
/// data (an overlay or replacement, or Halo CE, whose gait byte and not a
/// speed picks walk or run and whose decoder carries no movement).
fn root_speed(
    clip: &ClipMotion,
    pose: Option<&blam_sim::animations::animation_pose::PreviewAnimationPose>,
    selected: Option<usize>,
) -> Option<f32> {
    let ClipMotion::Played(play) = clip else { return None };
    if play.reverse {
        return None;
    }
    let pose = pose.filter(|pose| Some(pose.animation_index) == selected)?;
    pose.movement.horizontal_speed(play.from, play.to, play.frame_count, play.loop_frame, AUTHORED_TICK_RATE)
}

/// The root's node zero in object space (the object stands at the origin)
/// as the preview poses it: the animated and hand-posed node matrices
/// (`posed_node_matrices`), else the animation's or the bind pose
/// (`pose_beneath`). `None` for a model without nodes (or more than the
/// preview skins), where the object point stands in.
fn root_node_zero(data: &crate::app::model_preview::data::ModelPreviewData, state: &ModelPreviewState) -> Option<[f32; 12]> {
    use crate::app::model_preview::animation::{pose_beneath, posed_node_matrices};
    let matrices = posed_node_matrices(data, state).unwrap_or_else(|| pose_beneath(data, state));
    matrices.first().map(node_frame)
}

/// A node's world matrix (`Matrix4`, rows) as the sound world's 3×4 frame
/// (forward, left, up, then the position).
fn node_frame(matrix: &blam_tags::math::matrix_math::Matrix4) -> [f32; 12] {
    use blam_tags::math::matrix_math::{axis_of, frame, place_of};
    frame([axis_of(matrix, 0), axis_of(matrix, 1), axis_of(matrix, 2)], place_of(matrix), 1.0)
}

/// The root's markers in object space at rest (no animation), the first of
/// each name among those the region selection shows.
fn root_rest_markers(data: &crate::app::model_preview::data::ModelPreviewData, state: &ModelPreviewState) -> Vec<(String, [f32; 12])> {
    use crate::app::model_preview::viewport::{animated_marker_transform, marker_shown};
    let mut out: Vec<(String, [f32; 12])> = Vec::new();
    for marker in &data.model.markers {
        if !marker_shown(marker, &state.region_selections) || out.iter().any(|(name, _)| name.eq_ignore_ascii_case(&marker.name)) {
            continue;
        }
        let (position, axes) = animated_marker_transform(marker, None);
        out.push((marker.name.clone(), blam_tags::math::matrix_math::frame(axes, position, 1.0)));
    }
    out
}

/// The root's markers in object space (the object stands at the origin)
/// where the animated pose puts them: the first of each name among the
/// markers the region selection shows.
fn root_posed_markers(data: &crate::app::model_preview::data::ModelPreviewData, state: &ModelPreviewState) -> Vec<(String, [f32; 12])> {
    use crate::app::model_preview::viewport::{animated_marker_transform, marker_shown};
    let rows = crate::app::model_preview::animation::animation_skinning_rows(data, state);
    let mut out: Vec<(String, [f32; 12])> = Vec::new();
    for marker in &data.model.markers {
        if !marker_shown(marker, &state.region_selections) || out.iter().any(|(name, _)| name.eq_ignore_ascii_case(&marker.name)) {
            continue;
        }
        let (position, axes) = animated_marker_transform(marker, rows.as_deref());
        out.push((marker.name.clone(), blam_tags::math::matrix_math::frame(axes, position, 1.0)));
    }
    out
}

#[cfg(test)]
mod host_input_tests {
    use super::{nested_inputs, root_inputs};
    use crate::app::audio::scene::{NestedFunctions, NestedInput, OwnerInputs, PlaybackKey, RestFunctionTable, RestObject, test_publish_inputs};
    use crate::app::model_preview::data::ModelPreviewData;
    use crate::app::model_preview::state::ModelPreviewState;
    use blam_sim::models::models::LoadedObject;
    use blam_sim::sound::sound_scene::OwnerLocator;
    use eframe::egui;

    fn key() -> PlaybackKey {
        PlaybackKey { kit: crate::app::kits::kit::KitId(1), key: "object".into() }
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    /// Function values as sent, an inactive one `None`.
    type Values = Vec<Option<f32>>;

    /// What the step at `time` sends: the root's functions, where its pose
    /// goes, and the nested objects'.
    fn sent(ctx: &egui::Context, data: &ModelPreviewData, state: &mut ModelPreviewState, time: f64) -> (Option<Values>, Vec<(OwnerLocator, Values)>) {
        let values = |functions: &[(String, f32)]| functions.iter().map(|(_, value)| Some(*value).filter(|value| !value.is_nan())).collect::<Values>();
        let mut out = (None, Vec::new());
        crate::app::run_ui_test(ctx, egui::RawInput { time: Some(time), ..Default::default() }, |ui| {
            let ctx = ui.ctx().clone();
            let nested: Vec<NestedFunctions> = nested_inputs(&ctx, &key(), data, state);
            let owners = root_inputs(&ctx, &key(), data, state, None, false);
            out = (owners.first().map(|pose| values(&pose.functions)), nested.iter().map(|(locator, functions)| (locator.clone(), values(functions))).collect());
        });
        out
    }

    /// The Object Functions card's inputs reach the opened object's loops
    /// and, through the parent walk, those of its variant children: what
    /// the child makes itself stays its own. Each goes when it changes, and
    /// all of it again for a new plan.
    #[test]
    fn a_variant_child_follows_the_opened_objects_inputs() {
        use blam_sim::objects::object_functions::halo3::halo3_test_functions;
        // Each is on as its import is.
        let functions = |group: [u8; 4], rows: &[(&str, &str, f32)]| {
            let mut functions = halo3_test_functions(group, 0, rows);
            for function in &mut functions.functions {
                function.scale_by.clone_from(&function.import);
            }
            functions
        };
        let rest = |group, rows: &[(&str, &str, f32)]| RestObject { functions: Some(std::sync::Arc::new(functions(group, rows))), inputs: Default::default(), object: 0 };
        let mut data = ModelPreviewData::of(String::new(), LoadedObject::default());
        data.object.object_functions = Some(functions(*b"bipd", &[("active_camouflage", "glow", 1.0)]));
        let root = OwnerLocator::Standalone { path: "objects\\a\\a".to_owned() };
        let child = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 0 };
        let table = || RestFunctionTable::test_table((0, rest(*b"bipd", &[])), vec![(child.clone(), rest(*b"scen", &[("", "own", 0.25), ("glow", "lit", 1.0)]))]);
        let inputs = vec![OwnerInputs {
            functions: names(&["glow"]),
            nested: vec![
                NestedInput { locator: child.clone(), slots: vec![0], functions: names(&["own", "lit", "active_camouflage"]) },
                NestedInput { locator: root.clone(), slots: Vec::new(), functions: names(&["glow"]) },
            ],
            ..OwnerInputs::default()
        }];
        let ctx = egui::Context::default();
        let mut state = ModelPreviewState::default();
        test_publish_inputs(&ctx, key(), 1, inputs.clone(), Some(table()));
        let off = (Some(vec![None]), vec![(child.clone(), vec![Some(0.25), None, None]), (root.clone(), vec![None])]);
        assert_eq!(sent(&ctx, &data, &mut state, 0.0), off);
        assert_eq!(sent(&ctx, &data, &mut state, 0.1), (None, Vec::new()), "nothing changed");
        state.function_inputs.insert(data.geometry_id, "active_camouflage", 1.0);
        let on = (Some(vec![Some(1.0)]), vec![(child.clone(), vec![Some(0.25), Some(1.0), Some(1.0)]), (root, vec![Some(1.0)])]);
        assert_eq!(sent(&ctx, &data, &mut state, 0.2), on);
        assert_eq!(sent(&ctx, &data, &mut state, 0.3), (None, Vec::new()), "nothing changed");
        test_publish_inputs(&ctx, key(), 2, inputs, Some(table()));
        assert_eq!(sent(&ctx, &data, &mut state, 0.4), on, "a new plan is sent everything");
    }

    /// Halo CE: the weapon in the hand is asked for its own outputs, as the
    /// drawing works them out, and moves with the clock and its inputs.
    #[test]
    fn a_held_halo_ce_weapon_follows_its_own_outputs() {
        use blam_sim::objects::object_functions::object_functions_halo1::{CeFunction, CeObjectFunctions, Source, ce_test_function};
        use blam_sim::tag_files::tag_options_halo1::PeriodicFunction;
        let of = |function| Some(CeObjectFunctions { functions: vec![function], ..Default::default() });
        // On with `A in`; on for the later half of each cycle.
        let driven = CeFunction { scale_function_by: Source::In(0), ..ce_test_function(PeriodicFunction::One) };
        let blinking = CeFunction { square_threshold: 0.5, ..ce_test_function(PeriodicFunction::Slide) };
        let mut data = ModelPreviewData::of(String::new(), LoadedObject::default());
        data.object.ce.functions = of(driven);
        data.object.ce.attached = vec![blam_sim::units::units_halo1::CeAttachedObject { functions: of(blinking), ..Default::default() }];
        let root = OwnerLocator::Standalone { path: "characters\\a\\a".to_owned() };
        let weapon = OwnerLocator::Child { parent: Box::new(root), slot: u16::MAX };
        let ctx = egui::Context::default();
        let mut state = ModelPreviewState::default();
        let inputs = OwnerInputs {
            functions: names(&["a out"]),
            nested: vec![NestedInput { locator: weapon.clone(), slots: vec![u16::MAX], functions: names(&["a out"]) }],
            ..OwnerInputs::default()
        };
        test_publish_inputs(&ctx, key(), 1, vec![inputs], None);
        // The game's slide runs 0.7 cycles a second (`PERIODIC_CYCLES`), and
        // the weapon's clock 57 ticks (1.9 seconds) ahead: 0.33, 0.68, 0.72
        // and 0.03 of a cycle.
        assert_eq!(sent(&ctx, &data, &mut state, 0.0), (Some(vec![None]), vec![(weapon.clone(), vec![None])]));
        assert_eq!(sent(&ctx, &data, &mut state, 0.5), (None, vec![(weapon.clone(), vec![Some(1.0)])]));
        state.ce.function_inputs.insert((data.geometry_id, 0), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(sent(&ctx, &data, &mut state, 0.55), (Some(vec![Some(1.0)]), Vec::new()));
        assert_eq!(sent(&ctx, &data, &mut state, 1.0), (None, vec![(weapon, vec![None])]));
    }
}

#[cfg(test)]
mod root_speed_tests {
    use super::root_speed;
    use crate::app::audio::scene::{ClipMotion, ClipPlay};
    use blam_sim::animations::animation_pose::{PreviewAnimationPose, RootMovement, RootMovementFrame};

    /// A 20-frame clip whose root moves `dx` a frame, as the selected one.
    fn pose(dx: f32) -> PreviewAnimationPose {
        PreviewAnimationPose {
            movement: RootMovement { frames: vec![RootMovementFrame { dx, dy: 0.0, dyaw: 0.0 }; 20] },
            ..PreviewAnimationPose::new(3, vec![Vec::new(); 20], &[])
        }
    }

    fn play(from: f32, to: f32) -> ClipPlay {
        ClipPlay { name: "combat:rifle:move_front".to_owned(), from, to, frame_count: 20.0, loop_frame: 0.0, reverse: false, ended: false }
    }

    /// 0.075 world units a frame at 30 frames a second: 2.25 a second,
    /// over a step of two frames or of half of one.
    #[test]
    fn a_played_step_reads_the_root_speed() {
        let pose = pose(0.075);
        for (from, to) in [(4.0, 6.0), (10.25, 10.75)] {
            let speed = root_speed(&ClipMotion::Played(play(from, to)), Some(&pose), Some(3)).unwrap();
            assert!((speed - 2.25).abs() < 1e-4, "{from}..{to}: {speed}");
        }
        // A step that wraps the loop.
        let speed = root_speed(&ClipMotion::Played(play(19.0, 22.0)), Some(&pose), Some(3)).unwrap();
        assert!((speed - 2.25).abs() < 1e-4, "{speed}");
    }

    /// No speed for a scrub, a backward step, a paused one, a pose that is
    /// not the selected clip's, or a clip without movement.
    #[test]
    fn no_speed_without_a_forward_played_step_and_movement() {
        let pose = pose(0.075);
        assert_eq!(root_speed(&ClipMotion::Scrubbed(play(4.0, 6.0)), Some(&pose), Some(3)), None);
        assert_eq!(root_speed(&ClipMotion::Played(ClipPlay { reverse: true, ..play(4.0, 6.0) }), Some(&pose), Some(3)), None);
        assert_eq!(root_speed(&ClipMotion::Played(play(5.0, 5.0)), Some(&pose), Some(3)), None);
        assert_eq!(root_speed(&ClipMotion::None, Some(&pose), Some(3)), None);
        assert_eq!(root_speed(&ClipMotion::Played(play(4.0, 6.0)), Some(&pose), Some(4)), None, "a stale pose");
        assert_eq!(root_speed(&ClipMotion::Played(play(4.0, 6.0)), None, Some(3)), None);
        let still = PreviewAnimationPose::new(3, vec![Vec::new(); 20], &[]);
        assert_eq!(root_speed(&ClipMotion::Played(play(4.0, 6.0)), Some(&still), Some(3)), None, "no movement data");
    }

    /// A walk cycle's travel walks and a run cycle's runs by the game's
    /// rule (H2 on: run above 1.5 world units a second), with no preview
    /// override.
    #[test]
    fn the_speed_picks_the_gait_by_the_game_rule() {
        use blam_sim::sound::sound_scene::footstep_gait;
        use blam_tags::game::GameId;
        let walk = root_speed(&ClipMotion::Played(play(0.0, 3.0)), Some(&pose(0.04)), Some(3));
        let run = root_speed(&ClipMotion::Played(play(0.0, 3.0)), Some(&pose(0.075)), Some(3));
        let walked = footstep_gait(GameId::Halo3, "combat:rifle:move_front", walk);
        let ran = footstep_gait(GameId::Halo3, "combat:rifle:move_front", run);
        assert_eq!((walked.action, walked.preview_override), (0, false));
        assert_eq!((ran.action, ran.preview_override), (1, false));
    }
}

#[cfg(test)]
mod root_node_zero_tests {
    use super::root_node_zero;
    use crate::app::model_preview::data::model_preview_data;
    use crate::app::model_preview::state::ModelPreviewState;
    use blam_sim::models::models::LoadedRenderModel;
    use blam_sim::models::render_model_markers::RenderModelPreviewNode;

    /// One node bound at `at` turned 90° about up (x, y, z, w), and a child
    /// a unit forward of it.
    fn model(at: [f32; 3]) -> crate::app::model_preview::data::ModelPreviewData {
        let (s, c) = (std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
        let node = |name: &str, parent: i16, rotation: [f32; 4], translation: [f32; 3], world: [f32; 3]| RenderModelPreviewNode {
            name: name.to_owned(),
            parent,
            bind_rotation: rotation,
            bind_translation: translation,
            inverse_bind: [[1.0, 0.0, 0.0, -world[0]], [0.0, 1.0, 0.0, -world[1]], [0.0, 0.0, 1.0, -world[2]]],
        };
        let nodes = vec![node("root", -1, [0.0, 0.0, s, c], at, at), node("child", 0, [0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0], at)];
        let preview = LoadedRenderModel { nodes, bounds_min: [-1.0; 3], bounds_max: [1.0; 3], ..Default::default() };
        model_preview_data("test".into(), "test".into(), preview, vec![])
    }

    /// The object preview's node zero (`OwnerPose::node_zero`, the frame a
    /// missed marker falls back to in Halo 2, 3 and ODST): node zero's
    /// frame where the preview poses it (here at rest, the bind pose): its
    /// position and its turned axes, not the object point; none for a model
    /// without nodes.
    #[test]
    fn the_object_previews_node_zero_is_the_posed_root_node() {
        let data = model([0.25, -0.5, 1.5]);
        let state = ModelPreviewState::default();
        let frame = root_node_zero(&data, &state).expect("a node zero");
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(near(&frame[9..12], &[0.25, -0.5, 1.5]), "{frame:?}");
        // Turned 90° about up: forward points left, left points back.
        assert!(near(&frame[0..3], &[0.0, 1.0, 0.0]), "{frame:?}");
        assert!(near(&frame[3..6], &[-1.0, 0.0, 0.0]), "{frame:?}");
        assert!(near(&frame[6..9], &[0.0, 0.0, 1.0]), "{frame:?}");
        // No nodes: the object point stands in (none sent).
        let empty = model_preview_data("test".into(), "test".into(), LoadedRenderModel::default(), vec![]);
        assert!(root_node_zero(&empty, &state).is_none());
    }
}

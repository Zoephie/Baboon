//! The wheel: scroll speed, the wheel gesture a widget or the panel owns,
//! viewport zoom, and the combo boxes a turn of the wheel cycles.

use super::*;

pub(in crate::app) fn consume_mouse_wheel(ui: &Ui) {
    consume_mouse_wheel_ctx(ui.ctx());
}

fn consume_mouse_wheel_ctx(ctx: &egui::Context) {
    ctx.input_mut(|input| {
        input
            .events
            .retain(|event| !matches!(event, egui::Event::MouseWheel { .. }));
        input.smooth_scroll_delta = Vec2::ZERO;
    });
}

/// This frame's unsmoothed wheel travel in points, summed from the raw
/// `MouseWheel` events. egui 0.36 dropped `InputState::raw_scroll_delta`;
/// this rebuilds it the way egui maps a wheel event: line units scaled by
/// `line_scroll_speed`, page units by the screen height, and a wheel turned
/// with the horizontal-scroll modifier (Shift) moving sideways only.
pub(in crate::app) fn raw_wheel_delta(input: &egui::InputState, options: &egui::InputOptions) -> Vec2 {
    input
        .events
        .iter()
        .filter_map(|event| match event {
            egui::Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } => {
                let delta = match unit {
                    egui::MouseWheelUnit::Point => *delta,
                    egui::MouseWheelUnit::Line => *delta * options.line_scroll_speed,
                    egui::MouseWheelUnit::Page => *delta * input.content_rect().height(),
                };
                let horizontal = modifiers.matches_any(options.horizontal_scroll_modifier);
                let vertical = modifiers.matches_any(options.vertical_scroll_modifier);
                Some(if horizontal && !vertical {
                    egui::vec2(delta.x + delta.y, 0.0)
                } else if vertical && !horizontal {
                    egui::vec2(0.0, delta.x + delta.y)
                } else {
                    delta
                })
            }
            _ => None,
        })
        .fold(Vec2::ZERO, |sum, delta| sum + delta)
}

fn input_options(ctx: &egui::Context) -> egui::InputOptions {
    ctx.options(|options| options.input_options)
}

/// Scale this frame's wheel/trackpad scrolling by the user's scroll speed.
///
/// Only `smooth_scroll_delta` is scaled: it is what every `ScrollArea` (and
/// the tab bar's wheel) moves by. The model and bitmap viewports zoom on the
/// raw wheel events, read through `raw_wheel_delta`, which this scaling does
/// not touch, so the setting cannot change how fast they zoom. egui spreads a wheel notch over several frames and hands
/// out a slice per frame, so scaling each slice scales the whole notch.
/// Called once per frame, before any pane draws.
pub(in crate::app) fn apply_scroll_speed(ctx: &egui::Context, scroll_speed: f32) {
    if scroll_speed != 1.0 {
        ctx.input_mut(|input| input.smooth_scroll_delta *= scroll_speed);
    }
}

pub(in crate::app) fn set_combo_scroll_cycle_enabled(ctx: &egui::Context, enabled: bool) {
    ctx.data_mut(|data| data.insert_temp(combo_scroll_cycle_enabled_id(), enabled));
}

fn combo_scroll_cycle_enabled(ui: &Ui) -> bool {
    ui.data(|data| {
        data.get_temp::<bool>(combo_scroll_cycle_enabled_id())
            .unwrap_or(true)
    })
}

/// How tall a combo popup may grow before it scrolls. Generous enough that
/// ordinary lists size to their contents, while a block with hundreds of
/// elements still gets a scrollable popup rather than a full-screen one.
pub(in crate::app) const COMBO_POPUP_MAX_HEIGHT: f32 = 420.0;

/// True on the first frame a combo popup is drawn, so a caller can reveal the
/// selected row exactly once. Scrolling on every frame would fight the user's
/// own scrolling and the wheel-cycling above.
///
/// The popup's `Ui` id is stable while it stays open, and the popup only draws
/// while open, so a gap in the pass counter means it was closed in between.
/// That distinguishes "just opened" from "still open" without threading state
/// through any of the call sites.
pub(in crate::app) fn combo_popup_just_opened(ui: &Ui) -> bool {
    let id = ui.scope_id().with("combo_popup_last_pass");
    let now = ui.ctx().cumulative_pass_nr();
    let last = ui.data(|data| data.get_temp::<u64>(id));
    ui.data_mut(|data| data.insert_temp(id, now));
    !matches!(last, Some(previous) if previous + 1 >= now)
}

/// [`combo_box_with_wheel_step`] stepping every notch: see [`dropdown_wheel_delta`]
/// for why callers move to the step form. Only tests still call it.
#[cfg_attr(not(test), allow(dead_code, reason = "only tests call it; N07 removes it with dropdown_wheel_delta"))]
pub(in crate::app) fn combo_box_with_scroll<R>(
    ui: &mut Ui,
    combo: ValueComboBox,
    add_contents: impl FnOnce(&mut ValueComboUi<'_>) -> R,
) -> (egui::InnerResponse<Option<R>>, Option<i32>) {
    combo_box_with_wheel_step(ui, combo, add_contents, Some)
}

/// A dropdown a turn of the wheel steps through: the box, and the value
/// `step(delta)` gives for this frame's notch (see [`dropdown_wheel_step`], which
/// leaves the wheel to the panel when `step` has nowhere to go).
pub(in crate::app) fn combo_box_with_wheel_step<R, T>(
    ui: &mut Ui,
    combo: ValueComboBox,
    add_contents: impl FnOnce(&mut ValueComboUi<'_>) -> R,
    step: impl Fn(i32) -> Option<T>,
) -> (egui::InnerResponse<Option<R>>, Option<T>) {
    let response = combo_box_sized(ui, combo, add_contents);
    let popup_open = response.inner.is_some();
    let next = dropdown_wheel_step(ui, &response.response, popup_open, step);
    (response, next)
}

/// [`combo_box_with_scroll`] without the wheel: the same box, for a dropdown a
/// turn of the wheel must not change (one showing a default it does not hold).
pub(in crate::app) fn combo_box_sized<R>(
    ui: &mut Ui,
    combo: ValueComboBox,
    add_contents: impl FnOnce(&mut ValueComboUi<'_>) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.y = BUTTON_HEIGHT;
            ui.spacing_mut().button_padding.y = 2.0;
            // egui sizes a combo popup to its contents and only scrolls once
            // they exceed `combo_height`, so this is the clamp -- not a fixed
            // height. The stock 200pt starts scrolling after a handful of rows,
            // which hides entries that are simply below the fold: a block's
            // instance selector would scroll rather than grow the moment an
            // element was added.
            ui.spacing_mut().combo_height = COMBO_POPUP_MAX_HEIGHT;
            combo.height(COMBO_POPUP_MAX_HEIGHT).show_ui(ui, add_contents)
        })
        .inner
}

pub(in crate::app) fn combo_scroll_next_index(
    current: usize,
    len: usize,
    delta: i32,
) -> Option<usize> {
    if len == 0 || delta == 0 {
        return None;
    }

    let delta = delta.signum();
    let current = current.min(len - 1);
    let next = (current as i32 + delta).clamp(0, len as i32 - 1) as usize;
    (next != current).then_some(next)
}

pub(in crate::app) fn combo_scroll_next_i64(
    current: i64,
    min: i64,
    max: i64,
    delta: i32,
) -> Option<i64> {
    if min > max || delta == 0 {
        return None;
    }
    let delta = delta.signum() as i64;
    // A value outside the range (a stale block index, an unset enum) moves to
    // the nearest end when turned towards the range, rather than stepping on
    // from that end and skipping it.
    if current < min {
        return (delta > 0).then_some(min);
    }
    if current > max {
        return (delta < 0).then_some(max);
    }
    let next = (current + delta).clamp(min, max);
    (next != current).then_some(next)
}

/// [`dropdown_wheel_step`] for a caller that steps every notch it is given.
///
/// It claims a hovered dropdown's gesture whether or not a step is possible, so a
/// one-option list or a list at its end still swallows the wheel: callers move to
/// [`dropdown_wheel_step`] (the audit's WP05a-S2-03). Only tests still call this
/// and [`combo_box_with_scroll`]; both go once those tests move to the step form.
#[cfg_attr(not(test), allow(dead_code, reason = "only tests call it; it goes with combo_box_with_scroll"))]
pub(in crate::app) fn dropdown_wheel_delta(
    ui: &Ui,
    response: &egui::Response,
    popup_open: bool,
) -> Option<i32> {
    dropdown_wheel_step(ui, response, popup_open, Some)
}

/// The value one wheel notch over a hovered dropdown moves it to: `step(delta)`
/// for this frame's notch (`-1` or `+1`), `None` for none.
///
/// A wheel gesture belongs to whoever it started on, and a gesture that began as
/// panel scrolling keeps the wheel for its whole duration -- otherwise scrolling
/// down a tag silently retunes every dropdown that passes under the cursor. A
/// gesture nothing owns yet is claimed only when `step` yields a value for the
/// wheel's direction: a one-option list, or one already at the end the wheel
/// turns towards, leaves the gesture to the panel so the pane keeps scrolling. A
/// gesture this dropdown already owns stays owned (and consumed) at the end of
/// its list, so the pane does not lurch into scrolling mid-turn.
pub(in crate::app) fn dropdown_wheel_step<T>(
    ui: &Ui,
    response: &egui::Response,
    popup_open: bool,
    step: impl Fn(i32) -> Option<T>,
) -> Option<T> {
    if popup_open || !combo_scroll_cycle_enabled(ui) {
        return None;
    }
    // Geometry alone includes buttons behind an open popup. Use egui's
    // hit-testing so only an exposed, interactive dropdown can take the wheel.
    if !response.hovered() {
        return None;
    }
    let ctx = ui.ctx();
    match wheel_owner(ctx) {
        Some(WheelOwner::Widget(owner)) if owner == response.id => {}
        Some(WheelOwner::Undecided) => {
            let direction = wheel_direction(ctx);
            if direction == 0 || step(direction).is_none() {
                return None;
            }
        }
        _ => return None,
    }
    if !claim_wheel_gesture(ctx, response.id) {
        return None;
    }
    let delta = wheel_event_delta_from_context(ctx);
    consume_mouse_wheel(ui);
    if delta == 0 {
        return None;
    }
    step(delta)
}

/// The owner of the wheel gesture in flight, `None` when no gesture is.
fn wheel_owner(ctx: &egui::Context) -> Option<WheelOwner> {
    ctx.data(|data| data.get_temp::<WheelGesture>(wheel_gesture_id())).map(|gesture| gesture.owner)
}

/// The way this frame's wheel travel points as a dropdown reads it: `-1` (up, the
/// previous option), `+1`, or `0` for none or a zoom-modified wheel. Reads the
/// travel without carrying it, as [`wheel_event_delta_from_context`] does.
fn wheel_direction(ctx: &egui::Context) -> i32 {
    let options = input_options(ctx);
    let travel = ctx.input(|input| {
        if input.modifiers.matches_any(options.zoom_modifier) {
            0.0
        } else {
            raw_wheel_delta(input, &options).y
        }
    });
    // Up the wheel (positive travel) is the previous option, as `wheel_travel_step` has it.
    if travel > 0.0 {
        -1
    } else if travel < 0.0 {
        1
    } else {
        0
    }
}

/// Who the in-flight wheel gesture belongs to.
#[derive(Clone, Copy, PartialEq)]
enum WheelOwner {
    /// A gesture is in flight and nothing has claimed it yet, because the frame
    /// it started on has not finished drawing.
    Undecided,
    /// A widget that acts on the wheel itself — a dropdown cycling, a
    /// viewport zooming — claimed it and keeps it until the gesture ends.
    Widget(egui::Id),
    /// Nothing claimed it, so it is panel scrolling and stays that way.
    Panel,
}

#[derive(Clone, Copy)]
struct WheelGesture {
    /// When a wheel event was last seen. A quiet gap ends the gesture.
    last: f64,
    owner: WheelOwner,
}

/// How long the wheel must be still before the next event starts a new gesture.
///
/// Long enough to span the gaps between physical wheel detents, short enough
/// that deliberately stopping and pointing at a dropdown starts a fresh one.
const WHEEL_GESTURE_GAP: f64 = 0.25;

fn wheel_gesture_id() -> egui::Id {
    egui::Id::unique("wheel_gesture")
}

fn wheel_is_turning(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        input
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
    })
}

/// Open a wheel gesture, or continue the one already in flight. Call once per
/// frame **before** anything that might claim the wheel.
pub(in crate::app) fn begin_wheel_gesture(ctx: &egui::Context) {
    if !wheel_is_turning(ctx) {
        return;
    }
    let now = ctx.input(|input| input.time);
    let previous = ctx.data(|data| data.get_temp::<WheelGesture>(wheel_gesture_id()));
    let owner = match previous {
        Some(g) if now - g.last <= WHEEL_GESTURE_GAP => g.owner,
        // First event after a quiet spell: a new gesture, up for grabs.
        _ => WheelOwner::Undecided,
    };
    ctx.data_mut(|data| data.insert_temp(wheel_gesture_id(), WheelGesture { last: now, owner }));
}

/// Settle an unclaimed gesture as panel scrolling. Call once per frame **after**
/// everything that might claim the wheel.
///
/// This is what makes ownership sticky: a gesture nothing claimed on its first
/// frame is the panel's, and stays the panel's even when the cursor later slides
/// over a dropdown.
pub(in crate::app) fn end_wheel_gesture(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        if let Some(gesture) = data.get_temp::<WheelGesture>(wheel_gesture_id())
            && gesture.owner == WheelOwner::Undecided {
                data.insert_temp(
                    wheel_gesture_id(),
                    WheelGesture {
                        owner: WheelOwner::Panel,
                        ..gesture
                    },
                );
            }
    });
}

/// The wheel's vertical travel this frame, for a viewport that zooms on it.
///
/// Like a dropdown, a viewport may only take a wheel gesture that began on
/// it: one that started as panel scrolling keeps scrolling the panel when the
/// cursor slides over the viewport, instead of the viewport stealing it to
/// zoom. A gesture the viewport does own is consumed — including the smoothed
/// tail egui spreads over later frames — so the panel under it does not also
/// scroll while it zooms. Scaled by the user's zoom speed.
pub(in crate::app) fn viewport_wheel_zoom(ui: &Ui, response: &egui::Response) -> Option<f32> {
    if !response.hovered() || !claim_wheel_gesture(ui.ctx(), response.id) {
        return None;
    }
    let options = input_options(ui.ctx());
    let scroll = ui.input(|input| raw_wheel_delta(input, &options).y);
    consume_mouse_wheel(ui);
    let zoom_speed = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(zoom_speed_id()))
        .unwrap_or(1.0);
    (scroll.abs() > f32::EPSILON).then_some(scroll * zoom_speed)
}

/// Publish the user's viewport zoom speed for [`viewport_wheel_zoom`], once
/// per frame — the viewports draw far from `Baboon`, like the dropdowns that
/// [`set_combo_scroll_cycle_enabled`] reaches the same way.
pub(in crate::app) fn set_zoom_speed(ctx: &egui::Context, zoom_speed: f32) {
    ctx.data_mut(|data| data.insert_temp(zoom_speed_id(), zoom_speed));
}

fn zoom_speed_id() -> egui::Id {
    egui::Id::unique("viewport_zoom_speed")
}

/// Whether `id` may act on this frame's wheel events.
fn claim_wheel_gesture(ctx: &egui::Context, id: egui::Id) -> bool {
    let Some(gesture) = ctx.data(|data| data.get_temp::<WheelGesture>(wheel_gesture_id())) else {
        return false;
    };
    match gesture.owner {
        WheelOwner::Widget(owner) => owner == id,
        WheelOwner::Panel => false,
        WheelOwner::Undecided => {
            ctx.data_mut(|data| {
                data.insert_temp(
                    wheel_gesture_id(),
                    WheelGesture {
                        owner: WheelOwner::Widget(id),
                        ..gesture
                    },
                );
            });
            true
        }
    }
}

/// One dropdown step for each line of vertical wheel travel. The travel is
/// read as panel scrolling reads it ([`raw_wheel_delta`]: units scaled, the
/// horizontal modifier turning it sideways), so a trackpad swipe, which sends
/// a small event every frame, steps once a line rather than once a frame. A
/// zoom-modified wheel steps nothing.
fn wheel_event_delta_from_context(ctx: &egui::Context) -> i32 {
    let options = input_options(ctx);
    let (travel, wheeling) = ctx.input(|input| {
        let wheeling = input.events.iter().any(|event| matches!(event, egui::Event::MouseWheel { .. }));
        let zooming = input.modifiers.matches_any(options.zoom_modifier);
        (if zooming { 0.0 } else { raw_wheel_delta(input, &options).y }, wheeling)
    });
    let line = options.line_scroll_speed.max(1.0);
    let id = egui::Id::unique("dropdown wheel travel");
    ctx.data_mut(|data| {
        // Travel short of a line carries to the next frame of the same
        // gesture; a frame with no wheel ends it.
        let carried = if wheeling { data.get_temp::<f32>(id).unwrap_or(0.0) } else { 0.0 };
        let (step, rest) = wheel_travel_step(carried + travel, line);
        data.insert_temp(id, rest);
        step
    })
}

/// The step `total` wheel travel takes, at most one a frame (up is the
/// previous option), and the travel left over, kept under a line.
fn wheel_travel_step(total: f32, line: f32) -> (i32, f32) {
    // `next_down`/`next_up`, not `± f32::EPSILON`: at line heights the
    // epsilon is below one ulp and the bound would round back to `line`.
    if total >= line {
        (-1, (total - line).min(line.next_down()))
    } else if total <= -line {
        (1, (total + line).max((-line).next_up()))
    } else {
        (0, total)
    }
}

fn combo_scroll_cycle_enabled_id() -> egui::Id {
    egui::Id::unique("combo_scroll_cycle_enabled")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame with one trackpad-sized scroll (small enough that egui
    /// applies it unsmoothed), returning `(smooth, raw)` as panes see them.
    fn scrolled(scroll_speed: f32) -> (f32, f32) {
        let ctx = egui::Context::default();
        let mut seen = (0.0, 0.0);
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::Vec2::new(0.0, -4.0),
                    modifiers: Default::default(),
                }],
                ..Default::default()
            },
            |_| {
                apply_scroll_speed(&ctx, scroll_speed);
                let options = input_options(&ctx);
                seen = ctx.input(|input| {
                    (input.smooth_scroll_delta.y, raw_wheel_delta(input, &options).y)
                });
            },
        );
        seen
    }

    #[test]
    fn scroll_speed_scales_scrolling_but_not_viewport_zoom() {
        assert_eq!(scrolled(1.0), (-4.0, -4.0), "100% is egui's own speed");
        assert_eq!(scrolled(2.5), (-10.0, -4.0));
        assert_eq!(scrolled(0.5), (-2.0, -4.0));
    }

    /// A Windows wheel notch arrives in lines, which egui smooths over many
    /// frames; the distance travelled over the whole notch scales too.
    #[test]
    fn scroll_speed_scales_a_whole_smoothed_wheel_notch() {
        let travelled = |scroll_speed: f32| {
            let ctx = egui::Context::default();
            let mut total = 0.0;
            for frame in 0..240 {
                let events = if frame == 0 {
                    vec![egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                        phase: egui::TouchPhase::Move,
                        unit: egui::MouseWheelUnit::Line,
                        delta: egui::Vec2::new(0.0, -1.0),
                        modifiers: Default::default(),
                    }]
                } else {
                    Vec::new()
                };
                let _ = crate::app::run_ui_test(
                    &ctx,
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |_| {
                        apply_scroll_speed(&ctx, scroll_speed);
                        total += ctx.input(|input| input.smooth_scroll_delta.y);
                    },
                );
            }
            total
        };
        let base = travelled(1.0);
        assert!((base + 40.0).abs() < 0.01, "one line is 40 points: {base}");
        assert!((travelled(3.0) - base * 3.0).abs() < 0.01);
    }

    const VIEWPORT: egui::Rect = egui::Rect {
        min: egui::Pos2::new(0.0, 150.0),
        max: egui::Pos2::new(400.0, 350.0),
    };

    #[test]
    fn an_open_dropdown_scrolls_without_cycling_a_covered_dropdown() {
        for covered_first in [false, true] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            set_combo_scroll_cycle_enabled(&ctx, true);
            let mut time = 0.0;
            let mut selected = 0;
            let mut frame = |events| {
                time += 0.1;
                let mut top = egui::Rect::NOTHING;
                let mut covered = egui::Rect::NOTHING;
                let mut covered_layer = egui::LayerId::background();
                let mut row_y = 0.0;
                let mut open = false;
                let _ = crate::app::run_ui_test(&ctx, egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 700.0))),
                    time: Some(time), events, focused: true, ..Default::default()
                }, |ui| {
                    begin_wheel_gesture(&ctx);
                    let mut draw = |is_top| {
                        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("overlapping_dropdown", is_top))
                            .max_rect(egui::Rect::from_min_size(egui::pos2(10.0, if is_top { 10.0 } else { 150.0 }), Vec2::new(280.0, 24.0))));
                        let (output, delta) = combo_box_with_scroll(&mut child,
                            ValueComboBox::from_id_salt("choices").width(280.0)
                                .selected_text(if is_top { "Open options".into() } else { format!("Covered choice {selected}") }),
                            |ui| {
                                for index in 0..if is_top { 80 } else { 3 } {
                                    let row = ui.selectable_label(index == 0, format!("Choice {index}"));
                                    if is_top && index == 0 { row_y = row.rect.top(); }
                                }
                            });
                        if is_top {
                            top = output.response.rect;
                            open = output.inner.is_some();
                        } else {
                            covered = output.response.rect;
                            covered_layer = output.response.layer_id;
                            if let Some(next) = delta.and_then(|delta| combo_scroll_next_index(selected, 3, delta)) { selected = next; }
                        }
                    };
                    draw(!covered_first);
                    draw(covered_first);
                    end_wheel_gesture(&ctx);
                });
                (top, covered, covered_layer, row_y, open, selected)
            };
            let initial = frame(vec![]);
            let at = initial.0.center();
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(at), crate::app::loose_fixture::primary(at, pressed)]);
            }
            for _ in 0..4 { frame(vec![]); }
            let before = frame(vec![]);
            assert!(before.4, "the real options popup is open");
            let at = before.1.center();
            frame(vec![egui::Event::PointerMoved(at)]);
            assert_ne!(ctx.layer_id_at(at), Some(before.2), "the menu covers the other dropdown");
            let wheel = || egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -40.0), modifiers: Default::default(), phase: egui::TouchPhase::Move };
            for _ in 0..6 { frame(vec![wheel()]); }
            let after = frame(vec![]);
            assert_eq!(after.5, 0, "covered_first={covered_first}: scrolling the menu must not change the covered value");
            assert!(before.3 - after.3 > 50.0, "the visible options still scroll");
            frame(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None,
                pressed: true, repeat: false, modifiers: Default::default() }]);
            for _ in 0..4 { frame(vec![]); }
            assert_eq!(frame(vec![wheel()]).5, 1, "an uncovered closed dropdown still supports wheel cycling");
        }
    }

    #[test]
    fn small_trackpad_wheel_events_step_a_dropdown_once_a_line_not_once_a_frame() {
        let line = 40.0;
        let (mut carried, mut steps) = (0.0, 0);
        for _ in 0..20 {
            let (step, rest) = wheel_travel_step(carried - 4.0, line);
            carried = rest;
            steps += step;
        }
        assert_eq!(steps, 2, "80 points of travel are two lines");
        assert_eq!(wheel_travel_step(40.0, line).0, -1, "one mouse notch is one step");
        assert_eq!(wheel_travel_step(400.0, line).0, -1, "at most one step a frame");
        assert!(wheel_travel_step(400.0, line).1 < line);
    }
    const OVER_PANEL: egui::Pos2 = egui::Pos2::new(200.0, 50.0);
    const OVER_VIEWPORT: egui::Pos2 = egui::Pos2::new(200.0, 250.0);

    /// One frame of a scrolling pane with a viewport in it: optionally a
    /// wheel event at `pointer`. Returns the viewport's zoom travel and the
    /// pane's scroll offset after the frame.
    fn frame(ctx: &egui::Context, wheel: bool, pointer: egui::Pos2) -> (Option<f32>, f32) {
        let mut events = vec![egui::Event::PointerMoved(pointer)];
        if wheel {
            // Trackpad-sized, so egui applies it this frame rather than
            // smoothing it over the next ones.
            events.push(egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::Vec2::new(0.0, -4.0),
                modifiers: Default::default(),
            });
        }
        let mut zoom = None;
        let mut offset = 0.0;
        let _ = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(400.0, 400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                begin_wheel_gesture(ctx);
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        let output = crate::app::ScrollArea::vertical().animated(false).show(ui, |ui| {
                            ui.allocate_exact_size(
                                egui::Vec2::new(400.0, 150.0),
                                egui::Sense::hover(),
                            );
                            let (_, response) = ui.allocate_exact_size(
                                VIEWPORT.size(),
                                egui::Sense::click_and_drag(),
                            );
                            zoom = viewport_wheel_zoom(ui, &response);
                            ui.allocate_exact_size(
                                egui::Vec2::new(400.0, 4000.0),
                                egui::Sense::hover(),
                            );
                        });
                        offset = output.state.clamped_offset().y;
                    });
                end_wheel_gesture(ctx);
            },
        );
        (zoom, offset)
    }

    /// A pane that has been on screen a frame, as any the user scrolls has:
    /// egui hit-tests against the previous frame's widgets, so nothing is
    /// hovered on the first.
    fn ctx(pointer: egui::Pos2) -> egui::Context {
        let ctx = egui::Context::default();
        frame(&ctx, false, pointer);
        ctx
    }

    /// The reported defect: scrolling the pane, the cursor passes over the
    /// viewport, which took the wheel and zoomed instead of letting the pane
    /// keep scrolling.
    #[test]
    fn a_viewport_scrolled_past_mid_gesture_does_not_zoom() {
        let ctx = ctx(OVER_PANEL);
        let (zoom, mut offset) = frame(&ctx, true, OVER_PANEL);
        assert_eq!(zoom, None);
        assert!(offset > 0.0, "the pane scrolled");
        for _ in 0..5 {
            let (zoom, next) = frame(&ctx, true, OVER_VIEWPORT);
            assert_eq!(zoom, None, "the viewport stole a panel scroll");
            assert!(
                next > offset,
                "the pane stopped scrolling under the viewport"
            );
            offset = next;
        }
    }

    /// Deliberate use still zooms, and the pane under the viewport holds
    /// still while it does.
    #[test]
    fn a_viewport_pointed_at_first_zooms_and_the_pane_holds() {
        let ctx = ctx(OVER_VIEWPORT);
        for _ in 0..3 {
            let (zoom, offset) = frame(&ctx, true, OVER_VIEWPORT);
            assert_eq!(zoom, Some(-4.0));
            assert_eq!(offset, 0.0, "the pane scrolled under a zoom");
        }
    }

    #[test]
    fn zoom_speed_scales_the_zoom() {
        let ctx = ctx(OVER_VIEWPORT);
        set_zoom_speed(&ctx, 2.5);
        assert_eq!(frame(&ctx, true, OVER_VIEWPORT).0, Some(-10.0));
    }

    /// One frame: optionally a wheel event, and a dropdown at `rect` asking
    /// whether it may cycle. Returns whether it was allowed to.
    fn dropdown_frame(ctx: &egui::Context, wheel: bool, pointer: egui::Pos2, rect: egui::Rect) -> bool {
        let mut events = vec![egui::Event::PointerMoved(pointer)];
        if wheel {
            events.push(egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Line,
                delta: egui::Vec2::new(0.0, -1.0),
                modifiers: Default::default(),
            });
        }
        let mut claimed = false;
        let _ = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(400.0, 400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                begin_wheel_gesture(ctx);
                egui::CentralPanel::default().show(ui, |ui| {
                    let response = ui.allocate_rect(rect, egui::Sense::hover());
                    claimed = dropdown_wheel_delta(ui, &response, false).is_some();
                });
                end_wheel_gesture(ctx);
            },
        );
        claimed
    }

    fn cycling_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        set_combo_scroll_cycle_enabled(&ctx, true);
        ctx
    }

    /// One frame of a wheel notch (down the list) over a dropdown at `rect` that steps
    /// with `step`. Returns what it stepped to and whether the wheel was left in the
    /// input for the panel.
    fn stepping_frame(
        ctx: &egui::Context,
        wheel: bool,
        rect: egui::Rect,
        step: impl Fn(i32) -> Option<usize>,
    ) -> (Option<usize>, bool) {
        let mut events = vec![egui::Event::PointerMoved(OVER_BOX)];
        if wheel {
            events.push(egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Line,
                delta: egui::Vec2::new(0.0, -1.0),
                modifiers: Default::default(),
            });
        }
        let (mut stepped, mut wheel_left) = (None, false);
        let _ = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(400.0, 400.0))),
                events,
                ..Default::default()
            },
            |ui| {
                begin_wheel_gesture(ctx);
                egui::CentralPanel::default().show(ui, |ui| {
                    let response = ui.allocate_rect(rect, egui::Sense::hover());
                    stepped = dropdown_wheel_step(ui, &response, false, &step);
                    wheel_left = wheel_is_turning(ui.ctx());
                });
                end_wheel_gesture(ctx);
            },
        );
        (stepped, wheel_left)
    }

    /// A dropdown with nowhere to go leaves the wheel to the panel. It used to claim and
    /// consume the gesture before its caller knew a step was possible, so a one-element
    /// selector or a list at its end under a resting pointer froze pane scrolling until
    /// the wheel had been still for a quarter second (the audit's WP05a-S2-03). The
    /// same notch over the same box with room to move is the disagreeing case.
    #[test]
    fn a_dropdown_at_the_end_of_its_list_leaves_the_wheel_to_the_panel() {
        let ctx = cycling_ctx();
        stepping_frame(&ctx, false, BOX_RECT, |_| None);
        let (stepped, wheel_left) =
            stepping_frame(&ctx, true, BOX_RECT, |delta| combo_scroll_next_index(2, 3, delta));
        assert_eq!(stepped, None);
        assert!(wheel_left, "a dropdown at its end consumed the wheel");
        assert!(
            matches!(wheel_owner(&ctx), Some(WheelOwner::Panel)),
            "a dropdown at its end claimed the gesture"
        );

        let ctx = cycling_ctx();
        stepping_frame(&ctx, false, BOX_RECT, |_| None);
        let (stepped, wheel_left) =
            stepping_frame(&ctx, true, BOX_RECT, |delta| combo_scroll_next_index(0, 3, delta));
        assert_eq!(stepped, Some(1), "the same notch with room to move steps");
        assert!(!wheel_left, "a stepping dropdown left the wheel to scroll the panel too");
    }

    const BOX_RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::new(10.0, 100.0),
        max: egui::Pos2::new(200.0, 120.0),
    };
    const OVER_BOX: egui::Pos2 = egui::Pos2::new(100.0, 110.0);
    const ABOVE_BOX: egui::Pos2 = egui::Pos2::new(100.0, 20.0);

    /// The reported defect: scrolling a tag pane, the cursor passes over a
    /// dropdown, and the dropdown silently changes value. The gesture started as
    /// panel scrolling and must stay panel scrolling.
    #[test]
    fn a_dropdown_scrolled_past_mid_gesture_does_not_change() {
        let ctx = cycling_ctx();
        // The gesture begins away from any dropdown.
        assert!(!dropdown_frame(&ctx, true, ABOVE_BOX, BOX_RECT));
        // Now the cursor slides over one while the wheel is still turning.
        for _ in 0..5 {
            assert!(
                !dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT),
                "a dropdown claimed a wheel gesture that began as panel scrolling"
            );
        }
    }

    /// Deliberate use still works: point at a dropdown, then scroll.
    #[test]
    fn a_dropdown_pointed_at_first_still_cycles() {
        let ctx = cycling_ctx();
        // As in the live UI, draw the control before pointing and scrolling;
        // egui resolves hover against widgets from the previous pass.
        dropdown_frame(&ctx, false, OVER_BOX, BOX_RECT);
        assert!(
            dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT),
            "a gesture starting on a dropdown should be the dropdown's"
        );
        // ...and keeps it for the rest of the gesture.
        assert!(dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT));
    }

    /// After the wheel goes quiet the next turn is a fresh gesture, so stopping
    /// and pointing at a dropdown works without moving the mouse away first.
    #[test]
    fn a_pause_starts_a_new_gesture() {
        let ctx = cycling_ctx();
        assert!(!dropdown_frame(&ctx, true, ABOVE_BOX, BOX_RECT));
        assert!(!dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT));
        // Frames with no wheel event: the gesture goes stale.
        for _ in 0..40 {
            dropdown_frame(&ctx, false, OVER_BOX, BOX_RECT);
        }
        assert!(
            dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT),
            "a new gesture over a dropdown should be claimable"
        );
    }

    /// The preference still wins outright.
    #[test]
    fn the_preference_disables_it_entirely() {
        // Warmed up as the live UI is (hover resolves against the previous
        // pass), so only the preference differs between the two contexts.
        let enabled = cycling_ctx();
        dropdown_frame(&enabled, false, OVER_BOX, BOX_RECT);
        assert!(dropdown_frame(&enabled, true, OVER_BOX, BOX_RECT), "with the preference on, the same setup cycles");
        let disabled = cycling_ctx();
        set_combo_scroll_cycle_enabled(&disabled, false);
        dropdown_frame(&disabled, false, OVER_BOX, BOX_RECT);
        assert!(!dropdown_frame(&disabled, true, OVER_BOX, BOX_RECT));
    }

    #[test]
    fn combo_scroll_next_index_clamps_and_uses_delta_direction() {
        assert_eq!(combo_scroll_next_index(1, 3, 1), Some(2));
        assert_eq!(combo_scroll_next_index(1, 3, 120), Some(2));
        assert_eq!(combo_scroll_next_index(1, 3, -1), Some(0));
        assert_eq!(combo_scroll_next_index(1, 3, -120), Some(0));
        assert_eq!(combo_scroll_next_index(0, 3, -1), None);
        assert_eq!(combo_scroll_next_index(2, 3, 1), None);
        assert_eq!(combo_scroll_next_index(0, 0, 1), None);
    }

    #[test]
    fn a_wheel_from_out_of_range_lands_on_the_nearest_end() {
        assert_eq!(combo_scroll_next_i64(500, -1, 9, -1), Some(9));
        assert_eq!(combo_scroll_next_i64(500, -1, 9, 1), None);
        assert_eq!(combo_scroll_next_i64(-5, 0, 9, 1), Some(0));
        assert_eq!(combo_scroll_next_i64(-5, 0, 9, -1), None);
        assert_eq!(combo_scroll_next_i64(3, 0, 9, 1), Some(4));
        assert_eq!(combo_scroll_next_i64(9, 0, 9, 1), None);
    }
}

//! What the previews remember from one session to the next
//! ([`ViewportPrefs`]): one value of the app's preferences, shared by every
//! tag pane, with its own reading and writing of the preferences file.

use serde_json::{Value, json};

use super::next::host::input::bindings::{SPEED_MAX, SPEED_MIN};
use super::next::host::input::{RightClick, ScrollMeaning};
use super::state::{DEFAULT_MODEL_SETUP_WIDTH, MAX_MODEL_SETUP_WIDTH, MIN_MODEL_SETUP_WIDTH, ModelPreviewBackground, ModelShading};

/// The previews' saved settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct ViewportPrefs {
    /// The width of the cards beside an object, dragged by their edge.
    pub(in crate::app) setup_width: f32,
    /// An object is drawn in perspective, or orthographic when cleared.
    pub(in crate::app) perspective: bool,
    /// What an object's viewport is cleared to.
    pub(in crate::app) background: ModelPreviewBackground,
    /// A snapshot's size, as a scale of its viewport's.
    pub(in crate::app) snapshot_scale: f32,
    /// How an object is shaded when its preview opens: the last one picked.
    pub(in crate::app) shading: ModelShading,
    /// Draw other open tags' unsaved edits (a shader being tuned) in place
    /// of their saved files.
    pub(in crate::app) unsaved_edits: bool,
    /// What scrolling does over a level.
    pub(in crate::app) scroll: ScrollMeaning,
    /// What a right-click on a level's geometry does.
    pub(in crate::app) right_click: RightClick,
    /// Invert mouse look (Halo 4's Sapien has it), for levels and objects.
    pub(in crate::app) invert_look: bool,
    /// Lock aspect ratio (Halo 3's Sapien and later): a level's picture
    /// keeps 16:9 inside its rect.
    pub(in crate::app) lock_aspect: bool,
    /// Leave out the status strip under a level.
    pub(in crate::app) hide_readouts: bool,
    /// Flying speed as a multiple of the game's table.
    pub(in crate::app) speed: f32,
}

impl Default for ViewportPrefs {
    fn default() -> Self {
        Self {
            setup_width: DEFAULT_MODEL_SETUP_WIDTH,
            perspective: true,
            background: ModelPreviewBackground::Theme,
            snapshot_scale: 1.0,
            shading: ModelShading::Textured,
            unsaved_edits: false,
            scroll: ScrollMeaning::default(),
            right_click: RightClick::default(),
            invert_look: false,
            lock_aspect: false,
            hide_readouts: false,
            speed: 1.0,
        }
    }
}

fn scroll_name(scroll: ScrollMeaning) -> &'static str {
    match scroll {
        ScrollMeaning::Auto => "auto",
        ScrollMeaning::Speed => "speed",
        ScrollMeaning::Dolly => "dolly",
    }
}

fn right_click_name(right_click: RightClick) -> &'static str {
    match right_click {
        RightClick::Menu => "menu",
        RightClick::Create => "create",
    }
}

impl ViewportPrefs {
    /// The settings kept in `value`, the preferences file's object. A value
    /// that is missing or bad gives its default.
    pub(in crate::app) fn from_json(value: &Value) -> Self {
        let default = Self::default();
        let flag = |key: &str, default: bool| value.get(key).and_then(Value::as_bool).unwrap_or(default);
        let name = |key: &str| value.get(key).and_then(Value::as_str);
        let number = |key: &str| value.get(key).and_then(Value::as_f64).map(|number| number as f32).filter(|number| number.is_finite());
        Self {
            setup_width: number("model_setup_width").unwrap_or(default.setup_width).clamp(MIN_MODEL_SETUP_WIDTH, MAX_MODEL_SETUP_WIDTH),
            perspective: flag("model_preview_perspective", default.perspective),
            background: name("model_preview_background").and_then(ModelPreviewBackground::from_str).unwrap_or(default.background),
            snapshot_scale: number("model_preview_snapshot_scale").filter(|scale| *scale > 0.0).unwrap_or(default.snapshot_scale),
            shading: name("model_preview_shading").and_then(ModelShading::from_str).unwrap_or(default.shading),
            unsaved_edits: flag("model_preview_unsaved_edits", default.unsaved_edits),
            scroll: name("viewport_scroll")
                .and_then(|name| [ScrollMeaning::Auto, ScrollMeaning::Speed, ScrollMeaning::Dolly].into_iter().find(|scroll| scroll_name(*scroll) == name))
                .unwrap_or(default.scroll),
            right_click: name("viewport_right_click")
                .and_then(|name| [RightClick::Menu, RightClick::Create].into_iter().find(|choice| right_click_name(*choice) == name))
                .unwrap_or(default.right_click),
            invert_look: flag("viewport_invert_look", default.invert_look),
            lock_aspect: flag("viewport_lock_aspect", default.lock_aspect),
            hide_readouts: flag("viewport_hide_readouts", default.hide_readouts),
            speed: number("viewport_speed").filter(|speed| *speed > 0.0).map_or(default.speed, |speed| speed.clamp(SPEED_MIN, SPEED_MAX)),
        }
    }

    /// Write the settings into `value`, the preferences file's object.
    pub(in crate::app) fn write_json(&self, value: &mut Value) {
        value["model_setup_width"] = json!(self.setup_width);
        value["model_preview_perspective"] = json!(self.perspective);
        value["model_preview_background"] = json!(self.background.as_str());
        value["model_preview_snapshot_scale"] = json!(self.snapshot_scale);
        value["model_preview_shading"] = json!(self.shading.as_str());
        value["model_preview_unsaved_edits"] = json!(self.unsaved_edits);
        value["viewport_scroll"] = json!(scroll_name(self.scroll));
        value["viewport_right_click"] = json!(right_click_name(self.right_click));
        value["viewport_invert_look"] = json!(self.invert_look);
        value["viewport_lock_aspect"] = json!(self.lock_aspect);
        value["viewport_hide_readouts"] = json!(self.hide_readouts);
        value["viewport_speed"] = json!(self.speed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A preferences file written before the level's settings were kept
    /// reads as it always did, and what is written reads back the same.
    #[test]
    fn a_preferences_file_reads_the_same_and_round_trips() {
        let old = json!({
            "model_setup_width": 500.0,
            "model_preview_perspective": false,
            "model_preview_background": "green_screen",
            "model_preview_snapshot_scale": 2.5,
            "model_preview_shading": "wireframe",
            "model_preview_unsaved_edits": true,
        });
        let read = ViewportPrefs::from_json(&old);
        let expected = ViewportPrefs {
            setup_width: 500.0,
            perspective: false,
            background: ModelPreviewBackground::GreenScreen,
            snapshot_scale: 2.5,
            shading: ModelShading::Wireframe,
            unsaved_edits: true,
            ..ViewportPrefs::default()
        };
        assert_eq!(read, expected);

        let all = ViewportPrefs {
            scroll: ScrollMeaning::Dolly,
            right_click: RightClick::Create,
            invert_look: true,
            lock_aspect: true,
            hide_readouts: true,
            speed: 20.0,
            ..expected
        };
        let mut written = json!({ "expert_mode": true });
        all.write_json(&mut written);
        assert_eq!(ViewportPrefs::from_json(&written), all);
        assert_eq!(written["expert_mode"], json!(true), "the file's other values stay");
        for (key, kept) in old.as_object().expect("an object") {
            assert_eq!(&written[key], kept, "{key} is written as it was read");
        }
    }

    #[test]
    fn a_missing_or_bad_value_gives_its_default() {
        assert_eq!(ViewportPrefs::from_json(&json!({ "model_preview_size": 2.0 })), ViewportPrefs::default());
        let bad = json!({
            "model_setup_width": "wide",
            "model_preview_perspective": 1,
            "model_preview_background": "plaid",
            "model_preview_snapshot_scale": -1.0,
            "model_preview_shading": 3,
            "model_preview_unsaved_edits": "yes",
            "viewport_scroll": "sideways",
            "viewport_right_click": null,
            "viewport_invert_look": 1,
            "viewport_speed": 0.0,
        });
        assert_eq!(ViewportPrefs::from_json(&bad), ViewportPrefs::default());
        let width = |width: f64| ViewportPrefs::from_json(&json!({ "model_setup_width": width })).setup_width;
        assert_eq!((width(10.0), width(1.0e9)), (MIN_MODEL_SETUP_WIDTH, MAX_MODEL_SETUP_WIDTH));
        assert_eq!(ViewportPrefs::from_json(&json!({ "viewport_speed": 1.0e9 })).speed, SPEED_MAX);
    }
}

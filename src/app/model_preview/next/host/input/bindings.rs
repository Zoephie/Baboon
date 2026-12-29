//! Every binding of the two viewports, in one place.
//!
//! A level ([`super::InputTable::Level`]) has Sapien's:
//!
//! - [`KEY_BINDINGS`]: the key presses that run an [`Action`]. The viewport
//!   dispatches through [`action_for`], so the code and the table cannot
//!   drift; the help overlay (`?`) lists the same rows.
//! - [`HELP_ROWS`]: the held keys and pointer gestures, which the gesture
//!   machine ([`super::gestures`]) reads from the key lists below
//!   ([`MOVE_FORWARD`] …). They are listed for the help overlay.
//! - [`speed_steps`]: each game's speed step table.
//!
//! An object ([`super::InputTable::Object`]) has a model viewer's: a drag
//! turns it, the middle button or Shift moves it, the wheel zooms to the
//! pointer ([`OBJECT_HELP_ROWS`]), and of the keys only those of
//! [`object_action_for`].
//!
//! The rule for a level: every action works with a one-button pointer or a
//! trackpad and the keyboard; nothing needs a middle button or a wheel.
//! Sapien's own bindings are kept where they need neither and do not clash
//! with a platform convention. On macOS Sapien's Ctrl is Cmd (Ctrl+click is
//! the secondary click there) and Alt is Option.

use blam_tags::game::GameId;
use eframe::egui::{Key, Modifiers};

use crate::app::model_preview::next::host::toolbar::ToolMode;

/// The platform whose conventions the bindings follow. Passed in, not
/// read from `cfg`, so a test can drive either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    /// Windows and Linux.
    Other,
}

impl Platform {
    /// The platform this build runs on.
    pub fn current() -> Platform {
        if cfg!(target_os = "macos") { Platform::MacOs } else { Platform::Other }
    }

    /// Sapien's Ctrl as this platform spells it.
    pub fn command_name(self) -> &'static str {
        match self {
            Platform::MacOs => "Cmd",
            Platform::Other => "Ctrl",
        }
    }

    /// Sapien's Alt as this platform spells it.
    pub fn alt_name(self) -> &'static str {
        match self {
            Platform::MacOs => "Option",
            Platform::Other => "Alt",
        }
    }
}

/// Whether a physical Ctrl is down that is not the platform's command key:
/// on macOS Ctrl is never the command (Cmd is), elsewhere it always is.
pub fn extra_ctrl(modifiers: Modifiers) -> bool {
    modifiers.ctrl && !(modifiers.command && !modifiers.mac_cmd)
}

/// A key and the modifiers it needs. `command` is egui's
/// `Modifiers::command`: Cmd on macOS, Ctrl elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub key: Key,
    pub command: bool,
    pub alt: bool,
    /// `None`: Shift may be up or down (`?` is typed with Shift on most
    /// layouts).
    pub shift: Option<bool>,
}

impl Chord {
    const fn plain(key: Key) -> Chord {
        Chord { key, command: false, alt: false, shift: Some(false) }
    }

    const fn command(key: Key) -> Chord {
        Chord { key, command: true, alt: false, shift: Some(false) }
    }

    const fn alt(key: Key) -> Chord {
        Chord { key, command: false, alt: true, shift: Some(false) }
    }

    /// Whether a press of `key` with `modifiers` is this chord. A physical
    /// Ctrl that is not the command key (macOS) never matches: Ctrl+[ is
    /// not [ there.
    pub fn matches(self, key: Key, modifiers: Modifiers) -> bool {
        key == self.key
            && modifiers.command == self.command
            && modifiers.alt == self.alt
            && self.shift.is_none_or(|shift| shift == modifiers.shift)
            && !extra_ctrl(modifiers)
    }

    /// The chord as `platform` writes it, e.g. "Cmd+G" or "Alt+Left".
    pub fn label(self, platform: Platform) -> String {
        let mut text = String::new();
        if self.command {
            text.push_str(platform.command_name());
            text.push('+');
        }
        if self.alt {
            text.push_str(platform.alt_name());
            text.push('+');
        }
        if self.shift == Some(true) {
            text.push_str("Shift+");
        }
        text.push_str(self.key.symbol_or_name());
        text
    }
}

/// Which platforms a binding exists on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    All,
    MacOsOnly,
}

impl On {
    pub fn includes(self, platform: Platform) -> bool {
        match self {
            On::All => true,
            On::MacOsOnly => platform == Platform::MacOs,
        }
    }
}

/// Back or forward through the selection history (the editor keeps it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryStep {
    Back,
    Forward,
}

/// What a key press asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Choose a tool mode (the toolbar refuses one not yet offered).
    Mode(ToolMode),
    /// One step down / up the game's speed table.
    SpeedDown,
    SpeedUp,
    /// Open Snap Camera (H4 dlg 295), prefilled with the selection's place.
    SnapCamera,
    /// Fly to the selection, framed (the context menu's Go To).
    FrameSelection,
    History(HistoryStep),
    /// Show or hide the bindings overlay.
    Help,
    /// Cancel the drag in flight, else clear the selection.
    Escape,
    /// Reveal the Level card and open its zone-set picker (Ctrl+B).
    SwitchZoneSet,
    /// Halo CE: flip the encounter labels (Sapien's `M`).
    EncounterLabels,
    /// Reveal the Palettes card, Sapien's Edit Types (Cmd/Ctrl+E).
    EditTypes,
}

/// One key binding.
#[derive(Clone, Copy, Debug)]
pub struct KeyBinding {
    pub action: Action,
    pub chord: Chord,
    pub on: On,
    /// What Sapien binds, and in which games, for the help overlay.
    pub sapien: &'static str,
    pub what: &'static str,
}

/// The key presses the viewport answers while it has the keyboard (the
/// pointer is over it, or a gesture of its own is in flight, and no text
/// field is focused).
pub const KEY_BINDINGS: &[KeyBinding] = &[
    KeyBinding { action: Action::Mode(ToolMode::Look), chord: Chord::plain(Key::Num1), on: On::All, sapien: "–", what: "Look mode" },
    KeyBinding { action: Action::Mode(ToolMode::Select), chord: Chord::plain(Key::Num2), on: On::All, sapien: "–", what: "Select mode" },
    KeyBinding { action: Action::Mode(ToolMode::Move), chord: Chord::plain(Key::Num3), on: On::All, sapien: "–", what: "Move mode" },
    KeyBinding { action: Action::Mode(ToolMode::Rotate), chord: Chord::plain(Key::Num4), on: On::All, sapien: "–", what: "Rotate mode" },
    KeyBinding { action: Action::Mode(ToolMode::Scale), chord: Chord::plain(Key::Num5), on: On::All, sapien: "–", what: "Scale mode" },
    KeyBinding { action: Action::Mode(ToolMode::Place), chord: Chord::plain(Key::Num6), on: On::All, sapien: "–", what: "Place mode" },
    KeyBinding { action: Action::Mode(ToolMode::Paint), chord: Chord::plain(Key::Num7), on: On::All, sapien: "–", what: "Paint mode" },
    KeyBinding { action: Action::Mode(ToolMode::Ruler), chord: Chord::plain(Key::Num8), on: On::All, sapien: "–", what: "Ruler mode" },
    KeyBinding { action: Action::SpeedDown, chord: Chord::plain(Key::OpenBracket), on: On::All, sapien: "wheel down (H3+)", what: "Camera speed: one step down" },
    KeyBinding { action: Action::SpeedUp, chord: Chord::plain(Key::CloseBracket), on: On::All, sapien: "wheel up (H3+)", what: "Camera speed: one step up" },
    KeyBinding { action: Action::FrameSelection, chord: Chord::plain(Key::G), on: On::All, sapien: "– (F is down in Sapien)", what: "Go to the selection" },
    KeyBinding { action: Action::SnapCamera, chord: Chord::command(Key::G), on: On::All, sapien: "Ctrl+G Snap Camera (H4)", what: "Snap camera to a point…" },
    KeyBinding { action: Action::History(HistoryStep::Back), chord: Chord::alt(Key::ArrowLeft), on: On::All, sapien: "Alt+Left (H2+)", what: "Selection history: back" },
    KeyBinding { action: Action::History(HistoryStep::Forward), chord: Chord::alt(Key::ArrowRight), on: On::All, sapien: "Alt+Right (H2+)", what: "Selection history: forward" },
    KeyBinding { action: Action::History(HistoryStep::Back), chord: Chord::command(Key::OpenBracket), on: On::MacOsOnly, sapien: "Alt+Left (H2+)", what: "Selection history: back" },
    KeyBinding { action: Action::History(HistoryStep::Forward), chord: Chord::command(Key::CloseBracket), on: On::MacOsOnly, sapien: "Alt+Right (H2+)", what: "Selection history: forward" },
    KeyBinding { action: Action::SwitchZoneSet, chord: Chord::command(Key::B), on: On::All, sapien: "Ctrl+B (all)", what: "Switch zone set / BSP…" },
    KeyBinding { action: Action::EditTypes, chord: Chord::command(Key::E), on: On::All, sapien: "Ctrl+E Edit Types (all)", what: "Edit Types (palettes)…" },
    KeyBinding { action: Action::EncounterLabels, chord: Chord::plain(Key::M), on: On::All, sapien: "M encounter labels (CE)", what: "Encounter labels (Halo CE)" },
    KeyBinding { action: Action::Escape, chord: Chord::plain(Key::Escape), on: On::All, sapien: "Shift+Esc exits Sapien (not bound)", what: "Cancel the drag, else clear the selection" },
    KeyBinding {
        action: Action::Help,
        chord: Chord { key: Key::Questionmark, command: false, alt: false, shift: None },
        on: On::All,
        sapien: "–",
        what: "Show or hide this list",
    },
];

/// The action a press of `key` with `modifiers` runs on `platform`, if any.
pub fn action_for(key: Key, modifiers: Modifiers, platform: Platform) -> Option<Action> {
    KEY_BINDINGS
        .iter()
        .find(|binding| binding.on.includes(platform) && binding.chord.matches(key, modifiers))
        .map(|binding| binding.action)
}

/// The actions an object's viewport answers: the overlay and its Escape. The
/// level's others have nothing to act on there.
pub fn object_action_for(key: Key, modifiers: Modifiers, platform: Platform) -> Option<Action> {
    action_for(key, modifiers, platform).filter(|action| matches!(action, Action::Help | Action::Escape))
}

// Held keys, read by the gesture machine. Sapien CE and Reach fly on
// W/A/S/D with R/F up and down; Baboon keeps its own E/Q as well. Sapien's optional Q look toggle (an HS global,
// off by default in R/H4) is not taken.
pub const MOVE_FORWARD: &[Key] = &[Key::W];
pub const MOVE_BACK: &[Key] = &[Key::S];
pub const MOVE_LEFT: &[Key] = &[Key::A];
pub const MOVE_RIGHT: &[Key] = &[Key::D];
pub const MOVE_UP: &[Key] = &[Key::E, Key::R];
pub const MOVE_DOWN: &[Key] = &[Key::Q, Key::F];
/// Every movement key.
pub const MOVE_KEYS: &[Key] = &[Key::W, Key::S, Key::A, Key::D, Key::E, Key::R, Key::Q, Key::F];
/// Held: the cursor is grabbed and motion looks, unless the tool gives
/// Space a meaning of its own.
pub const LOOK_HOLD: Key = Key::Space;

/// A tap is a press and release inside this many seconds (Shift).
pub const TAP_SECONDS: f64 = 0.25;
/// A pointer press that moves this many points becomes a drag (the right
/// button looks past it; under it, it is the context menu).
pub const DRAG_THRESHOLD: f32 = 4.0;
/// Two clicks inside this time and distance make a double-click.
pub const DOUBLE_CLICK_SECONDS: f64 = 0.3;
pub const DOUBLE_CLICK_DISTANCE: f32 = 6.0;
/// Radians of look per point of pointer motion.
pub const LOOK_RADIANS_PER_POINT: f32 = 0.005;
/// A wheel notch scales the speed by this (H3+ Sapien).
pub const WHEEL_SPEED_STEP: f32 = 1.3;
/// The speed multiplier's bounds (H3+ Sapien clamps to 1/1024…256).
pub const SPEED_MIN: f32 = 1.0 / 1024.0;
pub const SPEED_MAX: f32 = 256.0;
/// Points of scroll a wheel line counts as, where a line scroll dollies.
pub const POINTS_PER_LINE: f32 = 40.0;
/// Points of scroll that dolly one second of flight.
pub const DOLLY_POINTS_PER_SECOND: f32 = 100.0;
/// Seconds of flight a pinch dollies per e-fold of its factor.
pub const PINCH_SECONDS: f32 = 4.0;

/// Radians an object turns per point of a drag.
pub const TURN_RADIANS_PER_POINT: f32 = 0.01;
/// How far over an object the view climbs, radians either way.
pub const OBJECT_PITCH_LIMIT: f32 = 1.45;
/// Points of scroll that zoom an object by one e-fold.
pub const ZOOM_POINTS_PER_E_FOLD: f32 = 450.0;

/// One row of the help overlay for a held key or pointer gesture.
#[derive(Clone, Copy, Debug)]
pub struct HelpRow {
    pub what: &'static str,
    /// The binding, `{cmd}` and `{alt}` standing for the platform's names.
    pub how: &'static str,
    /// What Sapien binds; empty for an object, which no Sapien shows alone.
    pub sapien: &'static str,
}

/// The held and pointer bindings (the key presses are [`KEY_BINDINGS`]).
pub const HELP_ROWS: &[HelpRow] = &[
    HelpRow { what: "Look", how: "Right-drag · {alt}+drag · hold Space and move · drag in Look mode · middle-drag", sapien: "MMB held (all)" },
    HelpRow { what: "Context menu", how: "Right-click (Ctrl+click on macOS)", sapien: "none: RMB was the tool's" },
    HelpRow { what: "Move", how: "W/A/S/D · up E or R · down Q or F", sapien: "W/A/S/D, R/F (CE, R)" },
    HelpRow { what: "Faster", how: "hold Ctrl ×10 · hold Shift while moving ×4", sapien: "LCtrl ×10 (CE, R)" },
    HelpRow { what: "Speed step", how: "tap Shift (cycles the game's steps) · [ and ] · the speed slider", sapien: "Shift (all)" },
    HelpRow { what: "Speed", how: "mouse wheel ×1.3 a notch · {alt}+two-finger scroll", sapien: "wheel (H3+)" },
    HelpRow { what: "Dolly", how: "two-finger scroll (sideways strafes) · pinch · {cmd}+scroll", sapien: "–" },
    HelpRow { what: "Select", how: "click · Shift+click adds · {cmd}+click toggles · drag on empty space in Select mode boxes", sapien: "click, Shift adds, Ctrl toggles (H3+)" },
    HelpRow { what: "Fly to", how: "double-click: 2.5 wu back from the point (an object: from its origin)", sapien: "double-click (all)" },
    HelpRow { what: "Frame selection", how: "G · the Camera card's Go To", sapien: "Go To Selection (CE)" },
    HelpRow { what: "Selection history", how: "mouse back / forward buttons", sapien: "X1 / X2 (H2+)" },
];

/// An object's pointer bindings.
pub const OBJECT_HELP_ROWS: &[HelpRow] = &[
    HelpRow { what: "Turn", how: "drag", sapien: "" },
    HelpRow { what: "Move", how: "middle-drag · Shift+drag", sapien: "" },
    HelpRow { what: "Zoom to the pointer", how: "mouse wheel · two-finger scroll · pinch", sapien: "" },
];

/// `row.how` with the platform's modifier names.
pub fn help_text(row: &HelpRow, platform: Platform) -> String {
    row.how.replace("{cmd}", platform.command_name()).replace("{alt}", platform.alt_name())
}

/// The speed steps a Shift tap cycles in `game`, as its Sapien has them:
/// multipliers of the level's base speed.
pub fn speed_steps(game: Option<GameId>) -> &'static [f32] {
    const CE: &[f32] = &[1.0, 5.0, 20.0, 40.0, 60.0];
    const H2_REACH: &[f32] = &[1.0, 5.0, 20.0, 40.0, 100.0];
    const H3: &[f32] = &[1.0, 5.0, 14.0, 28.0, 64.0];
    const H4: &[f32] = &[0.2, 1.0, 5.0, 20.0, 60.0, 200.0];
    match game {
        Some(GameId::HaloCe) => CE,
        Some(GameId::Halo3 | GameId::Halo3Odst) => H3,
        // H2AMP's Sapien is Halo 4's recompiled. Halo 5 has
        // no Sapien: it takes its parent engine's.
        Some(GameId::Halo4 | GameId::Halo2Amp | GameId::Halo5 | GameId::HaloCeSpeartest) => H4,
        // Campaign Evolved has no Sapien; its tags are Reach's.
        Some(GameId::Halo2 | GameId::HaloReach | GameId::CampaignEvolved) | None => H2_REACH,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows_ctrl() -> Modifiers {
        Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
    }

    fn mac_cmd() -> Modifiers {
        Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE }
    }

    fn mac_ctrl() -> Modifiers {
        Modifiers { ctrl: true, ..Modifiers::NONE }
    }

    /// The modifiers a chord is pressed with on `platform`.
    fn modifiers_of(chord: Chord, platform: Platform) -> Modifiers {
        let mut modifiers = if chord.command {
            match platform {
                Platform::MacOs => mac_cmd(),
                Platform::Other => windows_ctrl(),
            }
        } else {
            Modifiers::NONE
        };
        modifiers.alt = chord.alt;
        modifiers.shift = chord.shift.unwrap_or(false);
        modifiers
    }

    #[test]
    fn every_key_binding_dispatches_to_its_own_action() {
        for platform in [Platform::MacOs, Platform::Other] {
            let mut seen = 0;
            for binding in KEY_BINDINGS.iter().filter(|b| b.on.includes(platform)) {
                let modifiers = modifiers_of(binding.chord, platform);
                assert_eq!(
                    action_for(binding.chord.key, modifiers, platform),
                    Some(binding.action),
                    "{} on {platform:?}",
                    binding.chord.label(platform)
                );
                seen += 1;
            }
            println!("{platform:?}: {seen} key bindings dispatched");
            assert_eq!(seen, if platform == Platform::MacOs { 21 } else { 19 });
        }
    }

    #[test]
    fn no_two_bindings_share_a_chord() {
        for platform in [Platform::MacOs, Platform::Other] {
            let rows: Vec<_> = KEY_BINDINGS.iter().filter(|b| b.on.includes(platform)).collect();
            for (i, a) in rows.iter().enumerate() {
                for b in &rows[i + 1..] {
                    let modifiers = modifiers_of(a.chord, platform);
                    assert!(
                        !b.chord.matches(a.chord.key, modifiers),
                        "{} and {} collide on {platform:?}",
                        a.what,
                        b.what
                    );
                }
            }
        }
    }

    #[test]
    fn macos_history_chords_exist_only_on_macos() {
        assert_eq!(
            action_for(Key::OpenBracket, mac_cmd(), Platform::MacOs),
            Some(Action::History(HistoryStep::Back))
        );
        // On Windows Ctrl+[ is nothing; a plain [ is a speed step on both.
        assert_eq!(action_for(Key::OpenBracket, windows_ctrl(), Platform::Other), None);
        assert_eq!(action_for(Key::OpenBracket, Modifiers::NONE, Platform::Other), Some(Action::SpeedDown));
        assert_eq!(action_for(Key::OpenBracket, Modifiers::NONE, Platform::MacOs), Some(Action::SpeedDown));
    }

    #[test]
    fn a_macos_ctrl_is_not_the_command() {
        // Ctrl+G on a Mac is not Snap Camera (Cmd+G is), and Ctrl+[ is not [.
        assert_eq!(action_for(Key::G, mac_ctrl(), Platform::MacOs), None);
        assert_eq!(action_for(Key::G, mac_cmd(), Platform::MacOs), Some(Action::SnapCamera));
        assert_eq!(action_for(Key::OpenBracket, mac_ctrl(), Platform::MacOs), None);
        assert_eq!(action_for(Key::G, windows_ctrl(), Platform::Other), Some(Action::SnapCamera));
    }

    /// An object's view opens and closes the overlay and answers nothing
    /// else: a level's keys would act on things it does not have.
    #[test]
    fn an_object_answers_only_the_overlays_keys() {
        for platform in [Platform::MacOs, Platform::Other] {
            let answered: Vec<_> = KEY_BINDINGS
                .iter()
                .filter(|binding| binding.on.includes(platform))
                .filter_map(|binding| object_action_for(binding.chord.key, modifiers_of(binding.chord, platform), platform))
                .collect();
            assert_eq!(answered, [Action::Escape, Action::Help], "{platform:?}");
        }
    }

    #[test]
    fn help_shows_the_platforms_names() {
        let row = HELP_ROWS.iter().find(|r| r.what == "Look").unwrap();
        assert!(help_text(row, Platform::MacOs).contains("Option+drag"));
        assert!(help_text(row, Platform::Other).contains("Alt+drag"));
        assert_eq!(Chord::command(Key::G).label(Platform::MacOs), "Cmd+G");
        assert_eq!(Chord::command(Key::G).label(Platform::Other), "Ctrl+G");
    }

    #[test]
    fn speed_tables_follow_the_census() {
        assert_eq!(speed_steps(Some(GameId::HaloCe)), &[1.0, 5.0, 20.0, 40.0, 60.0]);
        assert_eq!(speed_steps(Some(GameId::Halo2)), &[1.0, 5.0, 20.0, 40.0, 100.0]);
        assert_eq!(speed_steps(Some(GameId::Halo3)), &[1.0, 5.0, 14.0, 28.0, 64.0]);
        assert_eq!(speed_steps(Some(GameId::Halo3Odst)), speed_steps(Some(GameId::Halo3)));
        assert_eq!(speed_steps(Some(GameId::HaloReach)), &[1.0, 5.0, 20.0, 40.0, 100.0]);
        assert_eq!(speed_steps(Some(GameId::Halo4)), &[0.2, 1.0, 5.0, 20.0, 60.0, 200.0]);
        assert_eq!(speed_steps(Some(GameId::Halo2Amp)), speed_steps(Some(GameId::Halo4)));
        // Control: the H4 table is not Reach's.
        assert_ne!(speed_steps(Some(GameId::Halo4)), speed_steps(Some(GameId::HaloReach)));
    }
}

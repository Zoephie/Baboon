//! What each game's loads do differently, as one value per game. Each game's
//! folder defines its own, `load/games.rs` picks it by the kit's game, and the
//! shared readers read its flags rather than naming a game.

use crate::app::model_preview::gen3::rules::Gen3Rules;
use crate::app::model_preview::particles::ParticleRules;
use blam_tags::TagFile;

/// One game's choices, flag by flag.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GameRules {
    /// Whether a unit holds the settings' weapons and its variants attach
    /// their children: every game past Halo CE.
    pub(crate) unit_weapons: bool,
    /// Whether a held weapon places the hands by the graph's legacy
    /// `weapon ik`. Halo 4's graphs use data-driven animation, which places
    /// them by IK sets and chains (`biped_postprocess_node_matrices`, X360
    /// 0x84B1A738).
    pub(crate) legacy_weapon_ik: bool,
    /// Whether a variant's NONE instance group shows every instance, as Reach
    /// and Halo 4 (the 360's 0x8325C1B8) do.
    pub(crate) none_instance_takes_all: bool,
    /// The hand marker a unit names for a weapon of its own, before its
    /// `right_hand_node` / `left_hand_node`: Halo 4's `weapon specific
    /// markers`.
    pub(crate) weapon_hand_marker: Option<WeaponHandMarker>,
    /// Whether the unit's IK reaches for its held weapon's markers where they
    /// ride: Reach's IK chains and Halo 4's IK sets.
    pub(crate) ik_markers_on_weapons: bool,
    /// What its particles do differently.
    pub(crate) particles: ParticleRules,
    /// Whether an object's effect attachments carry their vectors, as
    /// Reach's do.
    pub(crate) effect_vectors: bool,
    /// Whether those vectors sit at the object's origin rather than the
    /// attachment's marker: Halo 3's `effect_new_looping` (Ares
    /// `effects.cpp:1602`) builds them from `object_get_origin`, and looks
    /// a location's name up among them even when it is the marker's.
    pub(crate) effect_vectors_at_origin: bool,
    /// Whether an effect part naming another `effect` plays it. Halo 3's and
    /// ODST's `event_generate_part` has no case for one (MCC halo3.dll
    /// 0x180154288: `ltvl obje rwrd sefc snd! ligh beam char cntl decs jpt!`;
    /// Ares `effects.cpp:6528` warns "unsupported tag type"), so they leave
    /// it out; the others keep the preview's reading, untraced.
    pub(crate) effect_parts_play_effects: bool,
    /// The Halo 3 family's choices.
    pub(crate) gen3: Gen3Rules,
    /// Whether the preview resolves its materials to textures. The kits it
    /// was checked against: H3EK's, H3ODSTEK's and HREK's render-method
    /// shaders, Halo 4's, Halo 2's template-and-parameters `shader`, and Halo
    /// CE's model and environment shaders. Other kits may share a tag
    /// container generation, but that alone does not make their texture
    /// path supported.
    pub(crate) textures: bool,
    /// Whether the panel offers Default Lights, PRT, Bloom and Self Shadow,
    /// which change what its models draw.
    pub(crate) lit_options: bool,
    /// The game's own object controls, each in its sidebar section beside
    /// the shared ones.
    pub(crate) object_controls: ObjectControls,
    /// Whether something of the object runs on at `time` outside what the
    /// frame knows moves, so the view keeps drawing.
    pub(crate) runs_on:
        Option<fn(&crate::app::model_preview::data::ModelPreviewData, &crate::app::model_preview::state::ModelPreviewState, f32) -> bool>,
}

/// The view menu's own settings for a model its game shows differently,
/// such as one drawn from another engine's meshes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OwnViewSettings {
    /// Drawn after the shading choices.
    pub(crate) draw: fn(&mut eframe::egui::Ui, &mut crate::app::model_preview::state::ModelPreviewState),
    /// Whether the model's tag overlays (render, collision and physics
    /// models, markers) have no toggles, its geometry being none of them.
    pub(crate) hides_overlays: bool,
}

/// A game's own controls for an object, by the sidebar section each goes
/// in: after the shared weapon pickers, event effects and function sliders.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ObjectControls {
    pub(crate) weapons: SectionControls,
    pub(crate) effects: SectionControls,
    pub(crate) functions: SectionControls,
}

impl ObjectControls {
    /// A game with none of its own.
    pub(crate) const NONE: Self = Self {
        weapons: SectionControls::NONE,
        effects: SectionControls::NONE,
        functions: SectionControls::NONE,
    };
}

/// One section's share of a game's own controls.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SectionControls {
    /// Whether the object has any of them to show.
    pub(crate) has: fn(&crate::app::model_preview::data::ModelPreviewData) -> bool,
    pub(crate) draw: ObjectControlsDraw,
    /// Whether anything they set is away from where it starts, which the
    /// section's Reset puts back.
    pub(crate) changed:
        fn(&crate::app::model_preview::data::ModelPreviewData, &crate::app::model_preview::state::ModelPreviewState) -> bool,
    pub(crate) reset: fn(&crate::app::model_preview::data::ModelPreviewData, &mut crate::app::model_preview::state::ModelPreviewState),
}

impl SectionControls {
    /// No controls of the game's own.
    pub(crate) const NONE: Self = Self {
        has: |_| false,
        draw: |_, _, _| {},
        changed: |_, _| false,
        reset: |_, _| {},
    };
}

pub(crate) type ObjectControlsDraw = fn(
    &mut eframe::egui::Ui,
    &crate::app::model_preview::data::ModelPreviewData,
    &mut crate::app::model_preview::state::ModelPreviewState,
);

/// A unit's own hand marker for a weapon: the unit, the weapon, and whether
/// it goes in the left hand.
pub(crate) type WeaponHandMarker = fn(&TagFile, &TagFile, bool) -> Option<String>;

impl GameRules {
    /// A game with none of its own: what the shared readers do unless told.
    pub(crate) const DEFAULT: Self = Self {
        unit_weapons: false,
        legacy_weapon_ik: true,
        none_instance_takes_all: false,
        weapon_hand_marker: None,
        ik_markers_on_weapons: false,
        particles: ParticleRules::DEFAULT,
        effect_vectors: false,
        effect_vectors_at_origin: false,
        effect_parts_play_effects: true,
        gen3: Gen3Rules::DEFAULT,
        textures: false,
        lit_options: true,
        object_controls: ObjectControls::NONE,
        runs_on: None,
    };
}

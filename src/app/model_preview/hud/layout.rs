//! Where each widget of a HUD lands, and whether it shows, for one screen
//! mode and one set of game states.
//!
//! Widgets are placed in the curvature's virtual screen (1280 by 720 for
//! fullscreen wide), which the HUD's shaders then stretch over the safe area
//! of the real screen and bend through the curvature's nine points.

use std::borrow::Cow;
use std::collections::HashSet;

use super::read::{
    Animation, Base, Curvature, HudDefinition, Layer, Placement, ScreenMode, StateTree, Track, WidgetKind,
};

/// The game states that hold, by `chud_state_enum` name.
pub(crate) type GameStates = HashSet<String>;

/// What the preview opens on: a player on foot with a weapon in hand,
/// unzoomed, with the screen to themselves and their shields up.
pub(crate) fn default_states() -> GameStates {
    [
        "weapon is right hand",
        // Halo 3's and ODST's names for it, for the Spartan's skin, for
        // holding one weapon with a plain crosshair, and (ODST) the PDA
        // put away.
        "right hand",
        "spartan",
        "single wielding",
        "normal",
        "PDA inactive",
        "unzoomed",
        "campaign solo",
        // A player's own HUD: shields up, motion tracker on, binoculars
        // down, seen from their own eyes.
        "shield available",
        "motion sensor enabled",
        // The motion tracker's range a player starts with.
        "sensor range 25m",
        "binoculars disabled",
        "first person",
        // Halo 2's: always set, frag grenades picked, one weapon held
        // unzoomed in the primary slot, shields up.
        "default",
        "grenade type is frag",
        "unit is single wielding",
        "unit is unzoomed",
        "shield enabled",
        "primary weapon",
    ]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// The states a collection of `layer` sees: a backpacked weapon's HUD has
/// its weapon on the unit's back, not in its hand.
pub(crate) fn layer_states(layer: Layer, states: &GameStates) -> Cow<'_, GameStates> {
    if layer == Layer::Secondary {
        // The left hand's weapon, as Halo 3 and Halo 2 name it.
        let mut states = states.clone();
        states.remove("right hand");
        states.insert("left hand".to_owned());
        states.remove("primary weapon");
        states.insert("secondary weapon".to_owned());
        return Cow::Owned(states);
    }
    if layer != Layer::Backpacked {
        return Cow::Borrowed(states);
    }
    let mut states = states.clone();
    states.remove("weapon is right hand");
    states.insert("weapon is backpacked".to_owned());
    // Halo 3's and ODST's names.
    states.remove("right hand");
    states.insert("backpack".to_owned());
    // Halo 2's.
    states.remove("primary weapon");
    states.insert("backpack weapon".to_owned());
    Cow::Owned(states)
}

/// `states` with the screen mode's own conditions set, as the game sets
/// them from the split screen.
fn with_mode(states: &GameStates, mode: ScreenMode) -> GameStates {
    let mut states = states.clone();
    states.extend(mode.conditions().iter().map(|name| (*name).to_owned()));
    states
}

/// Whether `tree` holds: every group has a condition that does. An empty
/// tree is `empty`.
fn holds(tree: &StateTree, states: &GameStates, empty: bool) -> bool {
    if tree.iter().all(Vec::is_empty) {
        return empty;
    }
    tree.iter().filter(|group| !group.is_empty()).all(|group| {
        group
            .iter()
            .any(|condition| states.contains(&condition.name) != condition.invert)
    })
}

/// A state that shows every widget whatever its trees say: the Game State
/// card's Show Every Widget. Not a name a tag can hold.
pub(crate) const SHOW_EVERY_WIDGET: &str = "\u{1}show every widget";

/// Whether `base` shows in game: active and not hidden. With
/// [`SHOW_EVERY_WIDGET`], every condition but the screen mode's is taken
/// as the tree wants it: an Active group holds by any other condition, and
/// a Hidden group only by a screen mode's.
pub(crate) fn shows(base: &Base, states: &GameStates) -> bool {
    if states.contains(SHOW_EVERY_WIDGET) {
        let screen = |condition: &super::read::Condition| ScreenMode::named(&condition.name).is_some();
        let met = |condition: &super::read::Condition| states.contains(&condition.name) != condition.invert;
        let active = base.states.active.iter().all(|group| {
            group.is_empty() || group.iter().any(|condition| !screen(condition) || met(condition))
        });
        let hidden = &base.states.hidden;
        let hidden = !hidden.iter().all(Vec::is_empty)
            && hidden.iter().all(|group| {
                group.is_empty() || group.iter().any(|condition| screen(condition) && met(condition))
            });
        return active && !hidden;
    }
    holds(&base.states.active, states, true) && !holds(&base.states.hidden, states, false)
}

/// The conditions `tree` needs and does not have, for saying why a widget
/// is hidden: the first condition of each group that fails.
pub(crate) fn missing(tree: &StateTree, states: &GameStates) -> Vec<String> {
    tree.iter()
        .filter(|group| {
            !group.is_empty()
                && !group
                    .iter()
                    .any(|condition| states.contains(&condition.name) != condition.invert)
        })
        .filter_map(|group| group.first())
        .map(|condition| {
            if condition.invert {
                format!("not {}", condition.name)
            } else {
                condition.name.clone()
            }
        })
        .collect()
}

/// The placement for `mode`: the first that covers it, else the first.
pub(crate) fn placement_for(placements: &[Placement], mode: ScreenMode) -> Option<&Placement> {
    placements
        .iter()
        .find(|placement| placement.modes.covers(mode))
        .or_else(|| placements.first())
}

/// Where an anchor sits in the virtual screen. The motion sensor sits at
/// the curvature's sensor origin, and the crosshair at the centre or
/// lowered (`Curvature::crosshair`); other anchors the game moves at run
/// time (navpoints) sit at the centre, as Foundation shows them.
pub(crate) fn anchor_point(anchor: &str, curvature: &Curvature) -> [f32; 2] {
    let [width, height] = curvature.virtual_size;
    // Halo 2's and CE's edge anchors sit in from the edges.
    let [across, down] = curvature.anchor_inset;
    let (left, top, right, bottom) = (across, down, width - across, height - down);
    match anchor {
        "motion sensor" => curvature.sensor_origin,
        "crosshair" | "lock-on target" => [width * 0.5 + curvature.crosshair[0], height * 0.5 + curvature.crosshair[1]],
        "parent" => [0.0, 0.0],
        // Halo 2's: the weapon HUD's grenades at the top left, health and
        // shield (the weapon panel) at the top right.
        "top left" | "weapon hud" => [left, top],
        "top center" => [width * 0.5, top],
        "top right" | "health and shield" => [right, top],
        "left center" => [left, height * 0.5],
        "right center" => [right, height * 0.5],
        "bottom left" => [left, bottom],
        "bottom center" => [width * 0.5, bottom],
        "bottom right" | "scoreboard" => [right, bottom],
        // Halo 3's grenades, one after another from the top left.
        "gren. human" => [0.0, 0.0],
        "gren. plasma" => [curvature.grenade_spacing, 0.0],
        "gren. brute" => [curvature.grenade_spacing * 2.0, 0.0],
        "gren. fire" => [curvature.grenade_spacing * 3.0, 0.0],
        "d-damge" => anchor_point("crosshair", curvature),
        // The backpack weapon and equipment on the left, the globals'
        // `backpack_equipment v.offset` below the top (ODST's 560, low on
        // the screen; Halo 3's and Reach's 0); Reach's one grenade anchor
        // at the top left.
        "backpack weapon" | "equipment" => [left, top + curvature.spacing.map_or(0.0, |spacing| spacing.backpack)],
        "grenade" => [left, top],
        // ODST's center2 is its pda message's point; Halo 3's the centre.
        "pda message" | "center2" if curvature.pda.is_some() => curvature.pda.map_or([0.0; 2], |[x, y]| [width * x, height * y]),
        "state msg fireteam" => curvature.fireteam.map_or([width * 0.5, height * 0.5], |[x, y]| [width * x, height * y]),
        _ => match gen3_anchor_share(anchor, curvature) {
            Some([x, y]) => [width * x, height * y],
            None => [width * 0.5, height * 0.5],
        },
    }
}

/// Where Halo 3's, ODST's and Reach's message, territory, scoreboard and
/// metagame anchors sit, as shares of the virtual screen, measured in Tag
/// Test with anchor markers (17 and 18 Dec 2026). How far down the
/// messages sit comes from the globals' curvature info, which every game's
/// shots matched (Halo 3's bottom primary a whole screen above the top,
/// found with a ring target); messaging sits `message anchor h. offset`
/// across, the side state messages on the edges. The scoreboard and
/// metagame anchors hang from the bottom-right corner, the metagame
/// players running down past it, except ODST's metagame (Firefight's
/// score), which hangs from the top-right corner.
fn gen3_anchor_share(anchor: &str, curvature: &Curvature) -> Option<[f32; 2]> {
    let height = curvature.virtual_size[1];
    let odst = curvature.pda.is_some();
    // The globals' spacings (Halo 3's, ODST's, Reach's), else Halo 3's.
    let (scoreboard, [bar, player]) = curvature.spacing.map_or((26.0, [35.0, 26.0]), |spacing| (spacing.scoreboard, spacing.metagame));
    let [state, bottom_state, bottom_primary, messaging] = curvature.message_downs.unwrap_or([0.15, 0.07, -1.0, 0.72]);
    let across = curvature.message_across.unwrap_or(0.0);
    // So many virtual pixels below the bottom-right corner (above, if negative).
    let corner = |below: f32| [1.0, 1.0 + below / height];
    Some(match anchor {
        // Reach's (the game with fireteams) at the top left.
        "top center savedfilm" if curvature.fireteam.is_some() => [0.0, 0.0],
        "top center savedfilm" => [0.5, 0.06],
        "msg bottom state" => [0.5, bottom_state],
        "msg bottom prim" => [0.5, bottom_primary],
        "state msg left" => [0.0, state],
        "state msg right" => [1.0, state],
        "messaging" | "territory 1" | "territory 2" | "territory 3" | "territory 4" | "territory 5" => [across, messaging],
        "s.b. friendly" | "s.b. friendly score offset" => corner(0.0),
        // The enemy's score `scoreboard spacing size` above the friendly.
        "s.b. enemy" | "s.b. enemy score offset" => corner(-scoreboard),
        // The metagame players `metagame s.b. other height` apart: ODST's
        // down from the top-right corner, its bar on the first player;
        // Halo 3's and Reach's from the bottom-right one, the bar `primary
        // height` above the first.
        "metagame bar" | "metagame p1" if odst => [1.0, 0.0],
        "metagame p2" if odst => [1.0, player / height],
        "metagame p3" if odst => [1.0, player * 2.0 / height],
        "metagame p4" if odst => [1.0, player * 3.0 / height],
        "metagame bar" => corner(-bar),
        "metagame p1" => corner(0.0),
        "metagame p2" => corner(player),
        "metagame p3" => corner(player * 2.0),
        "metagame p4" => corner(player * 3.0),
        _ => return None,
    })
}

/// The point a widget group hangs its widgets from in `mode`, when it has
/// a placement of its own: its anchor moved by its offset (on the tilted
/// 3D motion sensor, squashed as its widgets are).
pub(crate) fn group_point(collection: &super::read::Collection, mode: ScreenMode, curvature: &Curvature) -> Option<[f32; 2]> {
    let placement = placement_for(&collection.base.placements, mode)?;
    let [x, y] = anchor_point(&placement.anchor, curvature);
    let (x, mut y) = (x + placement.offset[0], y + placement.offset[1]);
    if let Some([origin, squash]) = tilt_of(&placement.anchor, curvature) {
        y = origin + (y - origin) * squash;
    }
    Some([x, y])
}

/// The tilt an anchor lays its widgets on, as the height it squashes
/// toward and how much: the 3D motion sensor's, and ODST's directional
/// damage (half height about the crosshair, so hits from behind show
/// largest; measured in Tag Test, no globals field).
pub(crate) fn tilt_of(anchor: &str, curvature: &Curvature) -> Option<[f32; 2]> {
    match anchor {
        "motion sensor" => Some([curvature.sensor_origin[1], curvature.sensor_squash]),
        "d-damge" if curvature.pda.is_some() => Some([anchor_point("crosshair", curvature)[1], 0.5]),
        _ => None,
    }
}

/// The anchors a widget or group can be dropped on in the preview's Edit
/// mode: the screen's corners, edges and centre, the crosshair and the
/// motion sensor, as `chud_anchor_type_enum` names them.
pub(crate) const SNAP_ANCHORS: [&str; 9] = [
    "top left",
    "top center",
    "top right",
    "center",
    "bottom left",
    "bottom center",
    "bottom right",
    "crosshair",
    "motion sensor",
];

/// The anchors a widget can be dropped on in `game`: its
/// `chud_anchor_type_enum`'s, of those the preview places. Only Reach's
/// has the motion sensor.
pub(crate) fn snap_anchors(game: Option<crate::core::game::GameId>) -> &'static [&'static str] {
    if game == Some(crate::core::game::GameId::HaloReach) { &SNAP_ANCHORS } else { &SNAP_ANCHORS[..8] }
}

pub(crate) fn scale_of(placement: &Placement) -> [f32; 2] {
    placement.scale.map(|axis| if axis == 0.0 { 1.0 } else { axis })
}

/// Where a widget's sprite lands on the virtual screen: its point (u, v),
/// 0 to 1 across the sprite from its top-left, goes to
/// `(x·(u, v, 1), y·(u, v, 1))`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Affine {
    pub(crate) x: [f32; 3],
    pub(crate) y: [f32; 3],
}

impl Affine {
    /// Turned over in place across (`flip[0]`) and down: the sprite's point
    /// (u, v) drawn where (1 - u, v) was.
    pub(crate) fn flipped(mut self, flip: [bool; 2]) -> Self {
        for (axis, flipped) in flip.into_iter().enumerate() {
            if flipped {
                self.x[2] += self.x[axis];
                self.x[axis] = -self.x[axis];
                self.y[2] += self.y[axis];
                self.y[axis] = -self.y[axis];
            }
        }
        self
    }

    pub(crate) fn apply(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        [
            self.x[0] * u + self.x[1] * v + self.x[2],
            self.y[0] * u + self.y[1] * v + self.y[2],
        ]
    }

    /// Squashed down the screen by `squash` toward the line `y` (the 3D
    /// motion sensor's tilt).
    /// The point that lands on `point`, when the sprite has any size.
    pub(crate) fn invert(&self, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
        let [a, b, c] = self.x;
        let [d, e, f] = self.y;
        let determinant = a * e - b * d;
        if determinant.abs() < 1e-9 {
            return None;
        }
        let (x, y) = (x - c, y - f);
        Some([(e * x - b * y) / determinant, (a * y - d * x) / determinant])
    }

    fn squashed_toward(self, y: f32, squash: f32) -> Self {
        Self {
            y: [self.y[0] * squash, self.y[1] * squash, y + (self.y[2] - y) * squash],
            ..self
        }
    }

    /// Top-left, top-right, bottom-right and bottom-left.
    pub(crate) fn corners(&self) -> [[f32; 2]; 4] {
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|corner| self.apply(corner))
    }
}

/// What a widget's animation does to it at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pose {
    pub(crate) offset: [f32; 2],
    /// Clockwise on screen, in radians.
    pub(crate) rotation: f32,
    pub(crate) scale: [f32; 2],
    pub(crate) alpha: f32,
    /// The part of the sprite it shows, where its animation picks one (see
    /// [`super::read::Animation::texture`]).
    pub(crate) texture: Option<[f32; 4]>,
}

impl Pose {
    pub(crate) const REST: Self =
        Self { offset: [0.0, 0.0], rotation: 0.0, scale: [1.0, 1.0], alpha: 1.0, texture: None };
}

/// How widgets move: by their active animations at the game values
/// (`animate`, else unanimated, as Foundation lays them out), and with the
/// HUD booting up `boot` milliseconds ago, or booted (`None`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Motion {
    pub(crate) animate: bool,
    pub(crate) boot: Option<f32>,
    /// Milliseconds since the HUD booted or its game states last changed:
    /// how far `time` animations have played. Infinite once settled, which
    /// holds play-once animations at their end and loops at their start.
    pub(crate) clock: f32,
}

impl Motion {
    /// Still, as Foundation lays a HUD out.
    #[cfg(test)]
    pub(crate) const STILL: Self = Self { animate: false, boot: None, clock: f32::INFINITY };
}

/// Where a `time` animation `length` milliseconds long stands `clock`
/// milliseconds in, by how it repeats.
fn time_along(clock: f32, length: f32, repeat: super::read::Repeat) -> f32 {
    use super::read::Repeat;
    if repeat == Repeat::Once || length <= 0.0 {
        return clock;
    }
    if !clock.is_finite() {
        return 0.0;
    }
    match repeat {
        Repeat::Seesaw => {
            let along = clock % (2.0 * length);
            if along > length { 2.0 * length - along } else { along }
        }
        _ => clock % length,
    }
}

/// Whether `animation` still moves at `clock`: a `time` animation that
/// loops, or plays once and hasn't finished.
pub(crate) fn still_moving(animation: &Animation, clock: f32) -> bool {
    animation.input == "time"
        && clock.is_finite()
        && (animation.repeat != super::read::Repeat::Once || clock < duration(animation))
}

/// How long `hud` takes to boot up, in milliseconds: its longest boot
/// animation.
pub(crate) fn boot_length(hud: &HudDefinition) -> f32 {
    hud.collections
        .iter()
        .flat_map(|collection| &collection.widgets)
        .filter_map(|widget| widget.base.boot_animation.as_ref())
        .map(duration)
        .fold(0.0, f32::max)
}

/// The game values the preview is set to, by external input name, and
/// those the HUD's weapon rests at (its bloom); any neither sets read as
/// [`default_external`] has them.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Values(
    pub(crate) std::collections::BTreeMap<String, f32>,
    pub(crate) std::collections::BTreeMap<String, f32>,
);

impl Values {
    pub(crate) fn get(&self, name: &str) -> f32 {
        self.0.get(name).or_else(|| self.1.get(name)).copied().unwrap_or_else(|| default_external(name))
    }

    /// A widget's external inputs A and B.
    pub(crate) fn of(&self, base: &super::read::Base) -> [f32; 2] {
        base.external_inputs.each_ref().map(|name| self.get(name))
    }
}

/// Whether an input is a count of things rather than a share from 0 to 1:
/// a grenade count, which reads as the number of grenades.
pub(crate) fn is_count(name: &str) -> bool {
    // Halo 2's grenade counts and rounds.
    name.ends_with("grenade count") || name.ends_with("gren cnt") || is_rounds(name)
}

/// Whether an input is Halo 2's count of rounds, loaded or carried.
pub(crate) fn is_rounds(name: &str) -> bool {
    // Halo 2's, then Halo CE's.
    matches!(
        name,
        "WEAPON clip ammo" | "WEAPON total_ammo" | "weapon loaded ammo" | "weapon total ammo" | "weapon magazines"
    )
}

/// The most a count's slider reaches.
pub(crate) fn most_of(name: &str) -> f32 {
    if is_rounds(name) { 999.0 } else { MOST_GRENADES }
}

/// The most grenades a count's slider reaches.
pub(crate) const MOST_GRENADES: f32 = 4.0;

/// Halo 2's game value for playing as an Elite: the Dervish's (and
/// multiplayer Elites') colours and plates.
pub(crate) const ELITE: &str = "hud_elite";

/// What a game value reads when the preview has no game to ask: nothing
/// targeted, no bloom, damage, heat or charge; ammo, health, shields and
/// energy full.
pub(crate) fn default_external(name: &str) -> f32 {
    // A full magazine and its spares, until the weapon says.
    match name {
        "WEAPON clip ammo" | "weapon loaded ammo" => return 36.0,
        "WEAPON total_ammo" | "weapon total ammo" => return 108.0,
        "weapon magazines" => return 3.0,
        _ => {}
    }
    // A player starts with two of each grenade.
    if is_count(name) {
        return 2.0;
    }
    let at_rest = AT_REST.contains(&name) || name.ends_with("grenade pickup") || name == "<grenade> pickup";
    if at_rest { 0.0 } else { 1.0 }
}

/// The game values that read nothing at rest, as the games' input lists
/// name them.
pub(crate) const AT_REST: &[&str] = &[
    // Reach's, Halo 3's and ODST's `chud_render_external_input_enum`.
    "zero",
    "impulse value",
    "health recent damage",
    "unshielded recent damage",
    "shield recent damage",
    "shield recent damage 2",
    "shield recent damage 3",
    "shield recent damage 4",
    "vehicle boost recharge",
    "camera yaw",
    "camera pitch",
    "camera roll",
    "game heat",
    "out of bounds timer",
    "autoaim",
    "weapon heat",
    "weapon heat percentage",
    "weapon charge",
    "weapon reload percentage",
    "weapon pickup",
    "weapon ammo pickup",
    "weapon autoaim scale",
    "weapon autoaim target",
    "weapon autoaim target distance",
    "weapon barrel error scale",
    "weapon barrel pinned error scale",
    "locking amount",
    "airstrike distance to target",
    "airstrike warmup time",
    "airstrike launches left",
    "airstrike launch state",
    "flava tgt. distance",
    "flava tgt. elevation",
    "<player> distance",
    "<scripted object> recent body damage",
    "<scripted object> recent shield damage",
    "<scripted object> distance",
    "<scripted object> elevation",
    "user placed waypoint distance",
    // As ODST spells it.
    "beacno waypoint distance",
    "survival mode bonus round timer",
    "s.f. buffered theta",
    "s.f. curr. pos. theta",
    "s.f. record start theta",
    // Halo 2's widget inputs: the time since a shield was depleted or a
    // weapon overheated among them.
    "UNIT autoaimed",
    "UNIT time on dpl shld",
    "WEAPON heat",
    "WEAPON overheated",
    "WEAPON time on overheat",
    "WEAPON locking fraction",
    // What its HUD shaders ask for by name: playing as an Elite, an
    // emblem's pieces, a waypoint's turn and how far off screen it is.
    ELITE,
    "emblem_toggle_foreground",
    "hud_wp_theta",
    "hud_wp_os_amt",
];

/// The value of `track` at `time`, straight between keyframes and held
/// past either end; `rest` where it has none.
fn sample<T: Copy>(track: &Track<T>, time: f32, rest: T, mix: impl Fn(T, T, f32) -> T) -> T {
    let Some(first) = track.first() else {
        return rest;
    };
    if time <= first.0 {
        return first.1;
    }
    for pair in track.windows(2) {
        let ((start, from), (end, to)) = (pair[0], pair[1]);
        if time <= end {
            let span = end - start;
            return if span > 0.0 { mix(from, to, (time - start) / span) } else { to };
        }
    }
    track.last().map_or(rest, |last| last.1)
}

/// When the last keyframe of a track that changes falls, or `None` when
/// the track holds one value throughout.
fn changes_until<T: PartialEq>(track: &Track<T>) -> Option<f32> {
    let changes = track.windows(2).any(|pair| pair[0].1 != pair[1].1);
    changes.then(|| track.last().map(|last| last.0)).flatten()
}

/// How long `animation` takes to play through: to the last keyframe of
/// any track that changes. A track held at one value (a crosshair piece's
/// turn) does not stretch it.
fn duration(animation: &Animation) -> f32 {
    [
        changes_until(&animation.position),
        changes_until(&animation.rotation),
        changes_until(&animation.scale),
        changes_until(&animation.alpha),
        changes_until(&animation.texture),
    ]
    .into_iter()
    .flatten()
    .fold(0.0, f32::max)
}

/// `animation` posed for its input: an external input's value, 0 to 1,
/// read as that share of the way through it (a crosshair's bloom from its
/// first keyframes to its last); time and zero at the start.
#[cfg(test)]
pub(crate) fn pose(animation: Option<&Animation>, externals: [f32; 2]) -> Pose {
    pose_at(animation, externals, None, f32::INFINITY)
}

/// [`pose`], or at `at` milliseconds into the animation when given (a boot
/// animation playing).
fn pose_at(animation: Option<&Animation>, externals: [f32; 2], at: Option<f32>, clock: f32) -> Pose {
    let Some(animation) = animation else {
        return Pose::REST;
    };
    let input = match animation.input.as_str() {
        "extern 1" => externals[0],
        "extern 2" => externals[1],
        super::read::BOOTED => 1.0,
        _ => 0.0,
    };
    // A boot animation stands at its last keyframes, even where they all
    // share time 0 (the grenades' flash: hidden, hidden, then shown).
    let time = if let Some(at) = at {
        at
    } else if animation.input == super::read::BOOTED {
        f32::INFINITY
    } else if animation.input == "time" {
        time_along(clock, duration(animation), animation.repeat)
    } else {
        input.clamp(0.0, 1.0) * duration(animation)
    };
    let lerp = |from: f32, to: f32, t: f32| from + (to - from) * t;
    let lerp2 = |from: [f32; 2], to: [f32; 2], t: f32| [lerp(from[0], to[0], t), lerp(from[1], to[1], t)];
    Pose {
        offset: sample(&animation.position, time, [0.0, 0.0], lerp2),
        rotation: sample(&animation.rotation, time, 0.0, lerp),
        scale: sample(&animation.scale, time, [1.0, 1.0], lerp2),
        alpha: sample(&animation.alpha, time, 1.0, lerp),
        texture: (!animation.texture.is_empty()).then(|| {
            let lerp4 = |from: [f32; 4], to: [f32; 4], t: f32| std::array::from_fn(|index| lerp(from[index], to[index], t));
            sample(&animation.texture, time, [1.0, 1.0, 0.0, 0.0], lerp4)
        }),
    }
}

/// A widget's size on the virtual screen, and the span its origin
/// measures across: the same for a whole bitmap, less the sheet's padding
/// for a sprite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Extent {
    pub(crate) size: [f32; 2],
    pub(crate) reach: [f32; 2],
}

/// Where a widget of `size` lands: hung from its anchor by its origin,
/// scaled, turned about its origin and moved by `pose`. A mirrored copy is
/// the widget reflected about the point it hangs from (its anchor moved by
/// its offsets): its size, turn and animation's slide mirror, its offsets
/// don't.
pub(crate) fn widget_transform(
    collection: Option<&Placement>,
    widget: Option<&Placement>,
    Extent { size, reach }: Extent,
    mirror: [bool; 2],
    curvature: &Curvature,
    pose: &Pose,
    slide_keeps_scale: bool,
) -> Affine {
    // The anchor, and the widget's whole offset from it: its collection's
    // and its own. A mirror reflects the widget about where that puts it,
    // measured in game: the binoculars' frame, one quarter hung 139 above
    // the crosshair, closes round that point, and the warning flashes and
    // the plasma launcher's scope masks form whole shapes where they sit.
    let mut parent = [0.0, 0.0];
    let mut anchor = "parent";
    let mut offset = [0.0, 0.0];
    let mut scale = [1.0, 1.0];
    let mut pivot = [size[0] * 0.5, size[1] * 0.5];
    if let Some(collection) = collection {
        anchor = &collection.anchor;
        parent = anchor_point(&collection.anchor, curvature);
        offset = collection.offset;
        scale = scale_of(collection);
    }
    if let Some(widget) = widget {
        if widget.anchor != "parent" {
            anchor = &widget.anchor;
            parent = anchor_point(&widget.anchor, curvature);
            offset = [0.0, 0.0];
            scale = [1.0, 1.0];
        }
        for axis in 0..2 {
            offset[axis] += widget.offset[axis] * scale[axis];
            scale[axis] *= scale_of(widget)[axis];
            pivot[axis] = 0.5 * size[axis] + widget.origin[axis] * 0.5 * reach[axis];
        }
    }
    let mut position = [0.0, 0.0];
    for axis in 0..2 {
        // An animation's slide is divided by the widget's whole scale, its
        // animation's too (a half-sized widget slides twice as far), unless
        // the animation is flagged "do not adjust position for scale":
        // measured in game, and the boot-up's wipes, a quarter height at
        // the end, slide off the screen.
        scale[axis] *= pose.scale[axis];
        let slide = if slide_keeps_scale || scale[axis] == 0.0 { 1.0 } else { scale[axis].abs() };
        let sign = if mirror[axis] { -1.0 } else { 1.0 };
        scale[axis] *= sign;
        position[axis] = parent[axis] + offset[axis] + sign * pose.offset[axis] / slide;
    }
    // A reflection on one axis turns the other way.
    let rotation = if mirror[0] != mirror[1] { -pose.rotation } else { pose.rotation };
    let (sin, cos) = rotation.sin_cos();
    let span = [scale[0] * size[0], scale[1] * size[1]];
    let pivot: [f32; 2] = std::array::from_fn(|axis| scale[axis] * pivot[axis]);
    let placed = Affine {
        x: [cos * span[0], -sin * span[1], position[0] - (cos * pivot[0] - sin * pivot[1])],
        y: [sin * span[0], cos * span[1], position[1] - (sin * pivot[0] + cos * pivot[1])],
    };
    match tilt_of(anchor, curvature) {
        Some([origin, squash]) => placed.squashed_toward(origin, squash),
        None => placed,
    }
}

/// One quad to draw: which widget, its corners in the virtual screen, and
/// its draw order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LaidOut {
    pub(crate) collection: usize,
    pub(crate) widget: usize,
    pub(crate) transform: Affine,
    /// Its origin, the point it hangs and turns by, on the virtual screen.
    pub(crate) origin: [f32; 2],
    /// How far its origin reaches across its sprite, per axis: the share
    /// of its drawn size an origin of 1 moves its pivot from the middle,
    /// twice over (a sheet's padding left out).
    pub(crate) share: [f32; 2],
    pub(crate) alpha: f32,
    /// The part of its sprite it shows, when its animation picks one.
    pub(crate) texture: Option<[f32; 4]>,
    /// Which edges stretch out past the screen, per axis (low, high side of
    /// the sprite): see [`extended_edges`].
    pub(crate) extend: [[bool; 2]; 2],
    pub(crate) sort_layer: i32,
}

/// The edges an `extend border` bitmap stretches, per axis (its low and
/// high side): all of them, except across an axis it mirrors, where its
/// inner edge meets its reflection and only the edge away from its pivot
/// (`origin`, -1 to 1) stretches. A scope drawn as one quarter, mirrored
/// four ways, stretches only its outer edges.
pub(crate) fn extended_edges(widget: &super::read::Widget, origin: [f32; 2]) -> [[bool; 2]; 2] {
    let WidgetKind::Bitmap { extend_border: true, mirror_horizontal, mirror_vertical, .. } = widget.kind else {
        return [[false; 2]; 2];
    };
    let mirrors = [mirror_horizontal, mirror_vertical];
    std::array::from_fn(|axis| {
        if mirrors[axis] {
            let high = origin[axis] < 0.0;
            [!high, high]
        } else {
            [true, true]
        }
    })
}

/// Every quad the HUD draws in `mode` with `states` and `values`, back to
/// front, each posed by its active animation when `animate` is on, else as
/// Foundation lays it out, unanimated. A
/// widget's size comes from `size_of` (a bitmap's sprite, a text's string),
/// and a mirrored bitmap draws once more for each way it mirrors.
pub(crate) fn lay_out(
    hud: &HudDefinition,
    mode: ScreenMode,
    curvature: &Curvature,
    states: &GameStates,
    values: &Values,
    motion: Motion,
    size_of: &dyn Fn(usize, usize) -> Option<([f32; 2], [f32; 2])>,
) -> Vec<LaidOut> {
    let states = &with_mode(states, mode);
    let mut quads = Vec::new();
    for (collection_index, collection) in hud.collections.iter().enumerate() {
        let states = &*layer_states(collection.layer, states);
        if !shows(&collection.base, states) {
            continue;
        }
        let collection_placement = placement_for(&collection.base.placements, mode);
        for (widget_index, widget) in collection.widgets.iter().enumerate() {
            if !shows(&widget.base, states) {
                continue;
            }
            let Some((size, reach)) = size_of(collection_index, widget_index) else {
                continue;
            };
            let placement = placement_for(&widget.base.placements, mode);
            let sort_layer = if widget.base.inherit_sort_layer {
                collection.base.sort_layer
            } else {
                widget.base.sort_layer
            };
            if widget.base.fills_screen {
                let [width, height] = curvature.virtual_size;
                let across = height * 4.0 / 3.0;
                let transform = Affine { x: [across, 0.0, 0.5 * (width - across)], y: [0.0, height, 0.0] };
                quads.push(LaidOut {
                    collection: collection_index,
                    widget: widget_index,
                    transform,
                    origin: transform.apply([0.5, 0.5]),
                    share: [1.0, 1.0],
                    alpha: 1.0,
                    texture: None,
                    extend: [[true, true], [false, false]],
                    sort_layer,
                });
                continue;
            }
            let externals = values.of(&widget.base);
            // Booting, a widget plays its boot animation until it ends.
            // Booted, it plays its active one; unanimated, it still rests
            // where booting left it when it has no active one.
            let booting = motion.boot.and_then(|at| {
                let boot = widget.base.boot_animation.as_ref()?;
                (at < duration(boot)).then_some((boot, at))
            });
            // Halo 3's boot-up wipes die once booted.
            if booting.is_none() && (widget.base.die_on_active || collection.base.die_on_active) {
                continue;
            }
            let mut posed = match booting {
                Some((boot, at)) => pose_at(Some(boot), externals, Some(at), motion.clock),
                None => {
                    let animation = widget.base.active_animation.as_ref().filter(|animation| {
                        motion.animate || animation.input == super::read::BOOTED
                    });
                    pose_at(animation, externals, None, motion.clock)
                }
            };
            // Halo 2's effect scales, turns and moves it by its functions.
            if let Some(effect) = &widget.base.h2_effect {
                effect.apply(&mut posed, values, motion.clock);
            }
            let mirrors: &[[bool; 2]] = match &widget.kind {
                WidgetKind::Bitmap { mirror_horizontal: true, mirror_vertical: true, .. } => {
                    &[[false, false], [true, false], [false, true], [true, true]]
                }
                WidgetKind::Bitmap { mirror_horizontal: true, .. } => &[[false, false], [true, false]],
                WidgetKind::Bitmap { mirror_vertical: true, .. } => &[[false, false], [false, true]],
                _ => &[[false, false]],
            };
            // On an axis it mirrors, a sprite cut from a sheet is drawn
            // squeezed into its size less the sheet's padding, so its copies
            // meet where its ink does: measured against in-game screenshots
            // of the assault rifle's ring, the DMR scope's ruler, the motion
            // tracker and the plasma launcher's spikes. Unmirrored sprites
            // draw at their whole size (the magnum's dashes, thinner than the
            // padding, still show).
            let size: [f32; 2] = std::array::from_fn(|axis| {
                if mirrors.iter().any(|mirror| mirror[axis]) { reach[axis] } else { size[axis] }
            });
            // The origin as a share of the sprite, where `widget_transform`
            // hangs it.
            let origin = placement.map_or([0.0; 2], |placement| placement.origin);
            let pivot: [f32; 2] = std::array::from_fn(|axis| {
                if size[axis] > 0.0 { 0.5 + origin[axis] * 0.5 * reach[axis] / size[axis] } else { 0.5 }
            });
            let flip = match widget.kind {
                WidgetKind::Bitmap { flip, .. } => flip,
                WidgetKind::Text { .. } => [false, false],
            };
            // Halo 2 mirrors about its sprite's right and bottom edges, not
            // its registration point (seen in game: H2R's binocular mask, a
            // whole half registered 36% down, shows once rather than
            // folding over itself, its top stretched out black). The widget
            // stays put: its origin moves to those edges and its offset
            // with it.
            let edged = placement.filter(|_| mirrors.len() > 1 && widget.base.h2_shader.is_some()).map(|placement| {
                let mut edged = placement.clone();
                let scale = scale_of(&edged);
                for axis in 0..2 {
                    if mirrors.iter().any(|mirror| mirror[axis]) {
                        edged.offset[axis] += scale[axis] * posed.scale[axis] * (1.0 - edged.origin[axis]) * 0.5 * reach[axis];
                        edged.origin[axis] = 1.0;
                    }
                }
                edged
            });
            let placement_mirrored = edged.as_ref().or(placement);
            for mirror in mirrors {
                let transform = widget_transform(
                    collection_placement,
                    placement_mirrored,
                    Extent { size, reach },
                    *mirror,
                    curvature,
                    &posed,
                    // Halo 2's effect offset is in plain units.
                    widget.base.h2_effect.is_some()
                        || widget.base.active_animation.as_ref().is_some_and(|animation| animation.slide_keeps_scale),
                );
                let transform = transform.flipped(flip);
                let pivot = std::array::from_fn(|axis| if flip[axis] { 1.0 - pivot[axis] } else { pivot[axis] });
                quads.push(LaidOut {
                    collection: collection_index,
                    widget: widget_index,
                    transform,
                    origin: transform.apply(pivot),
                    share: std::array::from_fn(|axis| if size[axis] > 0.0 { reach[axis] / size[axis] } else { 1.0 }),
                    alpha: posed.alpha,
                    texture: posed.texture,
                    extend: extended_edges(widget, placement_mirrored.map_or([0.0; 2], |placement| placement.origin)),
                    sort_layer,
                });
            }
        }
    }
    // Stable: equal layers keep the tag's order.
    quads.sort_by_key(|quad| quad.sort_layer);
    quads
}

/// Shrinks `rect` (left, top, width, height) by `ding`'s share of it, half
/// from each side.
fn ding(rect: [f32; 4], ding: [f32; 2]) -> [f32; 4] {
    let [x, y, width, height] = rect;
    let (cut_x, cut_y) = (0.5 * ding[0] * width, 0.5 * ding[1] * height);
    [x + cut_x, y + cut_y, width - 2.0 * cut_x, height - 2.0 * cut_y]
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let left = a[0].max(b[0]);
    let top = a[1].max(b[1]);
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    [left, top, (right - left).max(0.0), (bottom - top).max(0.0)]
}

/// The part of a player's window of `window` pixels the virtual screen is
/// stretched over: left, top, width, height. The whole screen's title-safe
/// area (10%) cut to the window, dinged by the curvature, and kept inside
/// the whole screen's global safe frame. In split screen the window is the
/// first player's, the top (or top left) of a screen `split` times its
/// size, so its edges at the screen's middle keep no title-safe margin.
pub(crate) fn safe_area(window: [f32; 2], curvature: &Curvature) -> [f32; 4] {
    let [across, down] = curvature.split;
    let screen = [0.0, 0.0, window[0] * across, window[1] * down];
    let own = [0.0, 0.0, window[0], window[1]];
    let title_safe = curvature.title_safe;
    let mut area = ding(intersect(ding(screen, [title_safe, title_safe]), own), curvature.ding);
    let [horizontal, vertical] = curvature.safe_frame;
    if horizontal != 0.0 && vertical != 0.0 {
        area = intersect(area, ding(screen, [1.0 - horizontal, 1.0 - vertical]));
    }
    area
}

/// The shaders' `chud_basis_*`: the coefficients of the quadratic surface
/// through the curvature's nine points, for the monomials x²y², x²y, x²,
/// xy², xy, x, y², y and 1, in that order. A flat curvature gives x and y.
pub(crate) fn curvature_basis(points: &[[f32; 2]; 9]) -> [[f32; 2]; 9] {
    // Each grid coordinate's Lagrange weight as [t², t, 1] coefficients.
    const WEIGHTS: [[f32; 3]; 3] = [[0.5, -0.5, 0.0], [-1.0, 0.0, 1.0], [0.5, 0.5, 0.0]];
    let mut basis = [[0.0; 2]; 9];
    for (index, point) in points.iter().enumerate() {
        let (u, v) = (index / 3, index % 3);
        for x_power in 0..3 {
            for y_power in 0..3 {
                let weight = WEIGHTS[u][x_power] * WEIGHTS[v][y_power];
                let slot = &mut basis[x_power * 3 + y_power];
                slot[0] += weight * point[0];
                slot[1] += weight * point[1];
            }
        }
    }
    basis
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::hud::read::Condition;

    fn condition(name: &str, invert: bool) -> Condition {
        Condition { name: name.to_owned(), invert }
    }

    #[test]
    fn a_tree_needs_every_group_and_any_condition_of_each() {
        let tree = vec![
            vec![condition("zoomed", false), condition("dual wielding", false)],
            vec![condition("campaign solo", true)],
        ];
        let states = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<GameStates>();
        assert!(holds(&tree, &states(&["zoomed"]), false));
        assert!(holds(&tree, &states(&["dual wielding"]), false));
        assert!(!holds(&tree, &states(&["zoomed", "campaign solo"]), false));
        assert!(!holds(&tree, &states(&[]), false));
        assert!(holds(&Vec::new(), &states(&[]), true));
        assert_eq!(missing(&tree, &states(&["campaign solo"])), ["zoomed", "not campaign solo"]);
    }

    /// The flat curvature's basis is the identity: x for x and y for y.
    #[test]
    fn a_flat_curvature_bends_nothing() {
        let basis = curvature_basis(&Curvature::flat().points);
        for (slot, value) in basis.iter().enumerate() {
            let expected = match slot {
                5 => [1.0, 0.0],
                7 => [0.0, 1.0],
                _ => [0.0, 0.0],
            };
            assert!((value[0] - expected[0]).abs() < 1e-6 && (value[1] - expected[1]).abs() < 1e-6, "{slot}: {value:?}");
        }
    }

    /// The surface passes through each of the nine points.
    #[test]
    fn the_bend_passes_through_its_points() {
        let mut points = Curvature::flat().points;
        points[1] = [-0.98, 0.0];
        points[3] = [0.0, -0.92];
        let basis = curvature_basis(&points);
        for (index, point) in points.iter().enumerate() {
            let (x, y) = ((index / 3) as f32 - 1.0, (index % 3) as f32 - 1.0);
            let monomials = [x * x * y * y, x * x * y, x * x, x * y * y, x * y, x, y * y, y, 1.0];
            let at = monomials.iter().zip(basis).fold([0.0, 0.0], |sum, (m, b)| [sum[0] + m * b[0], sum[1] + m * b[1]]);
            assert!((at[0] - point[0]).abs() < 1e-5 && (at[1] - point[1]).abs() < 1e-5, "{index}: {at:?} {point:?}");
        }
    }

    fn placement(anchor: &str, origin: [f32; 2], offset: [f32; 2]) -> Placement {
        Placement {
            modes: super::super::read::ScreenModes::NONE,
            anchor: anchor.to_owned(),
            origin,
            offset,
            scale: [0.0, 0.0],
            index: 0,
            templated: false,
            write: None,
        }
    }

    /// The sprite's top-left and bottom-right corners.
    fn span(transform: Affine) -> [f32; 4] {
        let ([left, top], [right, bottom]) = (transform.apply([0.0, 0.0]), transform.apply([1.0, 1.0]));
        [left, top, right, bottom].map(|value| (value * 1000.0).round() / 1000.0)
    }

    /// A widget with its own corner anchor ignores its collection's, and
    /// its origin is its pivot: (1, 1) puts a square sprite's bottom-right
    /// corner on the anchor, and mirroring swings it to the other side. An
    /// origin on a flat sprite's edge is its edge, as the shield frame's
    /// is; one past it reaches only in proportion to the sprite's shape.
    #[test]
    fn a_widget_hangs_from_its_anchor_by_its_origin() {
        let curvature = Curvature::flat();
        let collection = placement("top right", [0.0, 0.0], [12.0, 31.0]);
        let widget = placement("center", [1.0, 1.0], [0.0, 0.0]);
        let at = |widget: &Placement, mirror| {
            span(widget_transform(Some(&collection), Some(widget), Extent { size: [20.0, 20.0], reach: [20.0, 20.0] }, mirror, &curvature, &Pose::REST, false))
        };
        assert_eq!(at(&widget, [false, false]), [620.0, 340.0, 640.0, 360.0]);
        assert_eq!(at(&widget, [true, false]), [660.0, 340.0, 640.0, 360.0]);
        let parented = placement("parent", [-1.0, -1.0], [5.0, 0.0]);
        assert_eq!(at(&parented, [false, false]), [1297.0, 31.0, 1317.0, 51.0]);
        // Its mirrored copy reflects about where its offsets hang it, not
        // about the anchor.
        assert_eq!(at(&parented, [true, false]), [1297.0, 31.0, 1277.0, 51.0]);
        // An origin of 2 hangs it a whole height further: past the edge,
        // the fraction carries on, as test widgets in game show.
        let past = placement("center", [1.0, 2.0], [0.0, 0.0]);
        let below = widget_transform(Some(&collection), Some(&past), Extent { size: [20.0, 10.0], reach: [20.0, 10.0] }, [false, false], &curvature, &Pose::REST, false);
        assert_eq!(span(below), [620.0, 345.0, 640.0, 355.0]);
    }

    /// What hangs from the 3D motion sensor lies on it, tilted: squashed
    /// toward the sensor's origin down the screen, its offset too, as test
    /// grids in game show. Its group's anchor counts when it has none of
    /// its own; anything else hangs flat.
    #[test]
    fn the_3d_motion_sensor_tilts_what_hangs_from_it() {
        let curvature = Curvature { sensor_origin: [100.0, 600.0], sensor_squash: 0.5, ..Curvature::flat() };
        let at = |collection: &Placement, widget: &Placement| {
            span(widget_transform(Some(collection), Some(widget), Extent { size: [20.0, 20.0], reach: [20.0, 20.0] }, [false, false], &curvature, &Pose::REST, false))
        };
        let sensor = placement("motion sensor", [0.0, 0.0], [0.0, 0.0]);
        let above = placement("parent", [0.0, 0.0], [0.0, -100.0]);
        assert_eq!(at(&sensor, &above), [90.0, 545.0, 110.0, 555.0]);
        let own = placement("motion sensor", [0.0, 0.0], [50.0, 0.0]);
        assert_eq!(at(&placement("top left", [0.0, 0.0], [0.0, 0.0]), &own), [140.0, 595.0, 160.0, 605.0]);
        let flat = placement("center", [0.0, 0.0], [0.0, 0.0]);
        assert_eq!(at(&sensor, &flat), [630.0, 350.0, 650.0, 370.0]);
    }

    /// A crosshair piece hung by its right edge left of the centre, turned
    /// half a turn, points back in at the centre: Reach's assault rifle's
    /// left piece.
    #[test]
    fn a_turned_piece_turns_about_its_origin() {
        let widget = placement("crosshair", [1.0, 0.0], [-15.0, 0.0]);
        let turned = Pose { rotation: std::f32::consts::PI, ..Pose::REST };
        let transform = widget_transform(None, Some(&widget), Extent { size: [10.0, 4.0], reach: [10.0, 4.0] }, [false, false], &Curvature::flat(), &turned, false);
        // Its far end (its left edge before the turn) now lies right of its
        // origin, between it and the centre.
        assert_eq!(span(transform), [635.0, 362.0, 625.0, 358.0]);
    }

    /// Measured in game with test widgets: an origin past the sprite's
    /// edge reaches as far as its fraction says, at any scale, across the
    /// sprite less its sheet padding; a slide is divided by the widget's
    /// scale unless its animation says not to.
    #[test]
    fn origins_and_slides_follow_the_game() {
        let mut widget = placement("crosshair", [8.0, 0.0], [0.0, 0.0]);
        widget.scale = [0.5, 0.5];
        let still = widget_transform(None, Some(&widget), Extent { size: [64.0, 32.0], reach: [64.0, 32.0] }, [false, false], &Curvature::flat(), &Pose::REST, false);
        // Its centre sits origin x half its size x scale left of the point.
        assert_eq!(span(still), [640.0 - 128.0 - 16.0, 352.0, 640.0 - 128.0 + 16.0, 368.0]);
        // A sprite with 4 of padding a side reaches across 56 of its 64.
        let padded = widget_transform(None, Some(&widget), Extent { size: [64.0, 32.0], reach: [56.0, 24.0] }, [false, false], &Curvature::flat(), &Pose::REST, false);
        assert_eq!(span(padded)[0], 640.0 - 112.0 - 16.0);
        let slid = Pose { offset: [20.0, 0.0], ..Pose::REST };
        widget.origin = [0.0, 0.0];
        let divided = widget_transform(None, Some(&widget), Extent { size: [64.0, 32.0], reach: [64.0, 32.0] }, [false, false], &Curvature::flat(), &slid, false);
        assert_eq!(span(divided)[0], 640.0 + 40.0 - 16.0);
        let kept = widget_transform(None, Some(&widget), Extent { size: [64.0, 32.0], reach: [64.0, 32.0] }, [false, false], &Curvature::flat(), &slid, true);
        assert_eq!(span(kept)[0], 640.0 + 20.0 - 16.0);
    }

    /// A backpacked weapon's HUD sees its weapon on the back, not in hand;
    /// the unit's own and the held weapon's see the states as they are.
    #[test]
    fn a_backpacked_weapon_is_not_in_hand() {
        let states: GameStates = ["weapon is right hand", "unzoomed"].map(str::to_owned).into();
        let backpacked = layer_states(Layer::Backpacked, &states);
        assert!(backpacked.contains("weapon is backpacked") && !backpacked.contains("weapon is right hand"));
        assert!(backpacked.contains("unzoomed"));
        assert_eq!(*layer_states(Layer::Held, &states), states);
    }

    /// Keyframes are met at their times and blended between; an external
    /// input of 0.5 is halfway through the animation.
    #[test]
    fn an_animation_poses_by_its_input() {
        let animation = Animation {
            input: "extern 2".to_owned(),
            position: vec![(0.0, [0.0, 0.0]), (50.0, [-27.0, 0.0])],
            alpha: vec![(0.0, 0.4), (50.0, 1.0)],
            ..Animation::default()
        };
        assert_eq!(pose(Some(&animation), [1.0, 0.0]).alpha, 0.4);
        let halfway = pose(Some(&animation), [0.0, 0.5]);
        assert!((halfway.offset[0] + 13.5).abs() < 1e-4 && (halfway.alpha - 0.7).abs() < 1e-4, "{halfway:?}");
        assert_eq!(pose(Some(&animation), [0.0, 1.0]).offset, [-27.0, 0.0]);
        // A turn held throughout doesn't stretch the bloom's timeline.
        let held = Animation {
            rotation: vec![(0.0, 1.0), (1000.0, 1.0)],
            ..animation
        };
        assert_eq!(pose(Some(&held), [0.0, 1.0]).offset, [-27.0, 0.0]);
        assert_eq!(pose(Some(&held), [0.0, 1.0]).rotation, 1.0);
        // A boot animation is read at its end, the HUD booted.
        let booted = Animation { input: super::super::read::BOOTED.to_owned(), ..held };
        assert_eq!(pose(Some(&booted), [0.0, 0.0]).alpha, 1.0);
        let flash = Animation { alpha: vec![(0.0, 0.0), (0.0, 0.0), (0.0, 1.0)], ..booted };
        // The compass slides a 39% window along its strip as the camera
        // turns: halfway round, the window starts halfway along.
        let compass = Animation {
            input: "extern 1".to_owned(),
            texture: vec![(0.0, [0.39, 0.9, 0.0, 0.0]), (1000.0, [0.39, 0.9, 1.0, 0.0])],
            ..Animation::default()
        };
        assert_eq!(pose(Some(&compass), [0.5, 0.0]).texture, Some([0.39, 0.9, 0.5, 0.0]));
        assert_eq!(pose(None, [0.5, 0.0]).texture, None);
        assert_eq!(pose(Some(&flash), [0.0, 0.0]).alpha, 1.0);
    }

    /// A `time` animation plays from when the HUD's states last changed:
    /// once and held at its end (the DMR's zoom needle swinging to 3.0x),
    /// or round again, or back and forth.
    #[test]
    fn a_time_animation_plays_by_how_it_repeats() {
        use super::super::read::Repeat;
        let needle = Animation {
            input: "time".to_owned(),
            rotation: vec![(0.0, -0.4), (325.0, -0.9)],
            ..Animation::default()
        };
        let at = |animation: &Animation, clock: f32| pose_at(Some(animation), [0.0; 2], None, clock).rotation;
        assert_eq!(at(&needle, 0.0), -0.4);
        assert_eq!(at(&needle, 1000.0), -0.9);
        assert_eq!(at(&needle, f32::INFINITY), -0.9);
        assert!(still_moving(&needle, 100.0) && !still_moving(&needle, 400.0));
        let looped = Animation { repeat: Repeat::Loop, ..needle.clone() };
        assert_eq!(at(&looped, 325.0), -0.4);
        assert_eq!(at(&looped, f32::INFINITY), -0.4);
        assert!(still_moving(&looped, 4000.0));
        let seesaw = Animation { repeat: Repeat::Seesaw, ..needle };
        assert!((at(&seesaw, 650.0) + 0.4).abs() < 1e-5);
        assert!((at(&seesaw, 325.0) + 0.9).abs() < 1e-5);
        assert_eq!(default_external("weapon barrel error scale"), 0.0);
        assert_eq!(default_external("weapon ammo loaded"), 1.0);
        assert_eq!(default_external("frag grenade count"), 2.0);
        assert_eq!(default_external("UNIT time on dpl shld"), 0.0);
        assert_eq!(default_external("UNIT shield"), 1.0);
    }

    /// Fullscreen wide's safe area: 7% in from each side and 6.5% from the
    /// top and bottom, from its 0.86 by 0.87 safe frame.
    /// The crosshair anchor sits at the centre, or as far from it as the
    /// curvature's crosshair offset says; other anchors stay put.
    #[test]
    fn a_lowered_crosshair_moves_only_the_crosshair_anchor() {
        let lowered = Curvature { crosshair: [0.0, 61.2], ..Curvature::flat() };
        assert_eq!(anchor_point("crosshair", &Curvature::flat()), [640.0, 360.0]);
        assert_eq!(anchor_point("crosshair", &lowered), [640.0, 421.2]);
        assert_eq!(anchor_point("center", &lowered), [640.0, 360.0]);
    }

    /// Halo 3's measured anchors: d-damage on the crosshair, backpack and
    /// equipment at the top left, messages and the scoreboard as shares of
    /// the screen; ones the game moves at run time stay centred.
    #[test]
    fn halo_3s_measured_anchors_follow_the_screen() {
        // Halo 3's globals' spacings.
        let spacing = Some(super::super::read::GlobalsSpacing { backpack: 0.0, scoreboard: 26.0, metagame: [35.0, 26.0] });
        let lowered = Curvature { crosshair: [0.0, 97.9], spacing, ..Curvature::flat() };
        assert_eq!(anchor_point("d-damge", &lowered), anchor_point("crosshair", &lowered));
        assert_eq!(anchor_point("equipment", &lowered), [0.0, 0.0]);
        let [x, y] = anchor_point("state msg left", &lowered);
        assert!(x.abs() < 0.01 && (y - 108.0).abs() < 0.01);
        let [x, y] = anchor_point("s.b. enemy", &lowered);
        assert!((x - 1280.0).abs() < 0.01 && (y - 694.0).abs() < 0.01);
        let [x, y] = anchor_point("metagame p3", &lowered);
        assert!((x - 1280.0).abs() < 0.01 && (y - 772.0).abs() < 0.01);
        assert_eq!(anchor_point("weapon target", &lowered), [640.0, 360.0]);
        let globals = Curvature { message_downs: Some([0.15, 0.07, -1.0, 0.72]), ..Curvature::flat() };
        assert_eq!(anchor_point("msg bottom prim", &globals), [640.0, -720.0]);
        let [x, y] = anchor_point("state msg right", &globals);
        assert!((x - 1280.0).abs() < 0.01 && (y - 108.0).abs() < 0.01);
        assert!((anchor_point("territory 2", &globals)[1] - 518.4).abs() < 0.01);
    }

    /// Reach's globals add a fireteam point; its saved-film anchor and
    /// grenade sit at the top left, and d-damage has no tilt.
    #[test]
    fn reachs_anchors_follow_its_globals_and_tag_test() {
        let reach = Curvature { message_downs: Some([0.18, 0.07, -1.0, 0.78]), message_across: Some(0.0), fireteam: Some([0.5, 0.1]), ..Curvature::flat() };
        let close = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01;
        assert!(close(anchor_point("state msg fireteam", &reach), [640.0, 72.0]));
        assert!(close(anchor_point("messaging", &reach), [0.0, 561.6]));
        assert!(close(anchor_point("state msg right", &reach), [1280.0, 129.6]));
        assert!(close(anchor_point("top center savedfilm", &reach), [0.0, 0.0]));
        assert!(close(anchor_point("grenade", &reach), [0.0, 0.0]));
        assert!(close(anchor_point("metagame bar", &reach), [1280.0, 685.0]));
        assert_eq!(tilt_of("d-damge", &reach), None);
    }

    /// ODST's globals move messaging to the right and the pda message
    /// (and center2) to their own point; backpack and equipment sit low on
    /// the left, the scoreboard on the corner, and directional damage lies
    /// on a half-height tilt about the crosshair.
    #[test]
    fn odsts_anchors_follow_its_globals_and_tag_test() {
        // ODST's globals' spacings: the backpack 560 below the top.
        let spacing = Some(super::super::read::GlobalsSpacing { backpack: 560.0, scoreboard: 26.0, metagame: [39.0, 29.0] });
        let odst = Curvature { message_downs: Some([0.6, 0.07, 0.76, 0.6]), message_across: Some(1.0), pda: Some([0.5, 0.65]), spacing, ..Curvature::flat() };
        let close = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01;
        assert!(close(anchor_point("messaging", &odst), [1280.0, 432.0]));
        assert!(close(anchor_point("state msg left", &odst), [0.0, 432.0]));
        assert!(close(anchor_point("center2", &odst), [640.0, 468.0]));
        assert!(close(anchor_point("equipment", &odst), [0.0, 560.0]));
        assert!(close(anchor_point("s.b. enemy", &odst), [1280.0, 694.0]));
        assert!(close(anchor_point("metagame bar", &odst), [1280.0, 0.0]));
        assert!(close(anchor_point("metagame p3", &odst), [1280.0, 58.0]));
        assert_eq!(tilt_of("d-damge", &odst), Some([360.0, 0.5]));
        assert_eq!(tilt_of("d-damge", &Curvature::flat()), None);
        assert!(close(anchor_point("center2", &Curvature::flat()), [640.0, 360.0]));
    }

    #[test]
    fn the_safe_area_keeps_inside_the_safe_frame() {
        let curvature = Curvature {
            safe_frame: [0.86, 0.87],
            ..Curvature::flat()
        };
        let [x, y, width, height] = safe_area([1000.0, 1000.0], &curvature);
        assert!((x - 70.0).abs() < 1e-3 && (y - 65.0).abs() < 1e-3, "{x} {y}");
        assert!((width - 860.0).abs() < 1e-3 && (height - 870.0).abs() < 1e-3, "{width} {height}");
    }

    /// In halfscreen the top player's window keeps the screen's title-safe
    /// margin at the screen's top but none at its middle, then takes its
    /// dings (shares of what is left).
    #[test]
    fn a_split_screen_window_keeps_the_screens_margins() {
        let curvature = Curvature { safe_frame: [0.9, 0.9], ding: [0.05, 0.19], split: [1.0, 2.0], ..Curvature::flat() };
        let [x, y, width, height] = safe_area([1000.0, 500.0], &curvature);
        // Title-safe: 50 in from the sides, 50 down from the top, to the
        // window's bottom: 900 by 450. Then 5% and 19% of that.
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(close(width, 855.0) && close(height, 364.5), "{width} {height}");
        assert!(close(x, 72.5) && close(y, 92.75), "{x} {y}");
    }

    /// Split screen keeps widgets' shape: Reach's halfscreen virtual screen
    /// (1152 by 400, dinged 5 and 19 virtual pixels) widens to its window's
    /// safe area, so a virtual pixel is as tall on screen as it is wide.
    /// Fullscreen keeps its authored size.
    #[test]
    fn split_screen_scales_evenly() {
        use super::super::read::{HudGlobals, ScreenMode, ScreenModes};
        let half = Curvature {
            modes: ScreenModes::of(&[ScreenMode::Halfscreen]),
            virtual_size: [1152.0, 400.0],
            safe_frame: [0.9, 0.9],
            ding: [5.0 / 1152.0, 19.0 / 400.0],
            ..Curvature::flat()
        };
        let full = Curvature { modes: ScreenModes::of(&[ScreenMode::FullscreenWide]), ..Curvature::flat() };
        let globals = HudGlobals { curvatures: vec![full, half], ..HudGlobals::default() };
        let curvature = globals.curvature(ScreenMode::Halfscreen);
        let [_, _, width, height] = safe_area([1920.0, 540.0], &curvature);
        let [virtual_width, virtual_height] = curvature.virtual_size;
        assert!((width / virtual_width - height / virtual_height).abs() < 0.01, "{width} {height} {virtual_width}");
        // Measured on a capture of the game at 1080p: about 1.15 screen
        // pixels to a virtual pixel.
        assert!((height / virtual_height - 1.157).abs() < 0.01, "{}", height / virtual_height);
        assert_eq!(globals.curvature(ScreenMode::FullscreenWide).virtual_size, [1280.0, 720.0]);
    }
}

//! A Reach `chud_definition` and the `chud_globals_definition` it draws
//! with, read into what the preview lays out and draws.
//!
//! A widget's placement, state and render data are either its own or a
//! template tag's (`chud_widget_*_template`): the template wins when the
//! widget names one, as Reach's tools read them.

use std::sync::Arc;

use blam_tags::{TagFieldData, TagFile, TagStruct};

use blam_sim::tag_files::tag_fields::{elements, ref_path};
use crate::app::model_preview::load::TagReader;

/// Where the HUD globals sit in every Reach kit.
pub(crate) const GLOBALS_PATH: &str = "ui\\chud\\globals";

/// The screen modes a placement or curvature can cover
/// (`chud_curvature_res_flags`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScreenMode {
    FullscreenWide,
    FullscreenStandard,
    Halfscreen,
    QuarterscreenWide,
    QuarterscreenStandard,
}

impl ScreenMode {
    /// The player's window's shape, width over height.
    pub(crate) fn aspect(self) -> f32 {
        match self {
            Self::FullscreenWide | Self::QuarterscreenWide => 16.0 / 9.0,
            Self::FullscreenStandard | Self::QuarterscreenStandard => 4.0 / 3.0,
            // The top half of a widescreen television.
            Self::Halfscreen => 32.0 / 9.0,
        }
    }

    /// How many players' windows split the screen across and down.
    pub(crate) fn split(self) -> [f32; 2] {
        match self {
            Self::FullscreenWide | Self::FullscreenStandard => [1.0, 1.0],
            Self::Halfscreen => [1.0, 2.0],
            Self::QuarterscreenWide | Self::QuarterscreenStandard => [2.0, 2.0],
        }
    }

    /// Whether other players share the screen.
    pub(crate) fn is_split(self) -> bool {
        self.split() != [1.0, 1.0]
    }

    /// The conditions that hold in this mode: Reach's `chud_state_enum`
    /// one, then Halo 3's `window state` bits for it (480p and 480i both
    /// standard).
    pub(crate) fn conditions(self) -> &'static [&'static str] {
        match self {
            Self::FullscreenWide => &["fullscreen wide", "720p fullscreen"],
            Self::FullscreenStandard => &["fullscreen standard", "480p fullscreen", "480i fullscreen"],
            Self::Halfscreen => &["halfscreen", "720p halfscreen", "480 halfscreen"],
            Self::QuarterscreenWide => &["quarterscreen wide", "720p quarterscreen"],
            Self::QuarterscreenStandard => &["quarterscreen standard", "480p quarterscreen", "480i quarterscreen"],
        }
    }

    /// Every mode.
    pub(crate) const ALL: [ScreenMode; 5] = [
        Self::FullscreenWide,
        Self::FullscreenStandard,
        Self::Halfscreen,
        Self::QuarterscreenWide,
        Self::QuarterscreenStandard,
    ];

    /// The mode a condition or flag names, if it names one.
    pub(crate) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.conditions().contains(&name))
    }
}

/// The screen modes a placement or curvature covers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ScreenModes([bool; ScreenMode::ALL.len()]);

impl ScreenModes {
    /// None of them.
    pub(crate) const NONE: Self = Self([false; ScreenMode::ALL.len()]);
    /// Every one.
    pub(crate) const ALL: Self = Self([true; ScreenMode::ALL.len()]);

    pub(crate) const fn of(modes: &[ScreenMode]) -> Self {
        let mut all = Self::NONE;
        let mut index = 0;
        while index < modes.len() {
            all.0[modes[index] as usize] = true;
            index += 1;
        }
        all
    }

    pub(crate) fn covers(self, mode: ScreenMode) -> bool {
        self.0[mode as usize]
    }

    /// Those a `window state` or `res flags` field sets, read by its
    /// options' names: Reach's (`fullscreen wide`...) and Halo 3's and
    /// ODST's (`720p fullscreen`...) come in different orders.
    fn of_flags(holder: TagStruct<'_>, field: &str) -> Self {
        let mut all = Self::NONE;
        for (_, name) in holder.read_flag_names(field).into_iter().flatten() {
            if let Some(mode) = ScreenMode::named(&plain(&name)) {
                all.0[mode as usize] = true;
            }
        }
        all
    }
}

/// One condition of a state tree, perhaps inverted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Condition {
    /// As `chud_state_enum` names it: `"zoomed"`.
    pub(crate) name: String,
    pub(crate) invert: bool,
}

/// One of a widget's Active, Flash or Hidden trees: every group must hold,
/// and a group holds when any of its conditions does. Empty means unset.
pub(crate) type StateTree = Vec<Vec<Condition>>;

#[derive(Debug, Clone, Default)]
pub(crate) struct States {
    pub(crate) active: StateTree,
    pub(crate) flash: StateTree,
    pub(crate) hidden: StateTree,
}

impl States {
    /// Every condition any of the three trees names.
    pub(crate) fn conditions(&self) -> impl Iterator<Item = &Condition> {
        [&self.active, &self.flash, &self.hidden]
            .into_iter()
            .flatten()
            .flatten()
    }
}

/// Where a widget or collection sits in one or more screen modes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Placement {
    /// The `window state`s it covers; none means it is the default.
    pub(crate) modes: ScreenModes,
    /// As `chud_anchor_type_enum` names it: `"top right"`, `"crosshair"`.
    pub(crate) anchor: String,
    /// The pivot, -1 to 1 on each axis from the left or top edge.
    pub(crate) origin: [f32; 2],
    pub(crate) offset: [f32; 2],
    /// 0 on an axis means 1.
    pub(crate) scale: [f32; 2],
    /// Its element of its `placement data` block.
    pub(crate) index: usize,
    /// It comes from a placement template another tag holds, which other
    /// widgets may share: the preview's Edit mode leaves it be.
    pub(crate) templated: bool,
    /// Halo 2's and CE's: the fields of its widget Edit mode writes a move
    /// into, which aren't a `placement data` element.
    pub(crate) write: Option<Arc<PlacementWrite>>,
}

/// How a move of a Halo 2 or CE placement is written: its offset (and
/// registration point, Halo 2's) fields of the widget's own, found as
/// [`FieldsAt`] says. The preview's offset is `sign` times the stored one,
/// less `shift` (CE counts inward from a right anchor, and starts a number
/// a digit cell left of its offset).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlacementWrite {
    pub(crate) offset: String,
    /// A registration point: a share of the sprite, 0 to 1, where the
    /// preview's origin runs -1 to 1.
    pub(crate) origin: Option<String>,
    pub(crate) sign: [f32; 2],
    pub(crate) shift: [f32; 2],
}

impl PlacementWrite {
    /// The stored offset for the preview's `offset`, whole units.
    pub(crate) fn stored(&self, offset: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|axis| (self.sign[axis] * (offset[axis] + self.shift[axis])).round())
    }
}

/// Where a Halo 2 or CE widget's fields sit in its tag, which groups them
/// by anchor rather than in blocks of its own: the Details card draws them
/// and Edit mode writes into them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FieldsAt {
    /// The tag they're in, where it isn't the HUD read (a CE weapon HUD's
    /// child).
    pub(crate) hud: Option<String>,
    /// The blocks from the tag's root to its element, and the element.
    pub(crate) steps: Vec<(&'static str, usize)>,
    /// CE's fixed elements: the run of the element's fields from its
    /// `n`th `anchor offset` to the next; `None` for the whole element.
    pub(crate) run: Option<usize>,
}

/// How a widget is shaded: its shader type and what feeds its inputs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Render {
    /// That type's name (`meter`, `crosshair`), which names its file.
    pub(crate) shader_name: String,
    pub(crate) custom_colors: [[f32; 4]; 4],
    pub(crate) custom_scalars: [f32; 4],
    /// `chud_render_color_output_enum` names for outputs A to F.
    pub(crate) color_outputs: [String; 6],
    /// `chud_render_scalar_output_enum` names for outputs A to F.
    pub(crate) scalar_outputs: [String; 6],
    /// `render_blend_mode`'s name: `"alpha blend"`.
    pub(crate) blend: String,
}

/// What a widget draws.
#[derive(Debug, Clone)]
pub(crate) enum WidgetKind {
    Bitmap {
        bitmap: Option<String>,
        sequence: usize,
        /// `manual texture coordinates`: the part of the bitmap it shows,
        /// in pixels (left, top, right, bottom), when set.
        manual: Option<[f32; 4]>,
        mirror_horizontal: bool,
        mirror_vertical: bool,
        /// Halo 2's `flip horizontally` and `flip vertically`: drawn turned
        /// over in place, across and down.
        flip: [bool; 2],
        /// `auto permute external input1`: in a collection drawn once per
        /// datasource entry, each copy shows the sequence that many past
        /// `sequence` (the frag's schematic, then the plasma's).
        permute: bool,
        /// `extend border`: its edge pixels stretch out past the screen (a
        /// scope's dark surround).
        extend_border: bool,
    },
    /// A string from the HUD's messages, or a number the game gives.
    Text {
        /// The engine's font id (`font type`).
        font: usize,
        /// `input string`: a HUD message's name, or for a number, which
        /// scalar output it shows (`chud_out_a`).
        input: String,
        format: TextFormat,
    },
}

/// How a text widget writes its string (`flags`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TextFormat {
    pub(crate) number: bool,
    /// Zero-padded to at least this many digits.
    pub(crate) digits: usize,
    pub(crate) decimals: usize,
    /// Shown as a gain: `+12`.
    pub(crate) kudos: bool,
    pub(crate) meters: bool,
    pub(crate) times: bool,
    pub(crate) brackets: bool,
    /// Minutes and seconds: `1:05`.
    pub(crate) time: bool,
}

impl TextFormat {
    fn read(widget: TagStruct<'_>) -> Self {
        let flag = |name| has_flag(widget, "flags", name);
        let digits = if flag("force 3-digit number") {
            3
        } else if flag("force 2-digit number") {
            2
        } else {
            0
        };
        let decimals = [("decimal 5 digits", 5), ("decimal 3 digits", 3), ("decimal 2 digits", 2), ("decimal 1 digit", 1)]
            .into_iter()
            .find_map(|(name, count)| flag(name).then_some(count))
            .unwrap_or(0);
        Self {
            number: flag("string is a number"),
            digits,
            decimals,
            kudos: flag("kudos"),
            meters: flag("postfix m for meters"),
            times: flag("postfix x"),
            brackets: flag("wrap with brackets"),
            time: flag("format as time") || flag("format as hh-mm-ss time"),
        }
    }
}

impl Base {
    /// Every game value it reads: its external inputs, then those its
    /// Halo 2 effect follows.
    pub(crate) fn reads(&self) -> impl Iterator<Item = &String> {
        let effect = self.h2_effect.iter().flat_map(|effect| effect.reads());
        self.external_inputs.iter().chain(effect).chain(&self.shader_reads)
    }
}

/// The fields widgets and their collections share (`base`).
#[derive(Debug, Clone, Default)]
pub(crate) struct Base {
    pub(crate) name: String,
    pub(crate) sort_layer: i32,
    pub(crate) inherit_sort_layer: bool,
    /// `no curvature (and on top)`.
    pub(crate) flat: bool,
    /// Halo 3's `die on active`: gone once booted, as the boot-up's wipes
    /// are.
    pub(crate) die_on_active: bool,
    /// Stretched over the 4:3 screen it was made for, in the screen's
    /// middle, its left and right edges reaching on out to the sides:
    /// Halo CE's scope masks.
    pub(crate) fills_screen: bool,
    /// Halo 2's: the `shader` tag a widget draws with.
    pub(crate) h2_shader: Option<String>,
    /// Halo CE's way of drawing it: a tinted sprite or a meter.
    pub(crate) ce: Option<super::read_ce::CeLook>,
    /// Halo 2's `effect`: functions that scale, turn and move it.
    pub(crate) h2_effect: Option<Arc<super::read_h2::H2Effect>>,
    /// The game values a Halo 2 widget's shader reads besides the widget's
    /// own inputs (`hud_elite`, `hud_unit_shield`): its colours' animations.
    pub(crate) shader_reads: Vec<String>,
    /// Halo 2's and CE's: where its fields sit in its tag.
    pub(crate) fields_at: Option<Arc<FieldsAt>>,
    pub(crate) states: States,
    pub(crate) placements: Vec<Placement>,
    pub(crate) render: Option<Render>,
    /// `chud_render_external_input_enum` names for external inputs A and B:
    /// the game values its animations and shader read.
    pub(crate) external_inputs: [String; 2],
    /// The animation it plays while active, which places, turns and fades
    /// it by its input (a crosshair's pieces spreading as it blooms).
    pub(crate) active_animation: Option<Animation>,
    /// The animation it plays as the HUD boots up (`initializing`), read
    /// with the input [`BOOTED`]: played when the preview opens.
    pub(crate) boot_animation: Option<Animation>,
}

/// One track's keyframes: a time in milliseconds and the value there.
pub(crate) type Track<T> = Vec<(f32, T)>;

/// A `chud_animation_definition`, as one widget plays it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Animation {
    /// `chud_widget_animation_input_type_enum`: `"time"`, `"extern 1"`,
    /// `"extern 2"` or `"zero"`; or [`BOOTED`], for the animation a widget
    /// boots with, read at its end.
    pub(crate) input: String,
    pub(crate) position: Track<[f32; 2]>,
    /// About the screen's axis, in radians.
    pub(crate) rotation: Track<f32>,
    pub(crate) scale: Track<[f32; 2]>,
    pub(crate) alpha: Track<f32>,
    /// The part of its bitmap it shows: scale then offset on each axis
    /// (x scale, y scale, x offset, y offset), in shares of the sprite.
    /// The compass shows 39% of its strip, slid along it as the camera
    /// turns.
    pub(crate) texture: Track<[f32; 4]>,
    /// `do not adjust position for scale (AKA the not broken behavior)`:
    /// the animation's slide is in virtual pixels whatever the widget's
    /// scale. Unflagged, the game divides it by the scale.
    pub(crate) slide_keeps_scale: bool,
    /// How a `time` animation plays on past its end: held there, from its
    /// start again (`loop`), or back and forth (`loop seesaw`).
    pub(crate) repeat: Repeat,
}

/// How a `time` animation plays past its last keyframe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Repeat {
    /// Held at its end: the DMR's zoom needle, swung to 3.0x.
    #[default]
    Once,
    Loop,
    Seesaw,
}

#[derive(Debug, Clone)]
pub(crate) struct Widget {
    pub(crate) base: Base,
    pub(crate) kind: WidgetKind,
    /// Where it sits in its collection: the block (`bitmap widgets`, `text
    /// widgets`) and its element there.
    pub(crate) source: (&'static str, usize),
}

#[derive(Debug, Clone)]
pub(crate) struct Collection {
    pub(crate) base: Base,
    pub(crate) widgets: Vec<Widget>,
    /// Its element of its HUD's `widget collections` (a grenade copy keeps
    /// its original's).
    pub(crate) source: usize,
    /// Whose HUD it came from, when a biped's shows its weapons' too.
    pub(crate) layer: Layer,
    /// The game list it is drawn once per entry of (`"grenades"`), until
    /// [`HudDefinition::repeat_grenades`] makes the copies.
    pub(crate) datasource: Option<String>,
}

/// The placeholder Reach's grenade collection names its grenade by, in
/// conditions and inputs: `<grenade> selected`, `<grenade> count`.
const GRENADE: &str = "<grenade>";

/// Whose HUD a collection is part of: the page's own, or a weapon's the
/// unit holds in hand or carries on its back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum Layer {
    #[default]
    Own,
    Held,
    /// Halo 2's and Halo 3's second weapon, dual wielded in the left hand.
    Secondary,
    Backpacked,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HudDefinition {
    pub(crate) collections: Vec<Collection>,
}

impl HudDefinition {
    /// `widget` added to the collection called `group`, made when it's the
    /// first: Halo 2's and CE's HUDs keep their widgets in none.
    pub(crate) fn add(&mut self, group: &str, widget: Widget) {
        match self.collections.iter_mut().find(|collection| collection.base.name == group) {
            Some(collection) => collection.widgets.push(widget),
            None => self.collections.push(Collection {
                base: Base { name: group.to_owned(), ..Base::default() },
                widgets: vec![widget],
                source: self.collections.len(),
                layer: Layer::default(),
                datasource: None,
            }),
        }
    }

    /// Every condition any widget or collection names, sorted, once each.
    /// Draws each grenade collection once per grenade the game globals
    /// list (`grenades`, by name: "frag grenade"), as the game does: each
    /// copy's conditions and inputs name its grenade in place of
    /// `<grenade>`, and a permuted bitmap shows that grenade's sequence.
    pub(crate) fn repeat_grenades(&mut self, grenades: &[String]) {
        let collections = std::mem::take(&mut self.collections);
        for collection in collections {
            if collection.datasource.as_deref() != Some("grenades") {
                self.collections.push(collection);
                continue;
            }
            for (index, grenade) in grenades.iter().enumerate() {
                let mut copy = collection.clone();
                copy.datasource = None;
                name_grenade(&mut copy.base, grenade);
                for widget in &mut copy.widgets {
                    name_grenade(&mut widget.base, grenade);
                    if let WidgetKind::Bitmap { sequence, permute: true, .. } = &mut widget.kind {
                        *sequence += index;
                    }
                }
                self.collections.push(copy);
            }
        }
    }

    pub(crate) fn conditions(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .collections
            .iter()
            .flat_map(|collection| {
                std::iter::once(&collection.base)
                    .chain(collection.widgets.iter().map(|widget| &widget.base))
            })
            .flat_map(|base| base.states.conditions())
            .map(|condition| condition.name.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

/// One `curvature infos` element: the virtual screen, safe frame and bend
/// for the screen modes it covers.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Curvature {
    pub(crate) modes: ScreenModes,
    /// TL, CL, BL, TM, CM, BM, TR, CR, BR: where the corners, edge midpoints
    /// and centre of the HUD land, -1 to 1.
    pub(crate) points: [[f32; 2]; 9],
    pub(crate) virtual_size: [f32; 2],
    /// `global safe frame horiz.` and `vert.`: the share of the screen the
    /// HUD may use.
    pub(crate) safe_frame: [f32; 2],
    /// `safe frame horizontal ding` and `vertical ding`, as shares of the
    /// player's window: the tags give them in virtual pixels (Reach's
    /// halfscreen dings 5 of its 1152 across and 19 of its 400 down), as
    /// measured on a capture of the game's split screen.
    pub(crate) ding: [f32; 2],
    /// How many players' windows split the screen across and down: one by
    /// one in fullscreen, one by two in halfscreen, two by two in
    /// quarterscreen. The preview shows the first (top, or top left).
    pub(crate) split: [f32; 2],
    /// Where the motion sensor's anchor sits, in virtual pixels.
    pub(crate) sensor_origin: [f32; 2],
    /// How much the 3D motion sensor's tilt squashes what hangs from it
    /// toward its origin, down the screen: the cosine of the globals' `3d
    /// motion tracker tilt` when they `use 3d motion sensor`, else 1.
    pub(crate) sensor_squash: f32,
    /// How far the crosshair anchor sits from the centre, in virtual
    /// pixels: nothing centred, or the globals' crosshair location
    /// lowered.
    pub(crate) crosshair: [f32; 2],
    /// Halo 3's bend, which its shaders take as it is; [`Self::points`]
    /// then follow it at the nine points.
    pub(crate) sphere: Option<Sphere>,
    /// Halo 3's skin's `grenade anchor offset`: how far apart its four
    /// grenade anchors sit along the top left (a best guess; Reach places
    /// its grenades itself).
    pub(crate) grenade_spacing: f32,
    /// The share of the screen kept back on each axis for a television's
    /// title-safe area: a tenth, except Halo 2's, which insets its anchors
    /// instead.
    pub(crate) title_safe: f32,
    /// How far in from the virtual screen's edges its edge and corner
    /// anchors sit: Halo 2's 48 units, else none.
    pub(crate) anchor_inset: [f32; 2],
    /// The curvature info's `state message v. offset`, `bottom state v.
    /// offset`, `bottom primary v. offset` and `message anchor v. offset`:
    /// how far down the virtual screen (shares of its height) the side
    /// state messages, the two bottom-message anchors and messaging sit.
    /// Halo 3 and ODST only.
    pub(crate) message_downs: Option<[f32; 4]>,
    /// The curvature info's `message anchor h. offset`: how far across
    /// messaging sits (Halo 3's 0, ODST's 1, the right edge).
    pub(crate) message_across: Option<f32>,
    /// ODST's `pda message horizontal offset` and `vertical offset`, as
    /// shares of the virtual screen: where its pda message and center2
    /// anchors sit. Only ODST's globals have them, and its layout follows
    /// its own rules where they're set (measured in Tag Test, 18 Dec 2026).
    pub(crate) pda: Option<[f32; 2]>,
    /// Reach's `fireteam state h. offset` and `v. offset`: where its
    /// fireteam state message anchor sits, as shares of the virtual screen.
    pub(crate) fireteam: Option<[f32; 2]>,
    /// The HUD globals' own spacings for the backpack, scoreboard and
    /// metagame anchors (Halo 3, ODST and Reach).
    pub(crate) spacing: Option<GlobalsSpacing>,
}

/// Where the HUD globals hang the anchors the game moves with the player:
/// in virtual pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GlobalsSpacing {
    /// The skin's `backpack_equipment v.offset` with one weapon held: how
    /// far below the top the backpack weapon and equipment sit.
    pub(crate) backpack: f32,
    /// The skin's `scoreboard spacing size`: the enemy's score above the
    /// friendly one.
    pub(crate) scoreboard: f32,
    /// `metagame s.b. primary height` and `other height`: the metagame bar
    /// above the first player, and each player below the one before.
    pub(crate) metagame: [f32; 2],
}

/// Halo 3's curvature: the virtual screen laid on a sphere between four
/// corner directions and seen in perspective from `project`'s offset, as
/// its shaders' `chud_transform` bends it. The globals give it as `source
/// fov y` (the screen's height, as an angle), `source aspect` (how much
/// wider than the virtual screen's shape it spans) and `dest offset z`
/// (where it is seen from, toward the sphere from its centre).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Sphere {
    /// Top left, top right, bottom right, bottom left: `chud_basis_0` to
    /// `_3`.
    pub(crate) basis: [[f32; 3]; 4],
    /// `chud_project_scale_and_offset`: x and y scale, z offset, and how
    /// far a widget's own depth pushes it (none).
    pub(crate) project: [f32; 4],
}

impl Sphere {
    pub(crate) fn of(fov_y: f32, source_aspect: f32, offset_z: f32, virtual_size: [f32; 2]) -> Self {
        let tan_y = (fov_y * 0.5).tan();
        let tan_x = tan_y * source_aspect * virtual_size[0] / virtual_size[1].max(1.0);
        let corner = |x: f32, y: f32| normalized([x * tan_x, y * tan_y, 1.0]);
        let basis = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
        // Scaled so the corners land on the safe area's corners.
        let [x, y, z] = basis[2];
        let depth = offset_z + z;
        Self { basis, project: [depth / x.max(1e-6), depth / y.max(1e-6), offset_z, 0.0] }
    }

    /// Where it takes the virtual screen's point at `u`, `v` (0 to 1 from
    /// its top left), -1 to 1 across the safe area: `chud_transform`.
    pub(crate) fn bend(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        let [top_left, top_right, bottom_right, bottom_left] = self.basis;
        let top = along_great_circle(top_left, top_right, u);
        let bottom = along_great_circle(bottom_left, bottom_right, u);
        let [x, y, z] = normalized(along_great_circle(top, bottom, v));
        let depth = 1.0 / (self.project[2] + z).max(1e-5);
        [x * self.project[0] * depth, y * self.project[1] * depth]
    }

    /// Its bend at the corners, edge middles and centre, as Reach's nine
    /// curvature points.
    fn points(&self) -> [[f32; 2]; 9] {
        std::array::from_fn(|index| self.bend([(index / 3) as f32 * 0.5, (index % 3) as f32 * 0.5]))
    }
}

fn normalized([x, y, z]: [f32; 3]) -> [f32; 3] {
    let length = (x * x + y * y + z * z).sqrt().max(1e-12);
    [x / length, y / length, z / length]
}

/// `t` of the way from `a` to `b` round the great circle through both, as
/// the shaders' `normals_interpolate` turns it.
fn along_great_circle(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let dot = |p: [f32; 3], q: [f32; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let cosine = (dot(a, b) / (dot(a, a) * dot(b, b)).sqrt().max(1e-12)).clamp(-1.0, 1.0);
    let angle = cosine.acos() * t;
    let axis = normalized([a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]);
    if angle.abs() < 1e-9 || dot(axis, axis) < 0.5 {
        return a;
    }
    let (sine, cosine) = angle.sin_cos();
    let along = dot(a, axis) * (1.0 - cosine);
    let across = [axis[1] * a[2] - axis[2] * a[1], axis[2] * a[0] - axis[0] * a[2], axis[0] * a[1] - axis[1] * a[0]];
    std::array::from_fn(|index| cosine * a[index] + along * axis[index] + sine * across[index])
}

impl Curvature {
    /// A flat 1280 by 720 screen, for globals without one.
    pub(crate) fn flat() -> Self {
        let mut points = [[0.0; 2]; 9];
        for (index, point) in points.iter_mut().enumerate() {
            *point = [(index / 3) as f32 - 1.0, (index % 3) as f32 - 1.0];
        }
        Self {
            modes: ScreenModes::NONE,
            points,
            virtual_size: [1280.0, 720.0],
            safe_frame: [1.0, 1.0],
            ding: [0.0, 0.0],
            split: [1.0, 1.0],
            // Reach's, bottom left of its widescreen.
            sensor_origin: [88.0, 656.0],
            sensor_squash: 1.0,
            crosshair: [0.0, 0.0],
            sphere: None,
            grenade_spacing: 0.0,
            title_safe: 0.1,
            anchor_inset: [0.0; 2],
            message_downs: None,
            message_across: None,
            pda: None,
            fireteam: None,
            spacing: None,
        }
    }
}

/// The parts of `chud_globals_definition` the preview reads.
#[derive(Debug, Clone, Default)]
pub(crate) struct HudGlobals {
    /// Each shader type's source file (`chud_meter`), from the pixel
    /// shader its `shaders` element names.
    pub(crate) shader_files: Vec<Option<String>>,
    /// How many skins the globals have.
    pub(crate) skins: usize,
    /// The skin's curvature infos.
    pub(crate) curvatures: Vec<Curvature>,
    /// The skin's colours, by field name (`"crosshair normal"`).
    pub(crate) colors: Vec<(String, [f32; 4])>,
    /// The skin's HUD messages (`chud text`), the strings text
    /// widgets name.
    pub(crate) text: Option<String>,
    /// `globals`' player control `crosshair location`, -1 to 1 from the
    /// screen's middle: where the game draws a lowered crosshair.
    pub(crate) crosshair_location: [f32; 2],
}

impl Curvature {
    /// In split screen the game scales the HUD evenly, by the safe area's
    /// height over the virtual height, and hangs widgets from the window's
    /// own edges, so they keep their shape (a round crosshair stays round)
    /// in a window flatter or squarer than the virtual screen. Widening (or
    /// narrowing) the virtual screen to the safe area's shape does both:
    /// its edges stay on the window's, its middle in the middle. Fullscreen
    /// stretches as authored, which matches the game within a pixel.
    fn evened(mut self, mode: ScreenMode) -> Self {
        if self.split == [1.0, 1.0] || self.virtual_size[1] <= 0.0 {
            return self;
        }
        let [_, _, width, height] = super::layout::safe_area([mode.aspect(), 1.0], &self);
        if width > 0.0 && height > 0.0 {
            self.virtual_size[0] = (self.virtual_size[1] * width / height).round();
        }
        self
    }
}

impl HudGlobals {
    /// A game's with no HUD globals tag (Halo 2, CE): a flat screen in each
    /// mode, as many units high as `high` says and as wide as the mode's
    /// shape, finished by `finish`.
    pub(crate) fn flat(high: impl Fn(ScreenMode) -> f32, finish: impl Fn(Curvature) -> Curvature) -> Self {
        let curvatures = ScreenMode::ALL
            .into_iter()
            .map(|mode| {
                let high = high(mode);
                finish(Curvature {
                    modes: ScreenModes::of(&[mode]),
                    virtual_size: [(high * mode.aspect()).round(), high],
                    title_safe: 0.0,
                    ..Curvature::flat()
                })
            })
            .collect();
        Self { skins: 1, curvatures, ..Self::default() }
    }

    /// The curvature for `mode`: the first that covers it, else the first.
    pub(crate) fn curvature(&self, mode: ScreenMode) -> Curvature {
        self.curvatures
            .iter()
            .find(|curvature| curvature.modes.covers(mode))
            .or_else(|| self.curvatures.first())
            .cloned()
            .map_or_else(Curvature::flat, |curvature| Curvature { split: mode.split(), ..curvature })
            .evened(mode)
    }

    /// The shader file `render` draws with, of those the globals list: the
    /// one named for its shader type (`meter shield` is
    /// `chud_meter_shield`), or the type's own where they differ.
    pub(crate) fn shader_file(&self, render: &Render) -> Option<&str> {
        let listed = |named: &str| self.shader_files.iter().flatten().find(|file| *file == named).map(String::as_str);
        let name = render.shader_name.strip_suffix(" (don't use)").unwrap_or(&render.shader_name);
        listed(&format!("chud_{}", name.replace([' ', '-'], "_"))).or_else(|| {
            listed(match name {
                // Reach's: its globals list no `chud_really_simple`.
                "really simple" => "chud_cheap",
                "anti-alias" => "chud_simple",
                "d-dmg" => "chud_directional_damage",
                "ddamage apply" => "chud_directional_damage_apply",
                "navpoints" => "chud_navpoint",
                "distortion and blur" => "chud_turbulence",
                _ => return None,
            })
        })
    }

    /// The skin colour a colour output names, if the globals have one.
    pub(crate) fn color(&self, name: &str) -> Option<[f32; 4]> {
        // Reach spells one of its fields `crosshair enemy)`.
        // Render data names some by their first word: "highlight" is the
        // skin's `highlight background`.
        let name = name.trim_end_matches(')');
        let named = |field: &str| field == name || field.strip_suffix(" background") == Some(name);
        self.colors
            .iter()
            .find(|(field, _)| named(field.trim_end_matches(')')))
            .map(|(_, color)| *color)
    }
}

/// A name with its `{alias}`, `#comment` and other marks cut, as the
/// editors show it.
pub(crate) fn plain(name: &str) -> String {
    blam_tags::option_display_name(name).into_owned()
}

pub(crate) fn enum_name(holder: TagStruct<'_>, field: &str) -> String {
    holder.read_enum_option(field).unwrap_or_default()
}

/// The engine's font id (its `global_font_id`, the font package's own
/// numbering) for a text widget's `font type`, read by the option's name:
/// Reach stores the id itself, while Halo 3's and ODST's
/// `chud_widget_text_font_type_enum` lists the same fonts in another order
/// ("full screen hud message" first).
fn font_id(widget: TagStruct<'_>) -> usize {
    const IDS: [&str; 11] = [
        "terminal",
        "body text",
        "title",
        "super large",
        "large body text",
        "split screen hud message",
        "full screen hud message",
        "english body text",
        "hud number",
        "subtitle",
        "main menu",
    ];
    let name = enum_name(widget, "font type");
    let name = name.strip_suffix(" font").unwrap_or(&name);
    IDS.iter().position(|id| *id == name).unwrap_or(0)
}

/// A bitmap widget's `manual texture coordinates`, when it sets them.
fn manual_coordinates(widget: TagStruct<'_>) -> Option<[f32; 4]> {
    match widget.field("manual texture coordinates")?.value()? {
        blam_tags::TagFieldData::Rectangle2d(rect) if rect.right > rect.left && rect.bottom > rect.top => {
            Some([rect.left, rect.top, rect.right, rect.bottom].map(f32::from))
        }
        _ => None,
    }
}

pub(crate) fn has_flag(holder: TagStruct<'_>, field: &str, flag: &str) -> bool {
    holder
        .read_flag_names(field)
        .is_some_and(|names| names.iter().any(|(_, name)| plain(name) == flag))
}

/// A `real_point_2d` or (Halo 2's and CE's offsets) `point_2d` field; zero
/// where it is neither.
pub(crate) fn point(holder: TagStruct<'_>, field: &str) -> [f32; 2] {
    holder.field(field).and_then(|field| field.value()).as_ref().and_then(point_of).unwrap_or([0.0; 2])
}

/// A point field's value, real or whole.
pub(crate) fn point_of(value: &TagFieldData) -> Option<[f32; 2]> {
    match value {
        TagFieldData::RealPoint2d(point) => Some([point.x, point.y]),
        TagFieldData::Point2d(point) => Some([f32::from(point.x), f32::from(point.y)]),
        _ => None,
    }
}

/// The block `name` of `data`, or of the template tag `data`'s
/// `<name> template` names when it names one that loads. The template's
/// tag is returned too, for the elements to borrow from.
fn data_block<'a>(
    reader: &TagReader,
    data: TagStruct<'a>,
    name: &str,
    extension: &str,
    group: [u8; 4],
) -> (Option<Arc<TagFile>>, Vec<TagStruct<'a>>) {
    let template = ref_path(data, &format!("{name} template"))
        .and_then(|path| reader.load(&path, extension, group).ok());
    (template, elements(data, name))
}

fn state_tree(holder: TagStruct<'_>, block: &str) -> StateTree {
    elements(holder, block)
        .into_iter()
        .map(|and| {
            elements(and, "OR")
                .into_iter()
                .map(|or| Condition {
                    name: enum_name(or, "condition"),
                    invert: has_flag(or, "flags", "Invert condition"),
                })
                .collect()
        })
        .collect()
}

fn read_states_element(element: TagStruct<'_>) -> States {
    if element.field("Active State").is_none() {
        return read_flag_states(element);
    }
    States {
        active: state_tree(element, "Active State"),
        flash: state_tree(element, "Flash State"),
        hidden: state_tree(element, "Hidden State"),
    }
}

/// Halo 3's and ODST's state data: a word of flags for each kind of state
/// (game, skin, window, unit zoom, weapon armed...). A widget is active
/// when each word with any bit set has one that holds, so each word is a
/// group of conditions, any of which will do; `hidden state` hides it when
/// one of its bits holds, and the two flash words flash it.
fn read_flag_states(element: TagStruct<'_>) -> States {
    let mut states = States::default();
    for field in element.fields() {
        let name = plain(field.name());
        let Some(set) = element.read_flag_names(&name) else {
            continue;
        };
        let group: Vec<Condition> =
            set.iter().map(|(_, bit)| Condition { name: plain(bit), invert: false }).collect();
        if group.is_empty() {
            continue;
        }
        match name.as_str() {
            // ODST: what stays up while the PDA hides the rest, which the
            // preview never opens.
            "not hidden state" => {}
            "hidden state" => states.hidden.push(group),
            "non weapon flash" | "weapon flash" => states.flash.push(group),
            _ => states.active.push(group),
        }
    }
    states
}

fn read_placement(element: TagStruct<'_>, index: usize, templated: bool) -> Placement {
    Placement {
        modes: ScreenModes::of_flags(element, "window state"),
        anchor: enum_name(element, "anchor type"),
        origin: point(element, "widget origin"),
        offset: point(element, "origin offset"),
        scale: point(element, "widget scale"),
        index,
        templated,
        write: None,
    }
}

fn read_render(element: TagStruct<'_>) -> Render {
    let letters = ["A", "B", "C", "D", "E", "F"];
    Render {
        shader_name: enum_name(element, "shader type"),
        custom_colors: std::array::from_fn(|index| argb(element, &format!("custom color {}", letters[index]))),
        custom_scalars: std::array::from_fn(|index| {
            element.read_real(&format!("custom scalar {}", letters[index])).unwrap_or(0.0)
        }),
        color_outputs: std::array::from_fn(|index| enum_name(element, &format!("color output {}", letters[index]))),
        scalar_outputs: std::array::from_fn(|index| enum_name(element, &format!("scalar output {}", letters[index]))),
        blend: enum_name(element, "alpha blend mode"),
    }
}

/// The first element of a `<name> data` struct's block, its own or its
/// template's, read by `read`. Halo 3 keeps the block on `base` itself,
/// with no templates.
fn first_of<T>(
    reader: &TagReader,
    base: TagStruct<'_>,
    name: &str,
    extension: &str,
    group: [u8; 4],
    read: impl Fn(TagStruct<'_>) -> T,
) -> Option<T> {
    let field = base.field(&format!("{name} data"))?;
    let Some(data) = field.as_struct() else {
        return elements(base, &format!("{name} data")).first().map(|element| read(*element));
    };
    let (template, own) = data_block(reader, data, &format!("{name} data"), extension, group);
    if let Some(template) = template {
        return elements(template.root(), &format!("{name} data")).first().map(|element| read(*element));
    }
    own.first().map(|element| read(*element))
}

/// The keyframes of `animation`'s first `track`, each read by `value`.
fn track<T>(animation: TagStruct<'_>, name: &str, value: impl Fn(TagStruct<'_>) -> Option<T>) -> Track<T> {
    let Some(track) = elements(animation, name).into_iter().next() else {
        return Vec::new();
    };
    elements(track, "keyframes")
        .into_iter()
        .filter_map(|keyframe| {
            let time = keyframe
                .field("base")
                .and_then(|field| field.as_struct())
                // Milliseconds, stored as a real or, in most of Reach's
                // tags (the boot-up's), as a whole number.
                .and_then(|base| match base.field("time offset")?.value()? {
                    blam_tags::TagFieldData::Real(time) => Some(time),
                    _ => base.read_int_any("time offset").map(|time| time as f32),
                })
                .unwrap_or(0.0);
            Some((time, value(keyframe)?))
        })
        .collect()
}

fn read_animation(path: &str, input: String, reader: &TagReader) -> Option<Animation> {
    let tag = reader.load(path, "chud_animation_definition", *b"chad").ok()?;
    let root = tag.root();
    Some(Animation {
        input,
        position: track(root, "position", |keyframe| {
            let point = keyframe.read_point3d("position");
            Some([point.x, point.y])
        }),
        rotation: track(root, "rotation", |keyframe| match keyframe.field("angles")?.value()? {
            blam_tags::TagFieldData::RealEulerAngles3d(angles) => Some(angles.yaw),
            _ => None,
        }),
        scale: track(root, "scale", |keyframe| match keyframe.field("scale")?.value()? {
            blam_tags::TagFieldData::RealVector2d(scale) => Some([scale.i, scale.j]),
            _ => None,
        }),
        alpha: track(root, "alpha", |keyframe| keyframe.read_real("scalar value")),
        texture: track(root, "texture", |keyframe| {
            let vector = |name: &str| match keyframe.field(name)?.value()? {
                blam_tags::TagFieldData::RealVector2d(vector) => Some([vector.i, vector.j]),
                _ => None,
            };
            let ([scale_x, scale_y], [left, top]) = (vector("texture scale")?, vector("texture offset")?);
            Some([scale_x, scale_y, left, top])
        }),
        slide_keeps_scale: has_flag(root, "flags", "do not adjust position for scale (AKA the not broken behavior)"),
        repeat: if has_flag(root, "flags", "loop seesaw") {
            Repeat::Seesaw
        } else if has_flag(root, "flags", "loop") {
            Repeat::Loop
        } else {
            Repeat::Once
        },
    })
}

/// The input of the animation a widget plays as the HUD boots up: the
/// preview shows the HUD booted, at that animation's end.
pub(crate) const BOOTED: &str = "booted";

/// The widget's `active` and `initializing` (boot) animations, from its
/// animation data or template. A widget with no active animation rests
/// where its boot animation leaves it: the boot sequence's wipes, faded
/// out.
fn read_animations(element: TagStruct<'_>, reader: &TagReader) -> (Option<Animation>, Option<Animation>) {
    let slot = |name: &str| {
        let slot = element.field(name)?.as_struct()?;
        Some((slot, ref_path(slot, "animation")?))
    };
    let boot = slot("initializing").and_then(|(_, path)| read_animation(&path, BOOTED.to_owned(), reader));
    let active = match slot("active") {
        Some((active, path)) => read_animation(&path, enum_name(active, "input type"), reader),
        None => boot.clone(),
    };
    (active, boot)
}

fn read_base(reader: &TagReader, holder: TagStruct<'_>) -> Base {
    let Some(base) = holder.field("base").and_then(|field| field.as_struct()) else {
        return Base::default();
    };
    // Halo 3's placement data is the block itself, on `base`.
    let flat_placements = base.field("placement data").is_some_and(|field| field.as_struct().is_none());
    let placements = if flat_placements {
        elements(base, "placement data")
            .into_iter()
            .enumerate()
            .map(|(index, element)| read_placement(element, index, false))
            .collect()
    } else {
        base
        .field("placement data")
        .and_then(|field| field.as_struct())
        .map(|data| {
            let (template, own) =
                data_block(reader, data, "placement data", "chud_widget_placement_data_template", *b"wpdt");
            match template {
                Some(template) => elements(template.root(), "placement data")
                    .into_iter()
                    .enumerate()
                    .map(|(index, element)| read_placement(element, index, true))
                    .collect(),
                None => own.into_iter().enumerate().map(|(index, element)| read_placement(element, index, false)).collect(),
            }
        })
        .unwrap_or_default()
    };
    // Reach keeps a widget's external inputs on `base`, Halo 3 on its
    // render data.
    let external_inputs = if base.field("external input A").is_some() {
        [enum_name(base, "external input A"), enum_name(base, "external input B")]
    } else {
        first_of(reader, base, "render", "chud_widget_render_data_template", *b"wrdt", |element| {
            [enum_name(element, "external input A"), enum_name(element, "external input B")]
        })
        .unwrap_or_default()
    };
    let (active_animation, boot_animation) = first_of(
        reader,
        base,
        "animation",
        "chud_widget_animation_data_template",
        *b"wadt",
        |element| Some(read_animations(element, reader)),
    )
    .flatten()
    .unwrap_or_default();
    Base {
        name: base.read_string_id("artist name").unwrap_or_default(),
        sort_layer: base.read_int_any("sort layer").and_then(|value| i32::try_from(value).ok()).unwrap_or(0),
        inherit_sort_layer: has_flag(base, "base flags", "inherit sort layer") || enum_name(base, "sort layer") == "inherited",
        flat: has_flag(base, "base flags", "no curvature (and on top)"),
        die_on_active: has_flag(base, "base flags", "die on active"),
        fills_screen: false,
        h2_shader: None,
        ce: None,
        h2_effect: None,
        shader_reads: Vec::new(),
        fields_at: None,
        states: first_of(reader, base, "state", "chud_widget_state_data_template", *b"wsdt", read_states_element)
            .unwrap_or_default(),
        placements,
        render: first_of(reader, base, "render", "chud_widget_render_data_template", *b"wrdt", read_render),
        external_inputs,
        active_animation,
        boot_animation,
    }
}

/// `tag`, a Reach `chud_definition`, with its templates read through `reader`.
pub(crate) fn read_hud_definition(reader: &TagReader, tag: &TagFile) -> HudDefinition {
    let collections = elements(tag.root(), "widget collections")
        .into_iter()
        .enumerate()
        .map(|(source, collection)| {
            let bitmaps = elements(collection, "bitmap widgets")
                .into_iter()
                .enumerate()
                .map(|(index, widget)| Widget {
                    source: ("bitmap widgets", index),
                    base: read_base(reader, widget),
                    kind: WidgetKind::Bitmap {
                        bitmap: ref_path(widget, "bitmap"),
                        sequence: widget.read_int_any("sequence index").and_then(|index| usize::try_from(index).ok()).unwrap_or(0),
                        manual: manual_coordinates(widget),
                        mirror_horizontal: has_flag(widget, "flags", "mirror horizontal"),
                        mirror_vertical: has_flag(widget, "flags", "mirror vertical"),
                        flip: [false, false],
                        permute: has_flag(widget, "flags", "auto permute external input1"),
                        extend_border: has_flag(widget, "flags", "extend border"),
                    },
                });
            let texts = elements(collection, "text widgets")
                .into_iter()
                .enumerate()
                .map(|(index, widget)| Widget {
                    source: ("text widgets", index),
                    base: read_base(reader, widget),
                    kind: WidgetKind::Text {
                        font: font_id(widget),
                        input: widget.read_string_id("input string").unwrap_or_default(),
                        format: TextFormat::read(widget),
                    },
                });
            Collection {
                base: read_base(reader, collection),
                widgets: bitmaps.chain(texts).collect(),
                source,
                layer: Layer::Own,
                // A `datasource` struct holding a block of the same name.
                datasource: collection
                    .field("datasource")
                    .and_then(|field| field.as_struct())
                    .and_then(|data| elements(data, "datasource").first().map(|source| enum_name(*source, "type")))
                    .filter(|name| !name.is_empty()),
            }
        })
        .collect();
    HudDefinition { collections }
}

/// `base`'s conditions and inputs with `<grenade>` naming `grenade`.
fn name_grenade(base: &mut Base, grenade: &str) {
    let states = &mut base.states;
    for condition in [&mut states.active, &mut states.flash, &mut states.hidden].into_iter().flatten().flatten() {
        condition.name = condition.name.replace(GRENADE, grenade);
    }
    for input in &mut base.external_inputs {
        *input = input.replace(GRENADE, grenade);
    }
}

/// The kit's HUD globals in skin `skin` (the first where it has fewer), or
/// flat defaults when they do not load.
pub(crate) fn read_hud_globals(reader: &TagReader, skin: usize) -> HudGlobals {
    let Ok(tag) = reader.load(GLOBALS_PATH, "chud_globals_definition", *b"chgd") else {
        return HudGlobals::default();
    };
    let root = tag.root();
    let shader_files = elements(root, "shaders")
        .into_iter()
        .map(|shader| {
            let path = ref_path(shader, "pixel shader")?;
            Some(path.rsplit('\\').next().unwrap_or(&path).to_owned())
        })
        .collect();
    let skins = elements(root, "skins");
    let skin = skins.get(skin).or(skins.first()).copied();
    // Measured in game: a widget anchored to the motion sensor, whatever
    // its group's scripting class, lies on the tilted sensor, squashed to
    // the cosine of the tilt toward the sensor's origin (a 45 degree tilt
    // draws a square grid 0.71 as tall, its offset from the sensor too).
    let sensor_squash = if has_flag(root, "motion sensor flags", "use 3d motion sensor") {
        root.read_real("3d motion tracker tilt").map_or(1.0, |degrees| degrees.to_radians().cos())
    } else {
        1.0
    };
    let config = skin.and_then(|skin| skin.field("config info")).and_then(|field| field.as_struct());
    let number = |holder: TagStruct<'_>, name: &str| {
        holder.read_real(name).or_else(|| holder.read_int_any(name).map(|value| value as f32))
    };
    let spacing = (|| {
        let config = config?;
        Some(GlobalsSpacing {
            backpack: number(config, "backpack_equipment v.offset (single)")?,
            scoreboard: number(config, "scoreboard spacing size")?,
            metagame: [number(root, "metagame s.b. primary height")?, number(root, "metagame s.b. other height").unwrap_or(0.0)],
        })
    })();
    let curvatures = skin
        .map(|skin| {
            elements(skin, "curvature infos")
                .into_iter()
                .map(|info| {
                    let names = ["TL", "CL", "BL", "TM", "CM", "BM", "TR", "CR", "BR"];
                    let points = std::array::from_fn(|index| {
                        info.fields()
                            .find(|field| plain(field.name()).starts_with(&format!("curvature point {}", names[index])))
                            .and_then(|field| match field.value() {
                                Some(blam_tags::TagFieldData::RealPoint2d(point)) => Some([point.x, point.y]),
                                _ => None,
                            })
                            .unwrap_or([(index / 3) as f32 - 1.0, (index % 3) as f32 - 1.0])
                    });
                    let integer = |field: &str| info.read_int_any(field).map_or(0.0, |value| value as f32);
                    // Halo 3 bends by a sphere.
                    let sphere = info.read_real("source fov y").map(|fov_y| {
                        Sphere::of(
                            fov_y,
                            info.read_real("source aspect").unwrap_or(1.0),
                            info.read_real("dest offset z").unwrap_or(0.0),
                            [integer("virtual width"), integer("virtual height")],
                        )
                    });
                    Curvature {
                        modes: ScreenModes::of_flags(info, "res flags"),
                        points: sphere.as_ref().map_or(points, Sphere::points),
                        virtual_size: [integer("virtual width"), integer("virtual height")],
                        safe_frame: [
                            info.read_real("global safe frame horiz.").unwrap_or(1.0),
                            info.read_real("global safe frame vert.").unwrap_or(1.0),
                        ],
                        ding: {
                            let share = |field: &str, size: f32| {
                                let ding = info.read_real(field).unwrap_or(0.0);
                                if size > 0.0 { ding / size } else { 0.0 }
                            };
                            [
                                share("safe frame horizontal ding", integer("virtual width")),
                                share("safe frame vertical ding", integer("virtual height")),
                            ]
                        },
                        split: [1.0, 1.0],
                        sensor_origin: point(info, "sensor origin"),
                        sensor_squash,
                        crosshair: [0.0, 0.0],
                        sphere,
                        title_safe: 0.1,
                        anchor_inset: [0.0; 2],
                        message_downs: (|| {
                            Some([
                                info.read_real("state message v. offset")?,
                                info.read_real("bottom state v. offset")?,
                                info.read_real("bottom primary v. offset")?,
                                info.read_real("message anchor v. offset")?,
                            ])
                        })(),
                        message_across: info.read_real("message anchor h. offset"),
                        pda: (|| Some([info.read_real("pda message horizontal offset")?, info.read_real("pda message vertical offset")?]))(),
                        fireteam: (|| Some([info.read_real("fireteam state h. offset")?, info.read_real("fireteam state v. offset")?]))(),
                        grenade_spacing: config.and_then(|config| config.read_real("grenade anchor offset")).unwrap_or(0.0),
                        spacing,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let colors = skin
        .map(|skin| {
            skin.fields()
                .filter_map(|field| {
                    let color = color_of(&field.value()?)?;
                    Some((plain(field.name()), color))
                })
                .collect()
        })
        .unwrap_or_default();
    let crosshair_location = super::sources::game_globals(reader)
        .and_then(|tag| elements(tag.root(), "player control").first().map(|control| point(*control, "crosshair location")))
        .unwrap_or([0.0, 0.0]);
    HudGlobals {
        skins: skins.len(),
        shader_files,
        curvatures,
        colors,
        text: skin.and_then(|skin| ref_path(skin, "chud text")),
        crosshair_location,
    }
}

/// A colour field as red, green, blue and alpha, 0 to 1: a
/// `real_argb_color`, or an `argb_color` (Halo 3's HUD colours) read from
/// its bytes. Black where it is neither.
fn argb(root: TagStruct<'_>, name: &str) -> [f32; 4] {
    root.field(name).and_then(|field| field.value()).as_ref().and_then(color_of).unwrap_or([0.0; 4])
}

/// A colour field's value as red, green, blue and alpha, 0 to 1.
pub(crate) fn color_of(value: &TagFieldData) -> Option<[f32; 4]> {
    match value {
        TagFieldData::RealArgbColor(color) => Some([color.red, color.green, color.blue, color.alpha]),
        TagFieldData::ArgbColor(color) => {
            let byte = |shift: u32| ((color.0 >> shift) & 0xff) as f32 / 255.0;
            Some([byte(16), byte(8), byte(0), byte(24)])
        }
        _ => None,
    }
}

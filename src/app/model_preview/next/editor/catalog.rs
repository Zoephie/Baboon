//! The hierarchy's node table, per game (plan §1.6; the census trees: Halo CE
//! `haloce.md` §3.3, Halo 2 `halo2.md` §3.2, Halo 3 `halo3.md` §3.1, ODST
//! `halo3odst.md` §3.1, Reach `haloreach.md` §3.1, Halo 4 and H2AMP `halo4.md`
//! §3.2 / `halo2amp.md` §3.2). Owned by P1-D.
//!
//! One row per node: its key, the label Sapien shows, its parent's key, the
//! scenario block it lists (a field path of clean names: struct segments
//! descend, block segments iterate their elements) and what kind of node it
//! is, with the games whose Sapien shows it. Games that place a node
//! differently have a row each (Skies sits under Lighting Data in Halo 3,
//! under Scenario in ODST and Reach and under Objects in Halo 4).
//!
//! **Keys.** Halo 3, ODST and Reach keys are the four-character node tags
//! Sapien's tree builders pass (`halo3.md` §3.1 0x1400ADFA0, `halo3odst.md`
//! §3.1 0x1400BA570, `haloreach.md` §3.1 0x140169100); the reports print them
//! in brackets. Halo 4's report names its nodes but not their tags, so Halo 4
//! takes Reach's tag wherever the node is Reach's, and Halo 2 takes Halo 3's
//! (its report names only `miss`, `ligh` and `deca`). Halo CE's tree has no
//! tags at all: a CE node that is a later game's subject takes that game's
//! key, so per-node state reads alike across games. Nodes no tag is known
//! for take keys of our own that start with `_`. [`CatalogRow::sapien_key`]
//! says which keys are Sapien's (none in Halo CE). Keys are what
//! per-node state (hidden, expanded) is kept under: a key names one node per
//! game.
//!
//! **Left out:** nodes for out-of-scope tools (`play` Player simulation,
//! `pain` Zone debugger, `sapw` Single Animation Previewer, which is an
//! "open object tab" action) and Halo 4's Entities node, whose block the
//! Halo 4 scenario definition does not have. Halo 3's second patrol-point
//! tag `slpp` names no block of its own and is not listed. Nodes that only
//! switch Sapien's tool are [`NodeKind::Tool`] rows naming the card that
//! holds the tool.
//!
//! **Not decoded and so inferred** (said again at the rows): Halo CE's
//! "Fake Start Positions" as the encounter's `player starting locations`;
//! Halo CE's Units / Items / Devices folders under Objects; Halo 4's parents
//! (its report lists the nodes flat, so Reach's nesting is used).

use blam_sim::objects::object_placement::ObjectType;
use blam_tags::game::GameId;
use blam_tags::{TagBlockDefinition, TagStruct, TagStructDefinition, clean_field_name};

use blam_sim::scenario::scenario_subjects::ElementIndex;
use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_sim::scenario::scenario_subjects::SubjectSource;
use crate::app::model_preview::next::host::sidebar::{CardId, GameSet};

/// The deepest block nesting a row lists (`squads/spawn points/points`,
/// `ai user hint data/giant hints/giant sector hints`). Struct segments do
/// not count: only block segments take an index.
pub const MAX_DEPTH: usize = 3;

/// The card a tool node opens (Sapien switches its game-view tool there).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolCard {
    /// `aiob`: the AI Objectives window (C12).
    AiObjectives,
    /// `deco`, Halo CE's Detail objects: decorators and detail objects (C13).
    Decorators,
    /// `pvs!`, `pth!`, `colp`, Halo CE's Cluster properties / Palettes:
    /// clusters and structure debug (C14).
    StructureDebug,
    /// `rul!`: the world ruler (C18).
    Measure,
    /// `hehe`: the structure painter (C21).
    StructurePainter,
    /// `spwn`: the spawning profiler (C23).
    SpawningProfiler,
}

impl ToolCard {
    /// The card's id in the sidebar registry. P2 / P4 cards declare these
    /// under the same strings; until one is registered, a reveal finds
    /// nothing and the hierarchy says so in the log.
    pub const fn card(self) -> CardId {
        match self {
            ToolCard::AiObjectives => CardId("ai_objectives"),
            ToolCard::Decorators => CardId("decorators"),
            ToolCard::StructureDebug => CardId("clusters"),
            ToolCard::Measure => CardId("measure"),
            ToolCard::StructurePainter => CardId("structure_painter"),
            ToolCard::SpawningProfiler => CardId("spawning"),
        }
    }

    /// The card's title, for the hierarchy's note.
    pub const fn title(self) -> &'static str {
        match self {
            ToolCard::AiObjectives => "AI Objectives",
            ToolCard::Decorators => "Decorators & detail objects",
            ToolCard::StructureDebug => "Clusters & structure debug",
            ToolCard::Measure => "Measure",
            ToolCard::StructurePainter => "Structure painter",
            ToolCard::SpawningProfiler => "Spawning profiler",
        }
    }
}

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// A folder: children only.
    Folder,
    /// An object placement block of this type (its palette is the engine's
    /// `(block, palette)` pair for the type).
    Objects(ObjectType),
    /// A block of elements that are not object placements: markers,
    /// volumes, AI points, comments, palettes and cluster data.
    Elements,
    /// A node that switches Sapien's tool: here it opens the card. A tool
    /// row may still name a block (`aiob` lists the objectives).
    Tool(ToolCard),
}

/// One node of a game's hierarchy.
#[derive(Debug, Clone, Copy)]
pub struct CatalogRow {
    pub key: &'static str,
    pub label: &'static str,
    /// The parent's key; `None` for the root.
    pub parent: Option<&'static str>,
    /// The block the node lists, as a path of clean field names from the
    /// scenario's root (`squads/designer/cells`); `None` for a folder or a
    /// tool with no block.
    pub block: Option<&'static str>,
    pub kind: NodeKind,
    pub games: GameSet,
}

impl CatalogRow {
    /// Whether the key is a Sapien node tag rather than one of ours: never in
    /// Halo CE, whose tree has no tags; in Halo 2 and Halo 4 the later
    /// game's tag for the same node (module doc).
    #[cfg(test)]
    pub fn sapien_key(&self, game: GameId) -> bool {
        game != GameId::HaloCe && !self.key.starts_with('_')
    }

    /// The placement type the node lists, if it lists placements.
    pub fn object_type(&self) -> Option<ObjectType> {
        match self.kind {
            NodeKind::Objects(kind) => Some(kind),
            _ => None,
        }
    }
}

// The game columns, as the plan's legend reads them ("H4" is Halo 4 and
// H2AMP, whose Sapien is Halo 4's).
const ALL: GameSet = GameSet::ALL;
const CE: GameSet = GameSet::from_games(&[GameId::HaloCe]);
const H2: GameSet = GameSet::from_games(&[GameId::Halo2]);
const CE_H2: GameSet = GameSet::from_games(&[GameId::HaloCe, GameId::Halo2]);
const H2_ON: GameSet = GameSet::H2_ON;
const H3: GameSet = GameSet::from_games(&[GameId::Halo3]);
const H3_ON: GameSet = GameSet::H3_ON;
const H2_TO_OD: GameSet = GameSet::from_games(&[GameId::Halo2, GameId::Halo3, GameId::Halo3Odst]);
const H2_TO_R: GameSet = GameSet::from_games(&[GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach]);
const H3_OD: GameSet = GameSet::from_games(&[GameId::Halo3, GameId::Halo3Odst]);
const OD: GameSet = GameSet::from_games(&[GameId::Halo3Odst]);
const OD_R: GameSet = GameSet::from_games(&[GameId::Halo3Odst, GameId::HaloReach]);
const OD_ON: GameSet = GameSet::from_games(&[GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);
const R: GameSet = GameSet::from_games(&[GameId::HaloReach]);
const R_ON: GameSet = GameSet::from_games(&[GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);
const H4: GameSet = GameSet::H4;

const fn folder(key: &'static str, label: &'static str, parent: Option<&'static str>, games: GameSet) -> CatalogRow {
    CatalogRow { key, label, parent, block: None, kind: NodeKind::Folder, games }
}

const fn objects(key: &'static str, label: &'static str, parent: &'static str, block: &'static str, kind: ObjectType, games: GameSet) -> CatalogRow {
    CatalogRow { key, label, parent: Some(parent), block: Some(block), kind: NodeKind::Objects(kind), games }
}

const fn elements(key: &'static str, label: &'static str, parent: &'static str, block: &'static str, games: GameSet) -> CatalogRow {
    CatalogRow { key, label, parent: Some(parent), block: Some(block), kind: NodeKind::Elements, games }
}

const fn tool(key: &'static str, label: &'static str, parent: &'static str, block: Option<&'static str>, card: ToolCard, games: GameSet) -> CatalogRow {
    CatalogRow { key, label, parent: Some(parent), block, kind: NodeKind::Tool(card), games }
}

/// Every game's rows, in each tree's order (a node's children are its rows
/// in table order).
pub const ROWS: &[CatalogRow] = &[
    // The root: "Mission" in Halo CE and Halo 2 (`mission_folder__ctor`
    // 0x459AC0; `halo2.md` "Mission ('miss')"), "Scenario" from Halo 3.
    folder("miss", "Mission", None, CE_H2),
    folder("miss", "Scenario", None, H3_ON),
    // Objects. Halo CE's Units / Items / Devices are taken to sit under
    // Objects as they do from Halo 2 on (inferred).
    folder("obj ", "Objects", Some("miss"), ALL),
    folder("devi", "Devices", Some("obj "), ALL),
    objects("mach", "Machines", "devi", "machines", ObjectType::Machine, ALL),
    objects("ctrl", "Controls", "devi", "controls", ObjectType::Control, ALL),
    objects("_disp", "Dispensers", "devi", "dispensers", ObjectType::Dispenser, H4),
    objects("_lifi", "Light fixtures", "devi", "light fixtures", ObjectType::LightFixture, CE_H2),
    objects("term", "Terminals", "devi", "terminals", ObjectType::Terminal, H3_ON),
    objects("argd", "ARG Devices", "devi", "arg devices", ObjectType::ArgDevice, OD),
    elements("devg", "Device groups", "devi", "device groups", ALL),
    folder("item", "Items", Some("obj "), ALL),
    objects("equi", "Equipment", "item", "equipment", ObjectType::Equipment, ALL),
    objects("weap", "Weapons", "item", "weapons", ObjectType::Weapon, ALL),
    folder("unit", "Units", Some("obj "), ALL),
    objects("bipd", "Bipeds", "unit", "bipeds", ObjectType::Biped, ALL),
    objects("vehi", "Vehicles", "unit", "vehicles", ObjectType::Vehicle, ALL),
    objects("gint", "Giants", "unit", "giants", ObjectType::Giant, H3_ON),
    objects("_spwr", "Spawners", "obj ", "spawners", ObjectType::Spawner, H4),
    objects("scen", "Scenery", "obj ", "scenery", ObjectType::Scenery, ALL),
    objects("efsc", "Effect Scenery", "obj ", "effect scenery", ObjectType::EffectScenery, H3_ON),
    elements("chps", "Neuticles", "obj ", "neuticles", R_ON),
    objects("blok", "Crates", "obj ", "crates", ObjectType::Crate, H2_ON),
    objects("crea", "Creatures", "obj ", "creatures", ObjectType::Creature, H2_ON),
    objects("sscn", "Sound scenery", "obj ", "sound scenery", ObjectType::SoundScenery, ALL),
    elements("sky ", "Skies", "obj ", "skies", H4),
    // Lighting Data (Halo 2 to Reach; Halo 4's tree has none).
    folder("ldat", "Lighting Data", Some("miss"), H2_TO_R),
    elements("ligh", "Lights", "ldat", "light volumes", H2),
    elements("livl", "Lights", "ldat", "light volumes", H3_OD),
    elements("livl", "Lights DO NOT USE", "ldat", "light volumes", R),
    elements("sky ", "Skies", "ldat", "skies", H3),
    elements("sky ", "Skies", "miss", "skies", OD_R),
    // AI.
    folder("aifl", "AI", Some("miss"), ALL),
    // Halo CE's AI folder (`ai_folder__ctor` 0x4592B0). Sapien lists each
    // encounter as a node of its own; here each child block is one node over
    // every encounter's elements.
    elements("_enc", "Encounters", "aifl", "encounters", CE),
    elements("_esq", "Squads", "_enc", "encounters/squads", CE),
    elements("_emv", "Move Positions", "_esq", "encounters/squads/move positions", CE),
    elements("_est", "Starting Locations", "_esq", "encounters/squads/starting locations", CE),
    elements("_epl", "Platoons", "_enc", "encounters/platoons", CE),
    elements("_efp", "Firing Positions", "_enc", "encounters/firing positions", CE),
    // Inferred: the encounter block's only other point list.
    elements("_efk", "Fake Start Positions", "_enc", "encounters/player starting locations", CE),
    elements("_cml", "Command lists", "aifl", "command lists", CE),
    elements("_cmd", "Commands", "_cml", "command lists/commands", CE),
    elements("_cpt", "Points", "_cml", "command lists/points", CE),
    elements("_ani", "Animations", "aifl", "ai animation references", CE),
    elements("_scr", "Scripts", "aifl", "ai script references", CE),
    elements("_rec", "Recordings", "aifl", "ai recording references", CE),
    elements("_cnv", "Conversations", "aifl", "ai conversations", CE),
    elements("_cnp", "Participants", "_cnv", "ai conversations/participants", CE),
    elements("_cnl", "Lines", "_cnv", "ai conversations/lines", CE),
    // Halo 2 on.
    elements("sqgp", "Squad groups", "aifl", "squad groups", H2_ON),
    elements("sqad", "Squads", "aifl", "squads", H2_ON),
    elements("aspt", "Starting points", "sqad", "squads/starting locations", H2),
    elements("ftdf", "Fire teams", "sqad", "squads/fire-teams", H3),
    elements("aspt", "Starting points", "sqad", "squads/fire-teams/starting locations", H3),
    elements("ftpp", "Patrol Points", "sqad", "squads/fire-teams/points", H3),
    elements("ftdf", "Cells", "sqad", "squads/designer/cells", OD_ON),
    elements("clcc", "Characters", "ftdf", "squads/designer/cells/character type", OD_ON),
    elements("clwc", "Weapons", "ftdf", "squads/designer/cells/initial weapon", OD_ON),
    elements("clsc", "Secondary Weapons", "ftdf", "squads/designer/cells/initial secondary weapon", OD_ON),
    elements("clec", "Equipment", "ftdf", "squads/designer/cells/initial equipment", OD_ON),
    elements("ftpp", "Patrol Points", "ftdf", "squads/designer/cells/points", OD_ON),
    elements("sspf", "Spawn Formations", "sqad", "squads/spawn formations", OD_ON),
    elements("sspp", "Spawn Points", "sqad", "squads/spawn points", OD_ON),
    elements("sppp", "Patrol Points", "sspp", "squads/spawn points/points", OD_ON),
    elements("zone", "Zones", "aifl", "zones", H2_ON),
    elements("area", "Areas", "zone", "zones/areas", H2_ON),
    elements("frpt", "Firing positions", "zone", "zones/firing positions", H2_ON),
    elements("sqpa", "Squad patrols", "aifl", "squad patrols", OD_ON),
    elements("sqps", "Squads", "sqpa", "squad patrols/squads", OD_ON),
    // The label reads Objectives; the tag is the patrol points' (`haloreach.md` §3.1).
    elements("sqpp", "Objectives", "sqpa", "squad patrols/points", OD_ON),
    elements("sqpt", "Transitions", "sqpa", "squad patrols/transitions", OD_ON),
    elements("sptp", "Waypoints", "sqpt", "squad patrols/transitions/waypoints", OD_ON),
    elements("_ordr", "Orders", "aifl", "Orders", H2),
    elements("_trig", "Triggers", "aifl", "Triggers", H2),
    elements("_scnx", "Scenes", "aifl", "mission scenes", H2),
    folder("_refs", "References", Some("aifl"), H2),
    elements("_airc", "Recordings", "_refs", "ai recording references", H2),
    tool("aiob", "Objectives", "aifl", Some("ai objectives"), ToolCard::AiObjectives, H3_ON),
    elements("tsk0", "Objectives", "aiob", "ai objectives/tasks", R),
    elements("fcue", "Cues", "aifl", "full cues", R_ON),
    elements("qcue", "Quick Cues", "aifl", "quick cues", R_ON),
    elements("prfr", "Thespian", "aifl", "thespian", R_ON),
    elements("prfa", "Actors", "prfr", "thespian/Actors", R_ON),
    elements("prfl", "Lines", "prfr", "thespian/Lines", R_ON),
    elements("ptsk", "Tasks", "prfr", "thespian/tasks", R_ON),
    elements("_pupt", "Puppeteer", "aifl", "puppetShows", H4),
    elements("cssc", "Script data", "aifl", "scripting data", H2_ON),
    elements("csps", "Point sets", "cssc", "scripting data/point sets", H2_ON),
    elements("cspt", "Points", "csps", "scripting data/point sets/points", H2_ON),
    elements("_anpt", "Animation Points", "aifl", "scripting data/animation points", H4),
    // Halo 2's hints sit in its pathfinding data.
    elements("_pfdt", "Pathfinding data", "aifl", "ai pathfinding data", H2),
    elements("ptht", "Hints", "_pfdt", "ai pathfinding data/user-placed hints", H2),
    elements("well", "Well hints", "ptht", "ai pathfinding data/user-placed hints/well hints", H2),
    elements("jmht", "Jump hints", "ptht", "ai pathfinding data/user-placed hints/jump hints", H2),
    elements("clht", "Climb hints", "ptht", "ai pathfinding data/user-placed hints/climb hints", H2),
    elements("fly!", "Flight hints", "ptht", "ai pathfinding data/user-placed hints/flight hints", H2),
    elements("ptht", "Hints", "aifl", "ai user hint data", H3_ON),
    elements("well", "Well hints", "ptht", "ai user hint data/well hints", H3_ON),
    elements("jmht", "Jump hints", "ptht", "ai user hint data/jump hints", H3_ON),
    elements("clht", "Climb hints", "ptht", "ai user hint data/climb hints", H3_ON),
    elements("fly!", "Flight hints", "ptht", "ai user hint data/flight hints", H3_ON),
    elements("vaht", "Volume Avoidance hints", "ptht", "ai user hint data/volume avoidance hints", R_ON),
    elements("lame", "Cookie Cutters", "ptht", "ai user hint data/cookie cutters", H3_ON),
    elements("_nmsh", "NavMesh Area Settings", "ptht", "ai user hint data/navmesh areas", H4),
    elements("spli", "Spline Hints", "ptht", "ai user hint data/spline hints", R_ON),
    elements("sppt", "Points", "spli", "ai user hint data/spline hints/control points", R_ON),
    elements("fohi", "Flood hints", "ptht", "ai user hint data/flood hints", H3_ON),
    elements("fsec", "Flood sector hints", "fohi", "ai user hint data/flood hints/flood sector hints", H3_ON),
    elements("gihi", "Giant hints", "ptht", "ai user hint data/giant hints", H3_ON),
    elements("gsec", "Giant sector hints", "gihi", "ai user hint data/giant hints/giant sector hints", H3_ON),
    elements("grlh", "Giant rail hints", "gihi", "ai user hint data/giant hints/giant rail hints", H3_ON),
    elements("flok", "Flocks", "aifl", "flocks", H2_ON),
    elements("flsr", "Sources", "flok", "flocks/sources", H2_ON),
    elements("flsn", "Sinks", "flok", "flocks/sinks", H2_TO_OD),
    elements("flsn", "Destinations", "flok", "flocks/destinations", R_ON),
    // Halo CE keeps player starts and comments at the root.
    elements("pstp", "Player starting points", "miss", "player starting locations", CE),
    elements("/**/", "Comments", "miss", "comments", CE),
    // Game data (Halo CE 0x458740).
    folder("gdat", "Game data", Some("miss"), CE),
    folder("gdat", "Game Data", Some("miss"), H2_ON),
    elements("pstp", "Player starting points", "gdat", "player starting locations", H2_ON),
    elements("spdt", "Spawn data", "gdat", "spawn data", H2_ON),
    // The two zone tags are crossed in Sapien (`halo3odst.md` §3.1); kept as it has them.
    elements("ispz", "Respawn zones", "spdt", "spawn data/static respawn zones", H2_TO_OD),
    elements("rspz", "Initial spawn zones", "spdt", "spawn data/static initial spawn zones", H2_TO_OD),
    elements("trvl", "Trigger Volumes", "gdat", "trigger volumes", ALL),
    elements("nlvs", "Named Location Volumes", "gdat", "named location volumes", R_ON),
    elements("_rcan", "Recorded animations", "gdat", "recorded animations", CE),
    elements("_rcan", "Recordings", "gdat", "recorded animations", H2),
    elements("cflg", "Flags", "gdat", "cutscene flags", ALL),
    elements("cmpt", "Camera points", "gdat", "cutscene camera points", ALL),
    elements("chap", "Chapter titles", "gdat", "cutscene titles", ALL),
    elements("snxx", "Cinematics", "gdat", "cinematics", R_ON),
    elements("_ntfl", "Netgame flags", "gdat", "netgame flags", CE_H2),
    elements("_nteq", "Netgame equipment", "gdat", "netgame equipment", CE_H2),
    elements("stpr", "Starting profiles", "gdat", "player starting profile", ALL),
    elements("decl", "Decals", "gdat", "decals", CE),
    elements("deca", "Decals", "gdat", "decals", H2),
    elements("decl", "Decals", "gdat", "decals", H3_ON),
    elements("/**/", "Comment flags", "gdat", "comments", H2_ON),
    elements("_unrc", "Unit Recordings", "gdat", "Unit Recordings", H4),
    elements("_drop", "Random ordnance drop sets", "gdat", "Drop sets", H4),
    folder("barf", "Caching/Zones/Resources", Some("miss"), H3_ON),
    elements("zon+", "Designer zones", "barf", "designer zones", H3_ON),
    // Halo CE's structure-side folders: their data is the BSP's, so they
    // open the cards that show it.
    tool("_dobj", "Detail objects", "miss", None, ToolCard::Decorators, CE),
    tool("_cprp", "Cluster properties", "miss", None, ToolCard::StructureDebug, CE),
    tool("_cpal", "Palettes", "miss", None, ToolCard::StructureDebug, CE),
    // Structure Data (Halo 2 shows it only while a BSP is loaded).
    folder("stru", "Structure Data", Some("miss"), H2_ON),
    folder("clpl", "Cluster palettes", Some("stru"), H2_ON),
    elements("acou", "Background sound", "clpl", "background sound palette", H2),
    elements("acou", "Acoustics", "clpl", "acoustics palette", H3_ON),
    elements("_snde", "Sound environment", "clpl", "sound environment palette", H2),
    elements("wtrp", "Weather", "clpl", "weather palette", H2_TO_R),
    elements("atmp", "Atmospheric fog", "clpl", "atmospheric fog palette", H2),
    elements("atmp", "Atmosphere", "clpl", "atmosphere", H3_ON),
    elements("cfxp", "CameraFX", "clpl", "camera fx palette", H3_ON),
    folder("clpt", "Cluster Points", Some("stru"), H2_ON),
    elements("acpt", "Background sound", "clpt", "scenario cluster data/background sounds", H2),
    elements("acpt", "Acoustics", "clpt", "scenario cluster data/acoustics", H3_ON),
    elements("_snpt", "Sound environment", "clpt", "scenario cluster data/sound environments", H2),
    elements("wtpt", "Weather", "clpt", "scenario cluster data/weather properties", H2_TO_OD),
    elements("atm!", "Atmospheric fog", "clpt", "scenario cluster data/atmospheric fog properties", H2),
    elements("atm!", "Atmosphere", "clpt", "scenario cluster data/atmospheric properties", H3_ON),
    elements("cfx!", "CameraFX", "clpt", "scenario cluster data/camera fx properties", H3_ON),
    folder("_shlg", "Spherical harmonic lighting", Some("stru"), H2),
    elements("_shpt", "Lighting points", "_shlg", "structure bsp lighting/lighting points", H2),
    elements("asct", "Acoustic Sectors", "stru", "acoustic sectors", R_ON),
    elements("atrn", "Acoustic Transitions", "stru", "acoustic transitions", R_ON),
    elements("wdmp", "Weather Dumplings", "stru", "weather dumplings", R),
    elements("atdm", "Atmosphere Dumplings", "stru", "atmosphere dumplings", R_ON),
    tool("deco", "Decorator brush", "stru", None, ToolCard::Decorators, H2_ON),
    elements("dcpl", "Decorator palette", "stru", "decorators/palette", H3),
    elements("dcst", "Decorator sets", "stru", "decorators/sets", H3),
    elements("dcpl", "Decorator palette", "deco", "decorators/palette", OD_ON),
    elements("dcst", "Decorator sets", "deco", "decorators/sets", OD_ON),
    elements("decs", "Decorators", "dcst", "decorators/sets/placements", R_ON),
    elements("cube", "Cubemaps", "stru", "cubemaps", H3_ON),
    elements("cupt", "Reference Points", "cube", "cubemaps/reference points", R_ON),
    elements("airp", "Airprobes", "stru", "airprobes", H3_ON),
    tool("pvs!", "PVS debug", "stru", None, ToolCard::StructureDebug, H2_ON),
    tool("colp", "Collision planes", "stru", None, ToolCard::StructureDebug, H2_ON),
    tool("hehe", "Structure painter", "stru", None, ToolCard::StructurePainter, H3_ON),
    tool("pth!", "Pathfinding debug", "stru", None, ToolCard::StructureDebug, H2_ON),
    tool("rul!", "World ruler", "stru", None, ToolCard::Measure, H2_ON),
    tool("spwn", "Spawning Profiler Visualizer", "stru", None, ToolCard::SpawningProfiler, R_ON),
];

/// `game`'s rows, in table order.
pub fn rows(game: GameId) -> impl Iterator<Item = &'static CatalogRow> {
    ROWS.iter().filter(move |row| row.games.contains(game))
}

/// `game`'s row for `key`.
pub fn row(game: GameId, key: &str) -> Option<&'static CatalogRow> {
    rows(game).find(|row| row.key == key)
}

/// `game`'s root row.
pub fn root(game: GameId) -> Option<&'static CatalogRow> {
    rows(game).find(|row| row.parent.is_none())
}

/// The children of `key` in `game`, in table order.
pub fn children(game: GameId, key: &str) -> impl Iterator<Item = &'static CatalogRow> + '_ {
    rows(game).filter(move |row| row.parent == Some(key))
}

/// Whether `key` is `ancestor` or lies under it in `game`'s tree.
pub fn is_under(game: GameId, key: &str, ancestor: &str) -> bool {
    let mut at = Some(key);
    // A row's parent is always an earlier key; the bound guards a table
    // with a cycle, which a test rules out.
    for _ in 0..ROWS.len() {
        let Some(current) = at else { return false };
        if current == ancestor {
            return true;
        }
        at = row(game, current).and_then(|row| row.parent);
    }
    false
}

/// The block `path` names under the struct definition `root`, walked as the
/// tag API walks a field path: each segment is a field of the struct in
/// hand, by clean name; a struct segment descends into the struct, a block
/// segment into its element struct; the last segment must be a block.
pub fn resolve_block<'a>(root: TagStructDefinition<'a>, path: &str) -> Option<TagBlockDefinition<'a>> {
    let mut at = root;
    let mut segments = path.split('/').peekable();
    while let Some(segment) = segments.next() {
        let field = at.fields().find(|field| clean_field_name(field.name()) == segment)?;
        let last = segments.peek().is_none();
        if let Some(block) = field.as_block() {
            if last {
                return Some(block);
            }
            at = block.struct_definition();
        } else {
            let inner = field.as_struct()?;
            if last {
                return None;
            }
            at = inner;
        }
    }
    None
}

/// Whether `row` lists a block that `root` (a scenario's root struct
/// definition) has: true for a row with no block.
#[cfg(test)]
pub fn row_resolves(root: TagStructDefinition<'_>, row: &CatalogRow) -> bool {
    row.block.is_none_or(|path| resolve_block(root, path).is_some())
}

/// Where one element sits: its index in each block segment of its row's
/// path, outermost first (`squads[3]/designer/cells[1]` is `[3, 1]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct ElementPath {
    pub indices: [u32; MAX_DEPTH],
    pub depth: u8,
}

impl ElementPath {
    /// A top-level block's element `index`.
    pub fn top(index: u32) -> Self {
        ElementPath { indices: [index, 0, 0], depth: 1 }
    }

    /// The indices in use.
    pub fn as_slice(&self) -> &[u32] {
        &self.indices[..usize::from(self.depth).min(MAX_DEPTH)]
    }

}

/// Call `f` with every element of the block at `path` under `root` (a
/// scenario's root struct), outer elements first: the elements of a nested
/// block under every element of its parents. Returns false when the path
/// does not resolve against the elements walked (a segment that is neither a
/// struct nor a block, or deeper than [`MAX_DEPTH`] blocks); an empty parent
/// block walks nothing and still returns true, so resolution is
/// [`resolve_block`]'s job.
pub fn for_each_element<'a>(root: TagStruct<'a>, path: &str, mut f: impl FnMut(ElementPath, TagStruct<'a>)) -> bool {
    let segments: Vec<&str> = path.split('/').collect();
    walk_elements(root, &segments, ElementPath::default(), &mut f)
}

fn walk_elements<'a>(at: TagStruct<'a>, segments: &[&str], position: ElementPath, f: &mut dyn FnMut(ElementPath, TagStruct<'a>)) -> bool {
    let Some((segment, rest)) = segments.split_first() else { return false };
    let Some(field) = at.field(segment) else { return false };
    if let Some(inner) = field.as_struct() {
        return !rest.is_empty() && walk_elements(inner, rest, position, f);
    }
    let Some(block) = field.as_block() else { return false };
    let depth = usize::from(position.depth);
    if depth >= MAX_DEPTH {
        return false;
    }
    for (index, element) in block.iter().enumerate() {
        let mut next = position;
        next.indices[depth] = index as u32;
        next.depth = position.depth + 1;
        if rest.is_empty() {
            f(next, element);
        } else if !walk_elements(element, rest, next, f) {
            return false;
        }
    }
    true
}

/// How many elements the block at `path` holds under `root`, summed over
/// every element of its parent blocks; `None` when the path does not
/// resolve in the tag's definitions.
pub fn count(root: TagStruct<'_>, path: &str) -> Option<usize> {
    resolve_block(root.definition(), path)?;
    let mut n = 0;
    for_each_element(root, path, |_, _| n += 1).then_some(n)
}

/// The element at `position` in the block at `path`, if it is there.
#[cfg(test)]
pub fn element_at<'a>(root: TagStruct<'a>, path: &str, position: &ElementPath) -> Option<TagStruct<'a>> {
    let (block_path, index) = element_block_path(root, path, position)?;
    root.field_path(&block_path)?.as_block()?.element(index)
}

/// The concrete field path of the block holding the element at `position`
/// (`squads[3]/designer/cells`) and the element's index in it, for the tag
/// API and the element labeller.
pub fn element_block_path(root: TagStruct<'_>, path: &str, position: &ElementPath) -> Option<(String, usize)> {
    use std::fmt::Write as _;
    let indices = position.as_slice();
    let (&last, outer) = indices.split_last()?;
    let mut at = root;
    let mut concrete = String::new();
    let mut taken = 0;
    let segments: Vec<&str> = path.split('/').collect();
    let (&final_segment, leading) = segments.split_last()?;
    for segment in leading {
        let field = at.field(segment)?;
        if !concrete.is_empty() {
            concrete.push('/');
        }
        if let Some(inner) = field.as_struct() {
            concrete.push_str(segment);
            at = inner;
        } else {
            let block = field.as_block()?;
            let index = *outer.get(taken)?;
            taken += 1;
            let _ = write!(concrete, "{segment}[{index}]");
            at = block.element(index as usize)?;
        }
    }
    if taken != outer.len() {
        return None;
    }
    at.field(final_segment)?.as_block()?;
    if !concrete.is_empty() {
        concrete.push('/');
    }
    concrete.push_str(final_segment);
    Some((concrete, last as usize))
}

/// `game`'s row listing the placements of `kind`.
pub fn object_row(game: GameId, kind: ObjectType) -> Option<&'static CatalogRow> {
    rows(game).find(|row| row.object_type() == Some(kind))
}

/// The row a subject is listed under: its type's row for a placement, the
/// row whose engine block ([`engine_subject`]) is its block for an element.
/// A cluster has none.
pub fn row_of_subject(game: GameId, subject: &SubjectRef) -> Option<&'static CatalogRow> {
    match *subject {
        SubjectRef::Placement { kind, .. } => object_row(game, kind),
        SubjectRef::Element { block, .. } => rows(game).find(|row| engine_subject(game, row) == Some(block)),
        SubjectRef::Cluster { .. } => None,
    }
}

impl ElementPath {
    /// From the engine's per-hop index; `None` past [`MAX_DEPTH`] hops.
    pub fn of_index(index: &ElementIndex) -> Option<ElementPath> {
        let hops = index.as_slice();
        if hops.is_empty() || hops.len() > MAX_DEPTH {
            return None;
        }
        let mut path = ElementPath { depth: hops.len() as u8, ..ElementPath::default() };
        path.indices[..hops.len()].copy_from_slice(hops);
        Some(path)
    }

    /// As the engine's per-hop index.
    pub fn as_index(&self) -> ElementIndex {
        ElementIndex::new(self.as_slice())
    }
}

/// Where a scenario-owned subject is in the document: the concrete path of
/// its block (`squads[3]/designer/cells`) and its index there. `None` for a
/// merged subject (it lives in another tag), a cluster, or one no longer in
/// the document.
pub fn locate(root: TagStruct<'_>, game: GameId, subject: &SubjectRef) -> Option<(String, usize)> {
    let row = row_of_subject(game, subject)?;
    let path = row.block?;
    let position = match *subject {
        SubjectRef::Placement { source: SubjectSource::Scenario, block_index, .. } => ElementPath::top(block_index),
        SubjectRef::Element { source: SubjectSource::Scenario, index, .. } => ElementPath::of_index(&index)?,
        _ => return None,
    };
    // The element itself must still be there (not only its parents).
    let (block_path, index) = element_block_path(root, path, &position)?;
    root.field_path(&block_path)?.as_block()?.element(index)?;
    Some((block_path, index))
}

/// The subject of the scenario-owned element at `position` of `row`: a
/// placement by its own index, an element by its index per block hop. Rows
/// the engine's subject table does not read (folders, squads, zones, hints,
/// palettes …) have no subject: they list, but select nothing.
pub fn subject_of(game: GameId, row: &CatalogRow, position: &ElementPath) -> Option<SubjectRef> {
    let block = engine_subject(game, row)?;
    Some(SubjectRef::element(SubjectSource::Scenario, block, position.as_index()))
}

/// The engine subject table's block (P1-E, `scenario_subjects`) a row lists,
/// for the rows the table reads (markers, volumes, AI points, placements).
pub fn engine_subject(game: GameId, row: &CatalogRow) -> Option<SubjectBlockId> {
    if let NodeKind::Objects(kind) = row.kind {
        return Some(SubjectBlockId::Object(kind));
    }
    let reach_on = matches!(game, GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp);
    Some(match row.key {
        "ligh" | "livl" => SubjectBlockId::LightVolume,
        "decl" | "deca" => SubjectBlockId::Decal,
        "pstp" => SubjectBlockId::PlayerStartingLocation,
        "_ntfl" => SubjectBlockId::NetgameFlag,
        "_nteq" => SubjectBlockId::NetgameEquipment,
        "trvl" => SubjectBlockId::TriggerVolume,
        "cflg" => SubjectBlockId::CutsceneFlag,
        "cmpt" => SubjectBlockId::CutsceneCameraPoint,
        "/**/" => SubjectBlockId::Comment,
        "_est" => SubjectBlockId::EncounterSquadStartingLocation,
        "_emv" => SubjectBlockId::EncounterSquadMovePosition,
        "_efp" => SubjectBlockId::EncounterFiringPosition,
        "_efk" => SubjectBlockId::EncounterPlayerStartingLocation,
        "_cpt" => SubjectBlockId::CommandListPoint,
        "aspt" => SubjectBlockId::SquadStartingLocation,
        "sspp" => SubjectBlockId::SquadSpawnPoint,
        "sspf" => SubjectBlockId::SquadSpawnFormation,
        "frpt" => SubjectBlockId::FiringPosition,
        "cspt" => SubjectBlockId::ScriptPoint,
        "ispz" => SubjectBlockId::StaticRespawnZone,
        "rspz" => SubjectBlockId::StaticInitialSpawnZone,
        "flsr" => SubjectBlockId::FlockSource,
        "flsn" if reach_on => SubjectBlockId::FlockDestination,
        "flsn" => SubjectBlockId::FlockSink,
        "cube" => SubjectBlockId::Cubemap,
        "airp" => SubjectBlockId::Airprobe,
        "decs" => SubjectBlockId::DecoratorPlacement,
        "nlvs" => SubjectBlockId::NamedLocationVolume,
        "asct" => SubjectBlockId::AcousticSector,
        "atdm" => SubjectBlockId::AtmosphereDumpling,
        "wdmp" => SubjectBlockId::WeatherDumpling,
        _ => return None,
    })
}

/// The placement types under the hidden nodes: a type is hidden when its
/// row, or any row above it, is in `hidden`.
pub fn hidden_object_types<'k, I: IntoIterator<Item = &'k str> + Clone>(game: GameId, hidden: &I) -> Vec<ObjectType> {
    rows(game)
        .filter_map(|row| row.object_type().map(|kind| (row.key, kind)))
        .filter(|(key, _)| hidden.clone().into_iter().any(|h| is_under(game, key, h)))
        .map(|(_, kind)| kind)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::TagFile;
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    /// The games with a Sapien, and so a hierarchy.
    const GAMES: [GameId; 7] =
        [GameId::HaloCe, GameId::Halo2, GameId::Halo2Amp, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4];

    fn definitions_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions")
    }

    /// A fresh scenario of `game`, built from its definitions: its layout is
    /// the definition the rows must resolve in.
    fn fresh_scenario(game: GameId) -> TagFile {
        let schema = definitions_root().join(game.as_str()).join("scenario.json");
        TagFile::new(&schema).unwrap_or_else(|error| panic!("{}: {error}", schema.display()))
    }

    #[test]
    fn every_row_resolves_to_a_block_in_its_games_scenario_definition() {
        for game in GAMES {
            let tag = fresh_scenario(game);
            let definition = tag.definitions().root_struct();
            let mut resolved = 0;
            for row in rows(game) {
                let Some(path) = row.block else { continue };
                assert!(resolve_block(definition, path).is_some(), "{game:?} row {:?} ({}): `{path}` is not a block", row.key, row.label);
                resolved += 1;
            }
            println!("{game:?}: {resolved} rows resolve, {} nodes", rows(game).count());
            assert!(resolved > 20, "{game:?}: only {resolved} rows with a block");
        }
    }

    #[test]
    fn a_row_for_another_games_block_does_not_resolve() {
        // Halo 4's Dispensers on a Halo 3 scenario, and the control: on Halo 4's.
        let dispensers = ROWS.iter().find(|row| row.key == "_disp").expect("the Dispensers row");
        let h3 = fresh_scenario(GameId::Halo3);
        assert!(!row_resolves(h3.definitions().root_struct(), dispensers), "Halo 3 has no dispensers block");
        let h4 = fresh_scenario(GameId::Halo4);
        assert!(row_resolves(h4.definitions().root_struct(), dispensers));
        // ODST's cells sit in the squad's `designer` struct; Halo 3's squads have none.
        let cells = ROWS.iter().find(|row| row.block == Some("squads/designer/cells")).expect("the cells row");
        assert!(!row_resolves(h3.definitions().root_struct(), cells));
        assert!(row_resolves(fresh_scenario(GameId::Halo3Odst).definitions().root_struct(), cells));
        // A misspelt segment fails, a struct as the last segment fails.
        let root = h3.definitions().root_struct();
        assert!(resolve_block(root, "sceneryy").is_none());
        assert!(resolve_block(root, "scenery").is_some());
        assert!(resolve_block(root, "scenery/object data").is_none(), "a struct is not a block");
    }

    #[test]
    fn each_game_has_one_root_and_unique_keys_whose_parents_come_first() {
        for game in GAMES {
            let roots: Vec<_> = rows(game).filter(|row| row.parent.is_none()).collect();
            assert_eq!(roots.len(), 1, "{game:?}: one root");
            let mut seen = HashSet::new();
            for row in rows(game) {
                if let Some(parent) = row.parent {
                    assert!(seen.contains(parent), "{game:?}: {:?}'s parent {parent:?} is not an earlier row", row.key);
                }
                assert!(seen.insert(row.key), "{game:?}: key {:?} twice", row.key);
                if row.sapien_key(game) {
                    assert_eq!(row.key.len(), 4, "{game:?}: Sapien's tags are four characters: {:?}", row.key);
                }
                match row.kind {
                    NodeKind::Folder => assert!(row.block.is_none(), "{:?}", row.key),
                    NodeKind::Objects(_) | NodeKind::Elements => assert!(row.block.is_some(), "{:?}", row.key),
                    NodeKind::Tool(_) => {}
                }
                if let Some(path) = row.block {
                    let blocks = path.split('/').count();
                    assert!(blocks <= MAX_DEPTH + 1, "{:?}: {path}", row.key);
                }
            }
        }
    }

    #[test]
    fn games_place_skies_and_lights_as_their_sapien_does() {
        assert_eq!(row(GameId::Halo3, "sky ").and_then(|r| r.parent), Some("ldat"));
        assert_eq!(row(GameId::Halo3Odst, "sky ").and_then(|r| r.parent), Some("miss"));
        assert_eq!(row(GameId::HaloReach, "sky ").and_then(|r| r.parent), Some("miss"));
        assert_eq!(row(GameId::Halo4, "sky ").and_then(|r| r.parent), Some("obj "));
        assert_eq!(row(GameId::Halo2Amp, "sky ").and_then(|r| r.parent), Some("obj "));
        assert!(row(GameId::Halo4, "ldat").is_none(), "Halo 4's tree has no Lighting Data");
        assert!(row(GameId::HaloCe, "sky ").is_none());
        // Every game but CE and Halo 4 lists object types only it has.
        assert!(row(GameId::Halo3Odst, "argd").is_some());
        assert!(row(GameId::Halo3, "argd").is_none());
        assert!(rows(GameId::HaloCe).all(|row| !row.sapien_key(GameId::HaloCe)), "Halo CE's tree has no tags");
        assert!(row(GameId::Halo3, "scen").is_some_and(|row| row.sapien_key(GameId::Halo3)));
    }

    #[test]
    fn hiding_a_folder_hides_every_type_under_it_and_nothing_else() {
        let game = GameId::Halo3;
        let units = hidden_object_types(game, &["unit"]);
        assert_eq!(units, [ObjectType::Biped, ObjectType::Vehicle, ObjectType::Giant]);
        let all = hidden_object_types(game, &["obj "]);
        assert_eq!(all.len(), rows(game).filter(|row| row.object_type().is_some()).count());
        // The control: hiding a node with no objects under it hides none, and
        // nothing hidden hides nothing.
        assert!(hidden_object_types(game, &["aifl"]).is_empty());
        assert!(hidden_object_types(game, &std::iter::empty::<&str>()).is_empty());
    }

    #[test]
    fn nested_elements_are_counted_and_addressed_under_every_parent() {
        // A fresh Halo 3 scenario with two squads: two fire teams in the
        // first, one in the second; three starting locations in all.
        let mut tag = fresh_scenario(GameId::Halo3);
        {
            let mut root = tag.root_mut();
            let mut squads = root.field_path_mut("squads").expect("squads");
            let mut squads = squads.as_block_mut().expect("a block");
            squads.add_element();
            squads.add_element();
        }
        for (squad, teams) in [(0, 2), (1, 1)] {
            let mut root = tag.root_mut();
            let mut field = root.field_path_mut(&format!("squads[{squad}]/fire-teams")).expect("fire teams");
            let mut block = field.as_block_mut().expect("a block");
            for _ in 0..teams {
                block.add_element();
            }
        }
        {
            let mut root = tag.root_mut();
            let mut field = root.field_path_mut("squads[0]/fire-teams[1]/starting locations").expect("starting locations");
            let mut block = field.as_block_mut().expect("a block");
            block.add_element();
            block.add_element();
            block.add_element();
        }
        let root = tag.root();
        assert_eq!(count(root, "squads"), Some(2));
        assert_eq!(count(root, "squads/fire-teams"), Some(3));
        assert_eq!(count(root, "squads/fire-teams/starting locations"), Some(3));
        assert_eq!(count(root, "squads/fire-teams/points"), Some(0));
        assert_eq!(count(root, "squads/no such block"), None, "the control: an unknown block counts as unresolved, not zero");
        let mut seen = Vec::new();
        for_each_element(root, "squads/fire-teams", |position, _| seen.push(position.as_slice().to_vec()));
        assert_eq!(seen, [vec![0u32, 0], vec![0, 1], vec![1, 0]]);
        let position = ElementPath { indices: [0, 1, 2], depth: 3 };
        assert_eq!(
            element_block_path(root, "squads/fire-teams/starting locations", &position),
            Some(("squads[0]/fire-teams[1]/starting locations".to_owned(), 2))
        );
        assert!(element_at(root, "squads/fire-teams/starting locations", &position).is_some());
        // The control: the second squad's team has no starting locations.
        let missing = ElementPath { indices: [1, 0, 0], depth: 3 };
        assert!(element_at(root, "squads/fire-teams/starting locations", &missing).is_none());
    }

    #[test]
    fn struct_segments_take_no_index() {
        let mut tag = fresh_scenario(GameId::Halo3Odst);
        {
            let mut root = tag.root_mut();
            let mut field = root.field_path_mut("squads").expect("squads");
            field.as_block_mut().expect("a block").add_element();
        }
        {
            let mut root = tag.root_mut();
            let mut field = root.field_path_mut("squads[0]/designer/cells").expect("cells");
            field.as_block_mut().expect("a block").add_element();
        }
        let root = tag.root();
        assert_eq!(count(root, "squads/designer/cells"), Some(1));
        let position = ElementPath { indices: [0, 0, 0], depth: 2 };
        assert_eq!(element_block_path(root, "squads/designer/cells", &position), Some(("squads[0]/designer/cells".to_owned(), 0)));
    }
}

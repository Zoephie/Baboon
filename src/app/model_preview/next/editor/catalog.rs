//! The hierarchy's node table, per game, after each game's Sapien.
//!
//! One row per node: its key, the label Sapien shows, its parent's key and
//! what kind of node it is, with the games whose Sapien shows it. Games that
//! place a node differently have a row each (Skies sits under Lighting Data
//! in Halo 3, under Scenario in ODST and Reach and under Objects in Halo 4).
//!
//! **What a node lists.** A node whose elements can be selected names their
//! [`SubjectBlockId`]; where they are stored, their palette and their fields
//! are in the engine's table (`scenario_subjects`), and nowhere else. The
//! other nodes that list something (squads, zones, hints, palettes) name
//! their block here ([`CatalogRow::block`]): they list, but select nothing.
//!
//! **Keys.** Halo 3, ODST and Reach keys are the four-character node tags
//! Sapien's tree builders pass (Halo 3 0x1400ADFA0, ODST 0x1400BA570, Reach
//! 0x140169100). Halo 4 takes Reach's tag wherever the node is Reach's, and
//! Halo 2 takes Halo 3's (of its own only `miss`, `ligh` and `deca` are
//! known). Halo CE's tree has no tags at all: a CE node that is a later
//! game's subject takes that game's key, so per-node state reads alike across
//! games. Nodes no tag is known for take keys of our own that start with `_`.
//! Keys are what per-node state (hidden, expanded) is kept under: a key names
//! one node per game.
//!
//! **Left out:** the nodes that only switch Sapien to a tool Baboon does not
//! have (`play` Player simulation, `pain` Zone debugger, `sapw` Single
//! Animation Previewer, `hehe` Structure painter, `spwn` Spawning Profiler
//! Visualizer, Halo CE's Detail objects, and the decorator brush where nothing
//! is under it), and Halo 4's Entities node, whose block the Halo 4 scenario
//! definition does not have. Halo 3's second patrol-point tag `slpp` names no
//! block of its own and is not listed. Nodes that switch to a tool that has a
//! card here are [`NodeKind::Tool`] rows naming the card.
//!
//! **Not decoded and so inferred** (said again at the rows): Halo CE's
//! "Fake Start Positions" as the encounter's `player starting locations`;
//! Halo CE's Units / Items / Devices folders under Objects; Halo 4's parents
//! (Reach's nesting is used).

use std::borrow::Cow;
use std::fmt::Write as _;

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario_subjects::{self, ElementIndex, SubjectBlockId, SubjectRef};
use blam_tags::TagStruct;
use blam_tags::game::{GameId, GameSet};

use crate::app::model_preview::next::host::sidebar::CardId;

/// The card a tool node opens (Sapien switches its game-view tool there).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolCard {
    /// `aiob`: the AI Objectives window.
    AiObjectives,
    /// `pvs!`, `pth!`, `colp`, Halo CE's Cluster properties and Palettes:
    /// clusters and structure debug.
    StructureDebug,
    /// `rul!`: the world ruler.
    Measure,
}

impl ToolCard {
    /// The card's id in the sidebar registry.
    pub const fn card(self) -> CardId {
        match self {
            ToolCard::AiObjectives => CardId("ai_objectives"),
            ToolCard::StructureDebug => CardId("clusters"),
            ToolCard::Measure => CardId("measure"),
        }
    }

    /// The card's title, for the hierarchy's note.
    pub const fn title(self) -> &'static str {
        match self {
            ToolCard::AiObjectives => "AI Objectives",
            ToolCard::StructureDebug => "Clusters & structure debug",
            ToolCard::Measure => "Measure",
        }
    }
}

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// A folder: children only.
    Folder,
    /// The object placements of this type.
    Objects(ObjectType),
    /// Elements that are not object placements: markers, volumes, AI points,
    /// comments, palettes and cluster data.
    Elements,
    /// A node that switches Sapien's tool: here it opens the card. A tool
    /// row may still name a block (`aiob` lists the objectives).
    Tool(ToolCard),
}

#[derive(Debug, Clone, Copy)]
enum UnselectableBlock {
    Path(&'static str),
    Subject(SubjectBlockId),
}

/// One node of a game's hierarchy.
#[derive(Debug, Clone, Copy)]
pub struct CatalogRow {
    pub key: &'static str,
    pub label: &'static str,
    /// The parent's key; `None` for the root.
    pub parent: Option<&'static str>,
    /// What the node lists, where it can be selected.
    pub subject: Option<SubjectBlockId>,
    /// The block of a node whose elements cannot: a path of clean field names
    /// from the scenario's root (`squads/designer/cells`).
    unselectable: Option<UnselectableBlock>,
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
            NodeKind::Folder | NodeKind::Elements | NodeKind::Tool(_) => None,
        }
    }

    /// The block the node lists in `game`, as a path of clean field names from
    /// the scenario's root: struct segments descend, block segments iterate
    /// their elements. `None` for a folder and for a tool without a block.
    pub fn block(&self, game: GameId) -> Option<Cow<'static, str>> {
        let subject = match self.unselectable {
            Some(UnselectableBlock::Path(path)) => return Some(Cow::Borrowed(path)),
            Some(UnselectableBlock::Subject(subject)) => Some(subject),
            None => self.subject,
        };
        match subject {
            Some(id) => scenario_subjects::row(game, id).map(|row| match row.block {
                [only] => Cow::Borrowed(*only),
                hops => Cow::Owned(hops.join("/")),
            }),
            None => None,
        }
    }
}

// The game columns ("H4" is Halo 4 and Halo 2 Anniversary, whose Sapien is
// Halo 4's).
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
    CatalogRow { key, label, parent, subject: None, unselectable: None, kind: NodeKind::Folder, games }
}

const fn objects(key: &'static str, label: &'static str, parent: &'static str, kind: ObjectType, games: GameSet) -> CatalogRow {
    CatalogRow { key, label, parent: Some(parent), subject: Some(SubjectBlockId::Object(kind)), unselectable: None, kind: NodeKind::Objects(kind), games }
}

const fn subjects(key: &'static str, label: &'static str, parent: &'static str, id: SubjectBlockId, games: GameSet) -> CatalogRow {
    CatalogRow { key, label, parent: Some(parent), subject: Some(id), unselectable: None, kind: NodeKind::Elements, games }
}

const fn elements(key: &'static str, label: &'static str, parent: &'static str, block: &'static str, games: GameSet) -> CatalogRow {
    CatalogRow { key, label, parent: Some(parent), subject: None, unselectable: Some(UnselectableBlock::Path(block)), kind: NodeKind::Elements, games }
}

const fn tool(key: &'static str, label: &'static str, parent: &'static str, block: Option<&'static str>, card: ToolCard, games: GameSet) -> CatalogRow {
    let unselectable = match block {
        Some(path) => Some(UnselectableBlock::Path(path)),
        None => None,
    };
    CatalogRow { key, label, parent: Some(parent), subject: None, unselectable, kind: NodeKind::Tool(card), games }
}

/// Every game's rows, in each tree's order (a node's children are its rows
/// in table order).
pub const ROWS: &[CatalogRow] = &[
    // The root: "Mission" in Halo CE and Halo 2 (`mission_folder__ctor`
    // 0x459AC0), "Scenario" from Halo 3.
    folder("miss", "Mission", None, CE_H2),
    folder("miss", "Scenario", None, H3_ON),
    // Objects. Halo CE's Units / Items / Devices are taken to sit under
    // Objects as they do from Halo 2 on (inferred).
    folder("obj ", "Objects", Some("miss"), ALL),
    folder("devi", "Devices", Some("obj "), ALL),
    objects("mach", "Machines", "devi", ObjectType::Machine, ALL),
    objects("ctrl", "Controls", "devi", ObjectType::Control, ALL),
    objects("_disp", "Dispensers", "devi", ObjectType::Dispenser, H4),
    objects("_lifi", "Light fixtures", "devi", ObjectType::LightFixture, CE_H2),
    objects("term", "Terminals", "devi", ObjectType::Terminal, H3_ON),
    objects("argd", "ARG Devices", "devi", ObjectType::ArgDevice, OD),
    elements("devg", "Device groups", "devi", "device groups", ALL),
    folder("item", "Items", Some("obj "), ALL),
    objects("equi", "Equipment", "item", ObjectType::Equipment, ALL),
    objects("weap", "Weapons", "item", ObjectType::Weapon, ALL),
    folder("unit", "Units", Some("obj "), ALL),
    objects("bipd", "Bipeds", "unit", ObjectType::Biped, ALL),
    objects("vehi", "Vehicles", "unit", ObjectType::Vehicle, ALL),
    objects("gint", "Giants", "unit", ObjectType::Giant, H3_ON),
    objects("_spwr", "Spawners", "obj ", ObjectType::Spawner, H4),
    objects("scen", "Scenery", "obj ", ObjectType::Scenery, ALL),
    objects("efsc", "Effect Scenery", "obj ", ObjectType::EffectScenery, H3_ON),
    elements("chps", "Neuticles", "obj ", "neuticles", R_ON),
    objects("blok", "Crates", "obj ", ObjectType::Crate, H2_ON),
    objects("crea", "Creatures", "obj ", ObjectType::Creature, H2_ON),
    objects("sscn", "Sound scenery", "obj ", ObjectType::SoundScenery, ALL),
    elements("sky ", "Skies", "obj ", "skies", H4),
    // Lighting Data (Halo 2 to Reach; Halo 4's tree has none).
    folder("ldat", "Lighting Data", Some("miss"), H2_TO_R),
    subjects("ligh", "Lights", "ldat", SubjectBlockId::LightVolume, H2),
    subjects("livl", "Lights", "ldat", SubjectBlockId::LightVolume, H3_OD),
    subjects("livl", "Lights DO NOT USE", "ldat", SubjectBlockId::LightVolume, R),
    elements("sky ", "Skies", "ldat", "skies", H3),
    elements("sky ", "Skies", "miss", "skies", OD_R),
    // AI.
    folder("aifl", "AI", Some("miss"), ALL),
    // Halo CE's AI folder (`ai_folder__ctor` 0x4592B0). Sapien lists each
    // encounter as a node of its own; here each child block is one node over
    // every encounter's elements.
    elements("_enc", "Encounters", "aifl", "encounters", CE),
    elements("_esq", "Squads", "_enc", "encounters/squads", CE),
    subjects("_emv", "Move Positions", "_esq", SubjectBlockId::EncounterSquadMovePosition, CE),
    subjects("_est", "Starting Locations", "_esq", SubjectBlockId::EncounterSquadStartingLocation, CE),
    elements("_epl", "Platoons", "_enc", "encounters/platoons", CE),
    subjects("_efp", "Firing Positions", "_enc", SubjectBlockId::EncounterFiringPosition, CE),
    // Inferred: the encounter block's only other point list.
    subjects("_efk", "Fake Start Positions", "_enc", SubjectBlockId::EncounterPlayerStartingLocation, CE),
    elements("_cml", "Command lists", "aifl", "command lists", CE),
    elements("_cmd", "Commands", "_cml", "command lists/commands", CE),
    subjects("_cpt", "Points", "_cml", SubjectBlockId::CommandListPoint, CE),
    elements("_ani", "Animations", "aifl", "ai animation references", CE),
    elements("_scr", "Scripts", "aifl", "ai script references", CE),
    elements("_rec", "Recordings", "aifl", "ai recording references", CE),
    elements("_cnv", "Conversations", "aifl", "ai conversations", CE),
    elements("_cnp", "Participants", "_cnv", "ai conversations/participants", CE),
    elements("_cnl", "Lines", "_cnv", "ai conversations/lines", CE),
    // Halo 2 on.
    elements("sqgp", "Squad groups", "aifl", "squad groups", H2_ON),
    elements("sqad", "Squads", "aifl", "squads", H2_ON),
    subjects("aspt", "Starting points", "sqad", SubjectBlockId::SquadStartingLocation, H2),
    elements("ftdf", "Fire teams", "sqad", "squads/fire-teams", H3),
    subjects("aspt", "Starting points", "sqad", SubjectBlockId::SquadStartingLocation, H3),
    elements("ftpp", "Patrol Points", "sqad", "squads/fire-teams/points", H3),
    elements("ftdf", "Cells", "sqad", "squads/designer/cells", OD_ON),
    elements("clcc", "Characters", "ftdf", "squads/designer/cells/character type", OD_ON),
    elements("clwc", "Weapons", "ftdf", "squads/designer/cells/initial weapon", OD_ON),
    elements("clsc", "Secondary Weapons", "ftdf", "squads/designer/cells/initial secondary weapon", OD_ON),
    elements("clec", "Equipment", "ftdf", "squads/designer/cells/initial equipment", OD_ON),
    elements("ftpp", "Patrol Points", "ftdf", "squads/designer/cells/points", OD_ON),
    subjects("sspf", "Spawn Formations", "sqad", SubjectBlockId::SquadSpawnFormation, OD_ON),
    subjects("sspp", "Spawn Points", "sqad", SubjectBlockId::SquadSpawnPoint, OD_ON),
    elements("sppp", "Patrol Points", "sspp", "squads/spawn points/points", OD_ON),
    elements("zone", "Zones", "aifl", "zones", H2_ON),
    elements("area", "Areas", "zone", "zones/areas", H2_ON),
    subjects("frpt", "Firing positions", "zone", SubjectBlockId::FiringPosition, H2_ON),
    elements("sqpa", "Squad patrols", "aifl", "squad patrols", OD_ON),
    elements("sqps", "Squads", "sqpa", "squad patrols/squads", OD_ON),
    // The label reads Objectives; the tag is the patrol points'.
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
    subjects("cspt", "Points", "csps", SubjectBlockId::ScriptPoint, H2_ON),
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
    subjects("flsr", "Sources", "flok", SubjectBlockId::FlockSource, H2_ON),
    subjects("flsn", "Sinks", "flok", SubjectBlockId::FlockSink, H2_TO_OD),
    subjects("flsn", "Destinations", "flok", SubjectBlockId::FlockDestination, R_ON),
    // Halo CE keeps player starts and comments at the root.
    subjects("pstp", "Player starting points", "miss", SubjectBlockId::PlayerStartingLocation, CE),
    subjects("/**/", "Comments", "miss", SubjectBlockId::Comment, CE),
    // Game data (Halo CE 0x458740).
    folder("gdat", "Game data", Some("miss"), CE),
    folder("gdat", "Game Data", Some("miss"), H2_ON),
    subjects("pstp", "Player starting points", "gdat", SubjectBlockId::PlayerStartingLocation, H2_ON),
    elements("spdt", "Spawn data", "gdat", "spawn data", H2_ON),
    // The two zone tags are crossed in Sapien; kept as it has them.
    subjects("ispz", "Respawn zones", "spdt", SubjectBlockId::StaticRespawnZone, H2_TO_OD),
    subjects("rspz", "Initial spawn zones", "spdt", SubjectBlockId::StaticInitialSpawnZone, H2_TO_OD),
    subjects("trvl", "Trigger Volumes", "gdat", SubjectBlockId::TriggerVolume, ALL),
    subjects("nlvs", "Named Location Volumes", "gdat", SubjectBlockId::NamedLocationVolume, R_ON),
    elements("_rcan", "Recorded animations", "gdat", "recorded animations", CE),
    elements("_rcan", "Recordings", "gdat", "recorded animations", H2),
    subjects("cflg", "Flags", "gdat", SubjectBlockId::CutsceneFlag, ALL),
    subjects("cmpt", "Camera points", "gdat", SubjectBlockId::CutsceneCameraPoint, ALL),
    elements("chap", "Chapter titles", "gdat", "cutscene titles", ALL),
    elements("snxx", "Cinematics", "gdat", "cinematics", R_ON),
    subjects("_ntfl", "Netgame flags", "gdat", SubjectBlockId::NetgameFlag, CE_H2),
    subjects("_nteq", "Netgame equipment", "gdat", SubjectBlockId::NetgameEquipment, CE_H2),
    elements("stpr", "Starting profiles", "gdat", "player starting profile", ALL),
    subjects("decl", "Decals", "gdat", SubjectBlockId::Decal, CE),
    subjects("deca", "Decals", "gdat", SubjectBlockId::Decal, H2),
    subjects("decl", "Decals", "gdat", SubjectBlockId::Decal, H3_ON),
    subjects("/**/", "Comment flags", "gdat", SubjectBlockId::Comment, H2_ON),
    elements("_unrc", "Unit Recordings", "gdat", "Unit Recordings", H4),
    elements("_drop", "Random ordnance drop sets", "gdat", "Drop sets", H4),
    folder("barf", "Caching/Zones/Resources", Some("miss"), H3_ON),
    elements("zon+", "Designer zones", "barf", "designer zones", H3_ON),
    // Halo CE's structure-side folders: their data is the BSP's, so they
    // open the cards that show it.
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
    subjects("asct", "Acoustic Sectors", "stru", SubjectBlockId::AcousticSector, R_ON),
    elements("atrn", "Acoustic Transitions", "stru", "acoustic transitions", R_ON),
    subjects("wdmp", "Weather Dumplings", "stru", SubjectBlockId::WeatherDumpling, R),
    subjects("atdm", "Atmosphere Dumplings", "stru", SubjectBlockId::AtmosphereDumpling, R_ON),
    // Sapien switches to its brush here; the node is kept for what is under it.
    folder("deco", "Decorator brush", Some("stru"), OD_ON),
    elements("dcpl", "Decorator palette", "stru", "decorators/palette", H3),
    elements("dcst", "Decorator sets", "stru", "decorators/sets", H3),
    elements("dcpl", "Decorator palette", "deco", "decorators/palette", OD_ON),
    elements("dcst", "Decorator sets", "deco", "decorators/sets", OD_ON),
    // A level has hundreds of thousands, which the engine's table does not
    // read: the node lists them and selects none.
    CatalogRow {
        key: "decs", label: "Decorators", parent: Some("dcst"), subject: None,
        unselectable: Some(UnselectableBlock::Subject(SubjectBlockId::DecoratorPlacement)),
        kind: NodeKind::Elements, games: R_ON,
    },
    subjects("cube", "Cubemaps", "stru", SubjectBlockId::Cubemap, H3_ON),
    elements("cupt", "Reference Points", "cube", "cubemaps/reference points", R_ON),
    subjects("airp", "Airprobes", "stru", SubjectBlockId::Airprobe, H3_ON),
    tool("pvs!", "PVS debug", "stru", None, ToolCard::StructureDebug, H2_ON),
    tool("colp", "Collision planes", "stru", None, ToolCard::StructureDebug, H2_ON),
    tool("pth!", "Pathfinding debug", "stru", None, ToolCard::StructureDebug, H2_ON),
    tool("rul!", "World ruler", "stru", None, ToolCard::Measure, H2_ON),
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

/// The concrete field path of the block holding the element at `index`
/// (`squads[3]/designer/cells`) and the element's number in it, for the tag
/// API and the element labeller. `path` is a row's [`CatalogRow::block`].
pub fn element_block_path(root: TagStruct<'_>, path: &str, index: &ElementIndex) -> Option<(String, usize)> {
    let mut at = root;
    let mut concrete = String::new();
    let mut parents = index.parents().iter();
    let mut segments = path.split('/').peekable();
    while let Some(segment) = segments.next() {
        let field = at.field(segment)?;
        if !concrete.is_empty() {
            concrete.push('/');
        }
        concrete.push_str(segment);
        if segments.peek().is_none() {
            field.as_block()?;
            // An index for more blocks than the path has names no element.
            return parents.next().is_none().then_some((concrete, index.own() as usize));
        }
        at = match field.as_struct() {
            Some(inner) => inner,
            None => {
                let parent = *parents.next()?;
                let _ = write!(concrete, "[{parent}]");
                field.as_block()?.element(parent as usize)?
            }
        };
    }
    None
}

/// `game`'s row listing the placements of `kind`.
pub fn object_row(game: GameId, kind: ObjectType) -> Option<&'static CatalogRow> {
    rows(game).find(|row| row.object_type() == Some(kind))
}

/// The row a subject is listed under. A cluster has none.
pub fn row_of_subject(game: GameId, subject: &SubjectRef) -> Option<&'static CatalogRow> {
    let id = subject.block_id()?;
    rows(game).find(|row| row.subject == Some(id))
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
    use blam_sim::scenario::scenario_subjects::def_field;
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
                let Some(path) = row.block(game) else {
                    assert!(row.subject.is_none(), "{game:?} row {:?} ({}): the engine has no block for its subject", row.key, row.label);
                    continue;
                };
                assert!(
                    def_field(definition, &path).is_some_and(|field| field.as_block().is_some()),
                    "{game:?} row {:?} ({}): `{path}` is not a block",
                    row.key,
                    row.label
                );
                resolved += 1;
            }
            println!("{game:?}: {resolved} rows resolve, {} nodes", rows(game).count());
            assert!(resolved > 20, "{game:?}: only {resolved} rows with a block");
        }
    }

    /// The other direction: what can be selected is listed somewhere, or is
    /// known not to be.
    #[test]
    fn every_block_of_the_engines_table_has_a_node() {
        let unlisted = |game: GameId, id: SubjectBlockId| match id {
            // The node lists the block without selecting from it.
            SubjectBlockId::DecoratorPlacement => true,
            // Sapien's tree has no node for them.
            SubjectBlockId::AcousticSpace => true,
            SubjectBlockId::WeatherDumpling => matches!(game, GameId::Halo4 | GameId::Halo2Amp),
            _ => false,
        };
        for game in GAMES {
            for block in scenario_subjects::rows_for(game) {
                let listed = rows(game).any(|row| row.subject == Some(block.id));
                assert_eq!(listed, !unlisted(game, block.id), "{game:?} {:?}", block.id);
            }
        }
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
                    NodeKind::Folder => assert!(row.block(game).is_none(), "{:?}", row.key),
                    NodeKind::Objects(_) | NodeKind::Elements => assert!(row.block(game).is_some(), "{:?}", row.key),
                    NodeKind::Tool(_) => {}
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

    /// Every parent block takes an index, a struct on the way takes none.
    #[test]
    fn an_element_is_addressed_under_its_parents() {
        let mut tag = fresh_scenario(GameId::Halo3Odst);
        let mut add = |path: &str, elements: usize| {
            let mut root = tag.root_mut();
            let mut field = root.field_path_mut(path).expect("a field");
            let mut block = field.as_block_mut().expect("a block");
            for _ in 0..elements {
                block.add_element();
            }
        };
        add("squads", 2);
        add("squads[1]/designer/cells", 1);
        let root = tag.root();
        let cells = "squads/designer/cells";
        assert_eq!(element_block_path(root, "squads", &ElementIndex::new(&[1])), Some(("squads".to_owned(), 1)));
        assert_eq!(element_block_path(root, cells, &ElementIndex::new(&[1, 0])), Some(("squads[1]/designer/cells".to_owned(), 0)));
        // The controls: a squad that is not there, an index with too few and
        // one with too many hops, a path that ends in a struct.
        assert_eq!(element_block_path(root, cells, &ElementIndex::new(&[2, 0])), None);
        assert_eq!(element_block_path(root, cells, &ElementIndex::new(&[1])), None);
        assert_eq!(element_block_path(root, "squads", &ElementIndex::new(&[1, 0])), None);
        assert_eq!(element_block_path(root, "squads/designer", &ElementIndex::new(&[1, 0])), None);
    }
}

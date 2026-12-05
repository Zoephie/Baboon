//! Static map-name catalogs and their presentation UI.

use super::*;

const MAP_TABS: &[(MapNamesGameTab, &str)] = &[
    (MapNamesGameTab::HaloCe, "Halo CE"),
    (MapNamesGameTab::Halo2, "Halo 2"),
    (MapNamesGameTab::Halo2Anniversary, "Halo 2: Anniversary"),
    (MapNamesGameTab::Halo3, "Halo 3"),
    (MapNamesGameTab::Halo3Odst, "Halo 3: ODST"),
    (MapNamesGameTab::HaloReach, "Halo Reach"),
    (MapNamesGameTab::Halo4, "Halo 4"),
    (MapNamesGameTab::Stubbs, "Stubbs"),
];

const CAMPAIGN_MULTIPLAYER: &[(MapKind, &str)] = &[
    (MapKind::Campaign, "Campaign"),
    (MapKind::Multiplayer, "Multiplayer"),
];

const CAMPAIGN_FIREFIGHT: &[(MapKind, &str)] = &[
    (MapKind::Campaign, "Campaign"),
    (MapKind::Survival, "Firefight"),
];

const REACH_SECTIONS: &[(MapKind, &str)] = &[
    (MapKind::Campaign, "Campaign"),
    (MapKind::Survival, "Firefight"),
    (MapKind::Multiplayer, "Multiplayer"),
];

const HALO4_SECTIONS: &[(MapKind, &str)] = &[
    (MapKind::Campaign, "Campaign"),
    (MapKind::Survival, "Spartan Ops"),
    (MapKind::Multiplayer, "Multiplayer"),
];

const MULTIPLAYER_ONLY: &[(MapKind, &str)] = &[(MapKind::Multiplayer, "Multiplayer")];
const CAMPAIGN_ONLY: &[(MapKind, &str)] = &[(MapKind::Campaign, "Campaign")];

fn map_sections(tab: MapNamesGameTab) -> &'static [(MapKind, &'static str)] {
    match tab {
        MapNamesGameTab::HaloCe | MapNamesGameTab::Halo2 | MapNamesGameTab::Halo3 => {
            CAMPAIGN_MULTIPLAYER
        }
        MapNamesGameTab::Halo2Anniversary => MULTIPLAYER_ONLY,
        MapNamesGameTab::Halo3Odst => CAMPAIGN_FIREFIGHT,
        MapNamesGameTab::HaloReach => REACH_SECTIONS,
        MapNamesGameTab::Halo4 => HALO4_SECTIONS,
        MapNamesGameTab::Stubbs => CAMPAIGN_ONLY,
    }
}

fn map_entries(tab: MapNamesGameTab) -> &'static [MapEntry] {
    match tab {
        MapNamesGameTab::HaloCe => HALO_CE,
        MapNamesGameTab::Halo2 => HALO_2,
        MapNamesGameTab::Halo2Anniversary => HALO_2_ANNIVERSARY,
        MapNamesGameTab::Halo3 => HALO_3,
        MapNamesGameTab::Halo3Odst => HALO_3_ODST,
        MapNamesGameTab::HaloReach => HALO_REACH,
        MapNamesGameTab::Halo4 => HALO_4,
        MapNamesGameTab::Stubbs => STUBBS,
    }
}

const HALO_CE: &[MapEntry] = &[
    MapEntry {
        internal_name: "a10",
        name: "The Pillar of Autumn",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "a30",
        name: "Halo",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "a50",
        name: "The Truth and Reconciliation",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "b30",
        name: "The Silent Cartographer",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "b40",
        name: "Assault on the Control Room",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "c10",
        name: "343 Guilty Spark",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "c20",
        name: "The Library",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "c40",
        name: "Two Betrayals",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "d20",
        name: "Keyes",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "d40",
        name: "The Maw",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "beavercreek",
        name: "Battle Creek",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "bloodgulch",
        name: "Blood Gulch",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "boardingaction",
        name: "Boarding Action",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "chillout",
        name: "Chill Out",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "putput",
        name: "Chiron TL-34",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "damnation",
        name: "Damnation",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "dangercanyon",
        name: "Danger Canyon",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "deathisland",
        name: "Death Island",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "carousel",
        name: "Derelict",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "gephyrophobia",
        name: "Gephyrophobia",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "hangemhigh",
        name: "Hang 'Em High",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "icefields",
        name: "Ice Fields",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "infinity",
        name: "Infinity",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "longest",
        name: "Longest",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "prisoner",
        name: "Prisoner",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ratrace",
        name: "Rat Race",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "sidewinder",
        name: "Sidewinder",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "timberland",
        name: "Timberland",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "wizard",
        name: "Wizard",
        map_id: None,
        kind: MapKind::Multiplayer,
    },
];

const HALO_2: &[MapEntry] = &[
    MapEntry {
        internal_name: "00a_introduction",
        name: "The Heretic",
        map_id: Some(1),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "01a_tutorial",
        name: "Armory",
        map_id: Some(101),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "01b_spacestation",
        name: "Cairo Station",
        map_id: Some(105),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "03a_oldmombasa",
        name: "Outskirts",
        map_id: Some(301),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "03b_newmombasa",
        name: "Metropolis",
        map_id: Some(305),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "04a_gasgiant",
        name: "The Arbiter",
        map_id: Some(401),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "04b_floodlab",
        name: "Oracle",
        map_id: Some(405),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "05a_deltaapproach",
        name: "Delta Halo",
        map_id: Some(501),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "05b_deltatowers",
        name: "Regret",
        map_id: Some(505),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "06a_sentinelwalls",
        name: "Sacred Icon",
        map_id: Some(601),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "06b_floodzone",
        name: "Quarantine Zone",
        map_id: Some(605),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "07a_highcharity",
        name: "Gravemind",
        map_id: Some(701),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "07b_forerunnership",
        name: "High Charity",
        map_id: Some(801),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "08a_deltacliffs",
        name: "Uprising",
        map_id: Some(705),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "08b_deltacontrol",
        name: "The Great Journey",
        map_id: Some(805),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "ascension",
        name: "Ascension",
        map_id: Some(80),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "backwash",
        name: "Backwash",
        map_id: Some(1201),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "beavercreek",
        name: "Beaver Creek",
        map_id: Some(100),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "burial_mounds",
        name: "Burial Mounds",
        map_id: Some(60),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "coagulation",
        name: "Coagulation",
        map_id: Some(110),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "colossus",
        name: "Colossus",
        map_id: Some(70),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "cyclotron",
        name: "Ivory Tower",
        map_id: Some(10),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "foundation",
        name: "Foundation",
        map_id: Some(120),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "headlong",
        name: "Headlong",
        map_id: Some(800),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "lockout",
        name: "Lockout",
        map_id: Some(50),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "midship",
        name: "Midship",
        map_id: Some(20),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "waterworks",
        name: "Waterworks",
        map_id: Some(40),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "zanzibar",
        name: "Zanzibar",
        map_id: Some(30),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "containment",
        name: "Containment",
        map_id: Some(1300),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "deltatap",
        name: "Sanctuary",
        map_id: Some(1302),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "dune",
        name: "Relic",
        map_id: Some(1200),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "elongation",
        name: "Elongation",
        map_id: Some(1001),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "gemini",
        name: "Gemini",
        map_id: Some(1002),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "triplicate",
        name: "Terminal",
        map_id: Some(1101),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "turf",
        name: "Turf",
        map_id: Some(1000),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "warlock",
        name: "Warlock",
        map_id: Some(1109),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "needle",
        name: "Uplift",
        map_id: Some(444678),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "street_sweeper",
        name: "District",
        map_id: Some(91101),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "derelict",
        name: "Desolation",
        map_id: Some(1400),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "highplains",
        name: "Tombstone",
        map_id: Some(1402),
        kind: MapKind::Multiplayer,
    },
];

const HALO_2_ANNIVERSARY: &[MapEntry] = &[
    MapEntry {
        internal_name: "ca_ascension",
        name: "Zenith",
        map_id: Some(15020),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_coagulation",
        name: "Bloodline",
        map_id: Some(15070),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_forge_skybox01",
        name: "Skyward",
        map_id: Some(15080),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_forge_skybox02",
        name: "Nebula",
        map_id: Some(15090),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_forge_skybox03",
        name: "Awash",
        map_id: Some(15100),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_lockout",
        name: "Lockdown",
        map_id: Some(15050),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_relic",
        name: "Remnant",
        map_id: Some(15110),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_sanctuary",
        name: "Shrine",
        map_id: Some(15030),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_warlock",
        name: "Warlord",
        map_id: Some(15060),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_zanzibar",
        name: "Stonetown",
        map_id: Some(15040),
        kind: MapKind::Multiplayer,
    },
];

const HALO_3: &[MapEntry] = &[
    MapEntry {
        internal_name: "005_intro",
        name: "Arrival",
        map_id: Some(3005),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "010_jungle",
        name: "Sierra 117",
        map_id: Some(3010),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "020_base",
        name: "Crow's Nest",
        map_id: Some(3020),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "030_outskirts",
        name: "Tsavo Highway",
        map_id: Some(3030),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "040_voi",
        name: "The Storm",
        map_id: Some(3040),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "050_floodvoi",
        name: "Floodgate",
        map_id: Some(3050),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "070_waste",
        name: "The Ark",
        map_id: Some(3070),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "100_citadel",
        name: "The Covenant",
        map_id: Some(3100),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "110_hc",
        name: "Cortana",
        map_id: Some(3110),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "120_halo",
        name: "Halo",
        map_id: Some(3120),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "130_epilogue",
        name: "Epilogue",
        map_id: Some(3130),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "chill",
        name: "Narrows",
        map_id: Some(380),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "construct",
        name: "Construct",
        map_id: Some(300),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "cyberdyne",
        name: "The Pit",
        map_id: Some(390),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "deadlock",
        name: "High Ground",
        map_id: Some(310),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "guardian",
        name: "Guardian",
        map_id: Some(320),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "isolation",
        name: "Isolation",
        map_id: Some(330),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "riverworld",
        name: "Valhalla",
        map_id: Some(340),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "salvation",
        name: "Epitaph",
        map_id: Some(350),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "shrine",
        name: "Sandtrap",
        map_id: Some(400),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "snowbound",
        name: "Snowbound",
        map_id: Some(360),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "zanzibar",
        name: "Last Resort",
        map_id: Some(30),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "armory",
        name: "Rat's Nest",
        map_id: Some(580),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "bunkerworld",
        name: "Standoff",
        map_id: Some(410),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "chillout",
        name: "Cold Storage",
        map_id: Some(600),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "descent",
        name: "Assembly",
        map_id: Some(490),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "docks",
        name: "Longshore",
        map_id: Some(440),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "fortress",
        name: "Citadel",
        map_id: Some(740),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ghosttown",
        name: "Ghost Town",
        map_id: Some(590),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "lockout",
        name: "Blackout",
        map_id: Some(520),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "midship",
        name: "Heretic",
        map_id: Some(720),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "sandbox",
        name: "Sandbox",
        map_id: Some(730),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "sidewinder",
        name: "Avalanche",
        map_id: Some(470),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "spacecamp",
        name: "Orbital",
        map_id: Some(500),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "warehouse",
        name: "Foundry",
        map_id: Some(480),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "s3d_waterfall",
        name: "Waterfall",
        map_id: Some(706),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "s3d_edge",
        name: "Edge",
        map_id: Some(703),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "s3d_turf",
        name: "Icebox",

        map_id: Some(31),
        kind: MapKind::Multiplayer,
    },
];

const HALO_3_ODST: &[MapEntry] = &[
    MapEntry {
        internal_name: "c100",
        name: "Prepare To Drop",
        map_id: Some(4100),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "sc100",
        name: "Tayari Plaza",
        map_id: Some(6100),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "sc110",
        name: "Uplift Reserve",
        map_id: Some(6110),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "sc120",
        name: "Kizingo Blvd.",
        map_id: Some(6120),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "sc130",
        name: "ONI Alpha Site",
        map_id: Some(6130),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "sc140",
        name: "NMPD HQ",
        map_id: Some(6140),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "sc150",
        name: "Kikowani Stn.",
        map_id: Some(6150),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "l200",
        name: "Data Hive",
        map_id: Some(5200),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "l300",
        name: "Coastal Highway",
        map_id: Some(5300),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "h100",
        name: "Mombasa Streets",
        map_id: Some(5000),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "c200",
        name: "Epilogue",
        map_id: Some(4200),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "sc100",
        name: "Crater",
        map_id: Some(6100),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "sc110",
        name: "Lost Platoon",
        map_id: Some(6110),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "sc120",
        name: "Rally Point",
        map_id: Some(6120),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "sc130",
        name: "Security Zone",
        map_id: Some(6130),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "sc130",
        name: "Alpha Site",
        map_id: Some(6130),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "sc140",
        name: "Windward",
        map_id: Some(6140),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "l200",
        name: "Chasm Ten",
        map_id: Some(5200),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "l300",
        name: "Last Exit",
        map_id: Some(5300),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "h100",
        name: "Crater (Night)",
        map_id: Some(5000),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "h100",
        name: "Rally (Night)",
        map_id: Some(5000),
        kind: MapKind::Survival,
    },
];

const HALO_REACH: &[MapEntry] = &[
    MapEntry {
        internal_name: "m05",
        name: "Noble Actual",
        map_id: Some(5005),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m10",
        name: "Winter Contingency",
        map_id: Some(5010),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m20",
        name: "ONI Sword Base",
        map_id: Some(5020),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m30",
        name: "Nightfall",
        map_id: Some(5030),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m35",
        name: "Tip of the Spear",
        map_id: Some(5035),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m45",
        name: "Long Night of Solace",
        map_id: Some(5045),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m50",
        name: "Exodus",
        map_id: Some(5050),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m52",
        name: "New Alexandria",
        map_id: Some(5052),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m60",
        name: "The Package",
        map_id: Some(5060),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m70",
        name: "The Pillar of Autumn",
        map_id: Some(5070),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m70_a",
        name: "Credits",
        map_id: Some(5075),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m70_bonus",
        name: "Lone Wolf",
        map_id: Some(5080),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "20_sword_slayer",
        name: "Sword Base",
        map_id: Some(1000),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "30_settlement",
        name: "Powerhouse",
        map_id: Some(1055),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "35_island",
        name: "Spire",
        map_id: Some(1200),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "45_aftship",
        name: "Zealot",
        map_id: Some(1040),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "45_launch_station",
        name: "Countdown",
        map_id: Some(1020),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "50_panopticon",
        name: "Boardwalk",
        map_id: Some(1035),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "52_ivory_tower",
        name: "Reflection",
        map_id: Some(1150),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "70_boneyard",
        name: "Boneyard",
        map_id: Some(1080),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "forge_halo",
        name: "Forge World",
        map_id: Some(3006),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "cex_beavercreek",
        name: "Battle Canyon",
        map_id: Some(10020),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "cex_damnation",
        name: "Penance",
        map_id: Some(10010),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "cex_hangemhigh",
        name: "High Noon",
        map_id: Some(10060),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "cex_headlong",
        name: "Breakneck",
        map_id: Some(10050),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "cex_prisoner",
        name: "Solitary",
        map_id: Some(10070),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "cex_timberland",
        name: "Ridgeline",
        map_id: Some(10030),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "condemned",
        name: "Condemned",
        map_id: Some(1500),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "dlc_invasion",
        name: "Breakpoint",
        map_id: Some(2002),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "dlc_medium",
        name: "Tempest",
        map_id: Some(2004),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "dlc_slayer",
        name: "Anchor 9",
        map_id: Some(2001),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "trainingpreserve",
        name: "Highlands",
        map_id: Some(1510),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ff10_prototype",
        name: "Overlook",
        map_id: Some(7000),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff20_courtyard",
        name: "Courtyard",
        map_id: Some(7020),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff30_waterfront",
        name: "Waterfront",
        map_id: Some(7040),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff45_corvette",
        name: "Corvette",
        map_id: Some(7110),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff50_park",
        name: "Beachhead",
        map_id: Some(7060),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff60_airview",
        name: "Outpost",
        map_id: Some(7030),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff60_icecave",
        name: "Glacier",
        map_id: Some(7130),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff70_holdout",
        name: "Holdout",
        map_id: Some(7080),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "cex_ff_halo",
        name: "Installation 04",
        map_id: Some(10080),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff_unearthed",
        name: "Unearthed",
        map_id: Some(7500),
        kind: MapKind::Survival,
    },
];

const HALO_4: &[MapEntry] = &[
    MapEntry {
        internal_name: "m05_prologue",
        name: "Prologue",
        map_id: Some(12000),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m10_crash",
        name: "Dawn",
        map_id: Some(12010),

        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m020",
        name: "Requiem",
        map_id: Some(12020),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m30_cryptum",
        name: "Forerunner",
        map_id: Some(12030),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m40_invasion",
        name: "Reclaimer",
        map_id: Some(12040),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m60_rescue",
        name: "Infinity",
        map_id: Some(12060),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m70_liftoff",
        name: "Shutdown",
        map_id: Some(12070),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m80_delta",
        name: "Composer",
        map_id: Some(12080),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m90_sacrifice",
        name: "Midnight",
        map_id: Some(12090),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "m95_epilogue",
        name: "Epilogue",
        map_id: Some(12100),
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "ca_blood_cavern",
        name: "Abandon",
        map_id: Some(10225),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_blood_crash",
        name: "Exile",
        map_id: Some(10226),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_canyon",
        name: "Meltdown",
        map_id: Some(10261),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_forge_bonanza",
        name: "Impact",
        map_id: Some(10255),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_forge_erosion",
        name: "Erosion",
        map_id: Some(10245),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_forge_ravine",
        name: "Ravine",
        map_id: Some(10256),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_gore_valley",
        name: "Longbow",
        map_id: Some(10200),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_redoubt",
        name: "Vortex",
        map_id: Some(10252),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_tower",
        name: "Solace",
        map_id: Some(10202),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_warhouse",
        name: "Adrift",
        map_id: Some(10210),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "wraparound",
        name: "Haven",
        map_id: Some(10080),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "z05_cliffside",
        name: "Complex",
        map_id: Some(10085),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "z11_valhalla",
        name: "Ragnarok",
        map_id: Some(10091),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_basin",
        name: "Outcast",
        map_id: Some(13140),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_creeper",
        name: "Pitfall",
        map_id: Some(15000),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_deadlycrossing",
        name: "Monolith",
        map_id: Some(13131),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_dropoff",
        name: "Vertigo",
        map_id: Some(15010),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_highrise",
        name: "Perdition",
        map_id: Some(13120),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_port",
        name: "Landfall",
        map_id: Some(13110),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_rattler",
        name: "Skyline",
        map_id: Some(13160),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "ca_spiderweb",
        name: "Daybreak",
        map_id: Some(13130),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "dlc_dejewel",
        name: "Shatter",
        map_id: Some(13302),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "dlc_dejunkyard",
        name: "Wreckage",
        map_id: Some(13301),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "dlc_forge_island",
        name: "Forge Island",
        map_id: Some(14100),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "zd_02_grind",
        name: "Harvest",
        map_id: Some(10102),
        kind: MapKind::Multiplayer,
    },
    MapEntry {
        internal_name: "dlc01_engine",
        name: "Infinity",
        map_id: Some(11250),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "dlc01_factory",
        name: "Lockup",
        map_id: Some(11302),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff151_mezzanine",
        name: "Control",
        map_id: Some(11200),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff152_vortex",
        name: "Cyclone",
        map_id: Some(11210),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff153_caverns",
        name: "Warrens",
        map_id: Some(11230),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff154_hillside",
        name: "Apex",
        map_id: Some(11240),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff155_breach",
        name: "Harvester",
        map_id: Some(11061),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff81_courtyard",
        name: "The Gate",
        map_id: Some(11081),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff82_scurve",
        name: "The Cauldron",
        map_id: Some(11071),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff84_temple",
        name: "The Refuge",
        map_id: Some(11084),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff86_sniperalley",
        name: "Sniper Alley",
        map_id: Some(11101),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff87_chopperbowl",
        name: "Quarry",
        map_id: Some(11111),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff90_fortsw",
        name: "Fortress",
        map_id: Some(11141),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff91_complex",
        name: "Galileo Base",
        map_id: Some(11151),
        kind: MapKind::Survival,
    },
    MapEntry {
        internal_name: "ff92_valhalla",
        name: "Two Giants",
        map_id: Some(11161),
        kind: MapKind::Survival,
    },
];

const STUBBS: &[MapEntry] = &[
    MapEntry {
        internal_name: "a10_plaza",
        name: "Welcome to Punchbowl",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "a30_greenhouse",
        name: "Bleeding Ground",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "a40_police_station",
        name: "The Slammer",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "a45_dance",
        name: "Cop Rock",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "a50_maul",
        name: "Painting the Town Red",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "a60_maulfight",
        name: "Punchbowl Maul",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "b10_farm_house",
        name: "Fall of the House of Otis",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "b30_dam",
        name: "When the Zombie Breaks",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "c10_offender",
        name: "The Sacking of Punchbowl",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "c30_lab",
        name: "The Doctor Will See You Now",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "c40_cityhall",
        name: "Paved with Good Intentions",
        map_id: None,
        kind: MapKind::Campaign,
    },
    MapEntry {
        internal_name: "c50_end",
        name: "The Ghoul of Your Dreams",
        map_id: None,
        kind: MapKind::Campaign,
    },
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::app) enum MapNamesGameTab {
    HaloCe,
    Halo2,
    Halo2Anniversary,
    Halo3,
    Halo3Odst,
    HaloReach,
    Halo4,
    Stubbs,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum MapKind {
    Campaign,
    Multiplayer,
    Survival,
}

struct MapEntry {
    internal_name: &'static str,
    name: &'static str,
    /// The game's numeric map ID, where it gives the map one.
    map_id: Option<u32>,
    kind: MapKind,
}

/// The Map Names page: the games down a side panel, and the chosen game's
/// sections (Campaign, Multiplayer, Firefight…) as collapsible boxes, each
/// a table of its maps.
pub(in crate::app) fn draw_map_names_tab(ui: &mut Ui, active_tab: &mut MapNamesGameTab) {
    use super::window::{help_sidebar, help_sidebar_button};
    let available = ui.available_size();
    ui.horizontal_top(|ui| {
        help_sidebar(ui, Vec2::new(170.0, available.y), |ui| {
            ui.label(RichText::new("Games").color(subtle_dark()).strong());
            ui.add_space(2.0);
            ScrollArea::vertical()
                .id_salt("map_names_game_sidebar")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Room for the first button's hover outline, which the list clips.
                    ui.add_space(2.0);
                    for (tab, label) in MAP_TABS {
                        if help_sidebar_button(ui, *active_tab == *tab, label).clicked() {
                            *active_tab = *tab;
                        }
                    }
                });
        });
        ui.add_space(4.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), available.y),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ScrollArea::vertical()
                    .id_salt(("map_names_sections", *active_tab))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (kind, title) in map_sections(*active_tab) {
                            let entries = map_entries(*active_tab)
                                .iter()
                                .filter(|entry| entry.kind == *kind)
                                .collect::<Vec<_>>();
                            if entries.is_empty() {
                                continue;
                            }
                            crate::app::editor::fields::draw_foundation_box(
                                ui,
                                title,
                                ("map_names_section", *active_tab, *kind),
                                |ui, part| {
                                    if part == crate::app::editor::fields::BoxPart::Body {
                                        map_table(ui, &entries);
                                    }
                                },
                            );
                        }
                    });
            },
        );
    });
}

/// One section's maps under column headings: the map ID right-aligned, as
/// numbers are, then the scenario's file name and the game's own title.
fn map_table(ui: &mut Ui, entries: &[&MapEntry]) {
    const ID_WIDTH: f32 = 52.0;
    const SCENARIO_WIDTH: f32 = 190.0;
    const GAP: f32 = 24.0;
    const ROW_HEIGHT: f32 = 22.0;
    let width = ui.available_width();
    let columns = |row: egui::Rect| {
        let id = egui::Rect::from_min_size(row.min + Vec2::new(8.0, 0.0), Vec2::new(ID_WIDTH, row.height()));
        let scenario = egui::Rect::from_min_size(
            egui::pos2(id.right() + GAP, row.top()),
            Vec2::new(SCENARIO_WIDTH, row.height()),
        );
        let title = egui::Rect::from_min_max(
            egui::pos2(scenario.right() + GAP, row.top()),
            egui::pos2((row.right() - 8.0).max(scenario.right() + GAP), row.bottom()),
        );
        [id, scenario, title]
    };
    let paint = |ui: &Ui, row: egui::Rect, texts: [&str; 3], font: &FontId, color: Color32| {
        for (column, (rect, text)) in columns(row).into_iter().zip(texts).enumerate() {
            let (anchor, align) = if column == 0 {
                (rect.right_center(), egui::Align2::RIGHT_CENTER)
            } else {
                (rect.left_center(), egui::Align2::LEFT_CENTER)
            };
            ui.painter()
                .with_clip_rect(rect.intersect(ui.clip_rect()))
                .text(anchor, align, text, font.clone(), color);
        }
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    let (header, _) = ui.allocate_exact_size(
        Vec2::new(width, crate::app::ui_kit::TABLE_HEADER_HEIGHT),
        egui::Sense::hover(),
    );
    ui.painter().add(crate::app::ui_kit::table_header_background(header));
    crate::app::ui_kit::paint_table_header_rule(ui, header);
    let header_font = crate::app::ui_kit::table_header_font(ui);
    paint(ui, header, ["Map ID", "Scenario", "In-Game Name"], &header_font, ui.visuals().strong_text_color());
    let body_font = egui::TextStyle::Body.resolve(ui.style());
    for entry in entries {
        let (row, _) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), egui::Sense::hover());
        let map_id = entry.map_id.map_or_else(|| "-".to_owned(), |id| id.to_string());
        paint(ui, row, [&map_id, entry.internal_name, entry.name], &body_font, foundation_blue());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scenario_name_is_a_bare_file_stem() {
        for (tab, _) in MAP_TABS {
            for entry in map_entries(*tab) {
                let name = entry.internal_name;
                assert_eq!(name, name.trim(), "{tab:?}: {name:?} has surrounding whitespace");
                assert!(!name.contains('.'), "{tab:?}: {name:?} carries an extension");
                assert!(!name.is_empty(), "{tab:?}: an entry has no scenario name");
            }
        }
    }
}

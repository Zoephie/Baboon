use super::*;
use crate::core::test_kits::{kit_tags, kit_var, skip_missing};

struct WeaponFixture {
    path: &'static str,
    hud: &'static str,
}

struct BipedFixture {
    game: GameId,
    path: &'static str,
    hud: &'static str,
    primary: WeaponFixture,
    backpack: WeaponFixture,
    /// Whether the Backpack fixture is also offered for Secondary, if the game has that row.
    secondary: Option<bool>,
}

fn check_biped(fixture: &BipedFixture) {
    let game = fixture.game;
    let root = kit_tags(game);
    let page = format!("{}.biped", fixture.path);
    let biped_file = root.join(&page);
    if !biped_file.is_file() {
        skip_missing(kit_var(game).unwrap(), &biped_file);
        return;
    }

    let source = TagSource::LooseFolder {
        root,
        game: Some(game),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let reader = TagReader::new(&source);
    let kind = HudKind::of(Some(game));
    let biped = reader.load(fixture.path, "biped", *b"bipd").expect("load the player biped");
    let mut state = HudPreviewState::default();
    assert!(
        has_object_huds(&mut state, &biped, &page, true, &source, DrawRevision::default()),
        "{game:?}: {page} should have a HUD Preview"
    );
    assert_eq!(state.unit.as_deref(), Some(page.as_str()));
    let (_, choices) = state.choices.as_ref().expect("read HUD choices for the biped page");
    let choice = &choices[state.choice];
    let label = if game == GameId::HaloReach { "Player HUD" } else { "HUD" };
    assert_eq!(choice.label, label, "{game:?}: the page's default HUD choice");
    assert_eq!(tag_path_key(&choice.path), tag_path_key(fixture.hud), "{game:?}: the page's default HUD");
    assert!(
        load_hud(&reader, &choice.path, kind, ScreenMode::FullscreenWide).is_some(),
        "{game:?}: cannot load {}",
        choice.path
    );

    let listed = list_hud_weapons(&reader, &biped);
    eprintln!("{game:?}: {} Primary/Backpack choices, {} Secondary",
        listed.len(), if dual_wields(Some(game)) { offered_weapons(&listed, Layer::Secondary).len() } else { 0 });
    for (layer, weapon) in [(Layer::Held, &fixture.primary), (Layer::Backpacked, &fixture.backpack)] {
        let option = offered_weapons(&listed, layer)
            .into_iter()
            .find(|option| tag_path_key(&option.path) == tag_path_key(weapon.path))
            .unwrap_or_else(|| panic!("{game:?}: {layer:?} does not offer {}", weapon.path));
        assert_eq!(option.name, weapon.path.rsplit('/').next().unwrap(), "{game:?}: name for {}", option.path);
        let tag = reader.load(&option.path, "weapon", *b"weap").expect("load the offered weapon");
        let hud = weapon_hud(&tag, game).expect("the offered weapon should reference a HUD");
        assert_eq!(tag_path_key(&hud), tag_path_key(weapon.hud), "{game:?}: HUD for {}", option.path);
        assert!(load_hud(&reader, &hud, kind, ScreenMode::FullscreenWide).is_some(), "{game:?}: cannot load {hud}");
    }

    assert_eq!(dual_wields(Some(game)), fixture.secondary.is_some(), "{game:?}: Secondary row");
    if let Some(backpack_is_dual) = fixture.secondary {
        let secondary = offered_weapons(&listed, Layer::Secondary);
        let offered = |path| secondary.iter().any(|option| tag_path_key(&option.path) == tag_path_key(path));
        assert!(!offered(fixture.primary.path), "{game:?}: the rifle must not be offered for Secondary");
        assert_eq!(
            offered(fixture.backpack.path),
            backpack_is_dual,
            "{game:?}: Secondary availability for {}",
            fixture.backpack.path
        );
    }

    let is_listed = |path| listed.iter().any(|weapon| tag_path_key(&weapon.option.path) == tag_path_key(path));
    match game {
        GameId::HaloCe => {
            let flag_path = "weapons/flag/flag";
            let flag = reader.load(flag_path, "weapon", *b"weap").expect("load the flag weapon");
            assert_eq!(weapon_hud(&flag, game), None);
            assert!(!is_listed(flag_path), "the flag has no HUD and must not be offered");
        }
        GameId::Halo3Odst => {
            // Recon can hold the ordinary SMG, but the stock kit only ships the silenced SMG's HUD.
            let smg_path = "objects/weapons/rifle/smg/smg";
            let smg = reader.load(smg_path, "weapon", *b"weap").expect("load the ordinary SMG");
            let hud = weapon_hud(&smg, game).expect("the ordinary SMG still references a HUD");
            assert_eq!(tag_path_key(&hud), tag_path_key("ui/chud/smg"));
            assert!(
                load_hud(&reader, &hud, kind, ScreenMode::FullscreenWide).is_none(),
                "the stock ODST kit should lack the ordinary SMG's HUD"
            );
            assert!(!is_listed(smg_path), "the ordinary SMG's missing HUD excludes it");

            // A working HUD alone does not let Recon hold a vehicle-mounted gun.
            let gun_path = "objects/vehicles/banshee/weapon/banshee_gun";
            let gun = reader.load(gun_path, "weapon", *b"weap").expect("load the Banshee gun");
            let hud = weapon_hud(&gun, game).expect("the Banshee gun should reference a HUD");
            assert!(load_hud(&reader, &hud, kind, ScreenMode::FullscreenWide).is_some());
            assert!(!is_listed(gun_path), "Recon cannot hold the Banshee gun");
        }
        _ => {}
    }
}

#[test]
fn ce_cyborg_hud_weapon_choices() {
    check_biped(&BipedFixture {
        game: GameId::HaloCe,
        path: "characters/cyborg/cyborg",
        hud: "ui/hud/cyborg",
        primary: WeaponFixture {
            path: "weapons/assault rifle/assault rifle",
            hud: "weapons/assault rifle/assault rifle",
        },
        backpack: WeaponFixture { path: "weapons/shotgun/shotgun", hud: "weapons/shotgun/shotgun" },
        secondary: None,
    });
}

#[test]
fn halo2_masterchief_hud_weapon_choices() {
    check_biped(&BipedFixture {
        game: GameId::Halo2,
        path: "objects/characters/masterchief/masterchief",
        hud: "ui/hud/masterchief",
        primary: WeaponFixture { path: "objects/weapons/rifle/battle_rifle/battle_rifle", hud: "ui/hud/battle_rifle" },
        backpack: WeaponFixture { path: "objects/weapons/rifle/smg/smg", hud: "ui/hud/smg" },
        secondary: Some(true),
    });
}

#[test]
fn halo3_masterchief_hud_weapon_choices() {
    check_biped(&BipedFixture {
        game: GameId::Halo3,
        path: "objects/characters/masterchief/masterchief",
        hud: "ui/chud/spartan",
        primary: WeaponFixture {
            path: "objects/weapons/rifle/assault_rifle/assault_rifle",
            hud: "ui/chud/assault_rifle",
        },
        backpack: WeaponFixture { path: "objects/weapons/rifle/smg/smg", hud: "ui/chud/smg" },
        secondary: Some(true),
    });
}

#[test]
fn odst_recon_hud_weapon_choices() {
    check_biped(&BipedFixture {
        game: GameId::Halo3Odst,
        path: "objects/characters/odst_recon/odst_recon",
        hud: "ui/chud/odst_recon",
        primary: WeaponFixture {
            path: "objects/weapons/rifle/assault_rifle/assault_rifle",
            hud: "ui/chud/assault_rifle",
        },
        backpack: WeaponFixture {
            path: "objects/weapons/rifle/smg_silenced/smg_silenced",
            hud: "ui/chud/smg_silenced",
        },
        secondary: Some(false),
    });
}

#[test]
fn reach_spartan_hud_weapon_choices() {
    check_biped(&BipedFixture {
        game: GameId::HaloReach,
        path: "objects/characters/spartans/spartans",
        hud: "ui/chud/spartan",
        primary: WeaponFixture {
            path: "objects/weapons/rifle/assault_rifle/assault_rifle",
            hud: "ui/chud/assault_rifle",
        },
        backpack: WeaponFixture { path: "objects/weapons/pistol/magnum/magnum", hud: "ui/chud/magnum" },
        secondary: None,
    });
}

#[test]
fn unsupported_games_do_not_offer_hud_definition_previews() {
    for game in [GameId::Halo2Amp, GameId::Halo4, GameId::Halo5, GameId::CampaignEvolved] {
        for group in [*b"chdt", *b"nhdt", *b"unhi", *b"wphi", *b"grhi"] {
            assert!(!has_hud_preview(u32::from_be_bytes(group), Some(game)), "{game:?}: {group:?}");
        }
    }
}

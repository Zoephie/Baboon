use blam_render::rasterizer::rasterizer_shader_definitions_gen3::Gen3Sources;
use crate::app::model_preview::harness::kit::{kit_root, kit_source};
use crate::core::game::GameId;

/// The HUD shader files a kit ships: every `chud_*` source but the shared
/// headers, which have no entry points of their own.
fn chud_files(game: GameId) -> Vec<String> {
    let Some(root) = kit_root(game) else {
        return Vec::new();
    };
    let folder = match game {
        GameId::HaloReach => root.join("shaders").join("chud"),
        _ => root.join("shaders"),
    };
    let mut files: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".hlsl_include")?;
            // Halo 3 names its tags after the whole file: `chud_meter_hlsl`.
            let stem = match game {
                GameId::HaloReach => stem,
                _ => stem.strip_suffix("_hlsl")?,
            };
            // Cortana's screen effects are not widget shaders.
            let widget = stem.starts_with("chud_")
                && !stem.starts_with("chud_cortana")
                && !matches!(stem, "chud_util" | "chud_registers");
            widget.then(|| stem.to_owned())
        })
        .collect();
    files.sort();
    files
}

/// With `BLAM_TEST_HREK` (and `BLAM_TEST_H3EK`, `BLAM_TEST_ODSTEK`): every
/// HUD shader translates. Prints each failure, then fails if any did.
#[test]
fn every_chud_shader_translates() {
    let mut failures = Vec::new();
    let mut translated = 0;
    for game in [GameId::HaloReach, GameId::Halo3, GameId::Halo3Odst] {
        let Some(source) = kit_source(game) else {
            continue;
        };
        let mut sources = Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let before = translated;
        for file in chud_files(game) {
            match super::pass::chud_pass(&mut sources, &file) {
                Ok(_) => translated += 1,
                Err(error) => failures.push(format!("{game:?} {file}: {error}")),
            }
        }
        // A kit set but no shaders found (a folder that didn't read) is a
        // failure, not a pass.
        if translated == before && failures.is_empty() {
            failures.push(format!("{game:?}: no HUD shaders found in the kit"));
        }
    }
    for failure in &failures {
        eprintln!("FAIL {failure}");
    }
    eprintln!("translated {translated}");
    assert!(failures.is_empty(), "{} HUD shaders failed", failures.len());
}

/// Prints a tag's fields as a tree: `HUD_DUMP=<path>|<extension>|<group>`
/// with `BLAM_TEST_HREK` set.
#[test]
#[ignore = "manual: set HUD_DUMP and BLAM_TEST_HREK"]
fn dump_hud_tag() {
    use crate::app::model_preview::load::TagReader;
    let Ok(spec) = std::env::var("HUD_DUMP") else {
        return;
    };
    let [path, extension, group]: [&str; 3] = spec.split('|').collect::<Vec<_>>().try_into().unwrap();
    let source = kit_source(GameId::HaloReach).unwrap();
    let reader = TagReader::new(&source);
    let group: [u8; 4] = group.as_bytes().try_into().unwrap();
    let tag = reader.load(path, extension, group).unwrap();
    fn walk(holder: blam_tags::TagStruct<'_>, depth: usize, budget: &mut usize) {
        for field in holder.fields() {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let pad = "  ".repeat(depth);
            if let Some(block) = field.as_block() {
                eprintln!("{pad}{} [{}]", field.name(), block.len());
                for index in 0..block.len().min(12) {
                    eprintln!("{pad}  #{index}");
                    if let Some(element) = block.element(index) {
                        walk(element, depth + 2, budget);
                    }
                }
            } else if let Some(inner) = field.as_struct() {
                eprintln!("{pad}{} {{}}", field.name());
                walk(inner, depth + 1, budget);
            } else {
                eprintln!("{pad}{} = {:?}", field.name(), field.value());
            }
        }
    }
    let mut budget = 1500;
    // `HUD_DUMP_COLLECTION=<n>`: only that widget collection, whole.
    if let Some(index) = std::env::var("HUD_DUMP_COLLECTION").ok().and_then(|index| index.parse().ok()) {
        let collections = tag.root().field("widget collections").and_then(|field| field.as_block()).unwrap();
        walk(collections.element(index).unwrap(), 0, &mut budget);
        return;
    }
    walk(tag.root(), 0, &mut budget);
}

/// Prints one HUD shader's GLSL: `HUD_SHADER=chud_meter` with
/// `BLAM_TEST_HREK` set (or `HUD_GAME` and that game's kit variable).
#[test]
#[ignore = "manual: set HUD_SHADER and BLAM_TEST_HREK"]
fn print_chud_shader() {
    let Ok(file) = std::env::var("HUD_SHADER") else {
        return;
    };
    // `HUD_GAME` (`h3`, `odst`) picks another game's kit.
    let game = match std::env::var("HUD_GAME").as_deref() {
        Ok("h3") => GameId::Halo3,
        Ok("odst") => GameId::Halo3Odst,
        _ => GameId::HaloReach,
    };
    let source = kit_source(game).unwrap();
    let pass = super::pass::chud_pass(&mut Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), &source), &file).unwrap();
    eprintln!("{:#?}", pass.interface);
    eprintln!("{}\n-----\n{}", pass.vertex, pass.pixel);
}

/// Reach's assault rifle HUD reads its templates, and its widgets land on
/// screen in the default game state: some showing, all inside the virtual
/// screen give or take a margin.
#[test]
fn the_assault_rifle_hud_reads_and_lays_out() {
    use super::layout::{default_states, lay_out};
    use super::read::{ScreenMode, read_hud_definition, read_hud_globals};
    use crate::app::model_preview::load::TagReader;
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let reader = TagReader::new(&source);
    let tag = reader.load(r"ui\chud\assault_rifle", "chud_definition", *b"chdt").unwrap();
    let hud = read_hud_definition(&reader, &tag);
    let globals = read_hud_globals(&reader, 0);
    assert!(!hud.collections.is_empty());
    assert_eq!(globals.shader_files.len(), 21, "{:?}", globals.shader_files);
    assert_eq!(globals.shader_files[2].as_deref(), Some("chud_meter"));
    let curvature = globals.curvature(ScreenMode::FullscreenWide);
    assert_eq!(curvature.virtual_size, [1280.0, 720.0]);
    // Templates fill in placements the widgets leave to them.
    let placed = hud
        .collections
        .iter()
        .flat_map(|collection| &collection.widgets)
        .filter(|widget| !widget.base.placements.is_empty())
        .count();
    assert!(placed > 0);
    let quads = lay_out(&hud, ScreenMode::FullscreenWide, &curvature, &default_states(), &super::layout::Values::default(), super::layout::Motion::STILL, &|_, _| Some(([32.0, 32.0], [32.0, 32.0])));
    // The crosshair's five and the ammo area's three, the rest waiting on
    // ammo, a backpack or a zoom.
    assert_eq!(quads.len(), 11);
    // Each widget's shader file is the one its type names, not the
    // globals' entry at its index: the meter is type 1 but `chud_meter` is
    // third in the list.
    let shader_of = |name: &str| {
        let widget = hud.collections.iter().flat_map(|collection| &collection.widgets).find(|widget| widget.base.name == name);
        widget.and_then(|widget| globals.shader_file(widget.base.render.as_ref()?))
    };
    assert_eq!(shader_of("meter"), Some("chud_meter"));
    assert_eq!(shader_of("l_crosshair"), Some("chud_crosshair"));
    // The schematic is a HUD message whose text is the rifle's icon, drawn
    // from the kit's font package at a third of its texels.
    let text = super::text::HudText::read(&reader, &hud, &globals);
    let format = super::read::TextFormat::default();
    assert_eq!(text.string("assault_rifle", format, 0.0), "\u{e112}");
    let icon = text.image(6, "\u{e112}").expect("the rifle's icon draws");
    assert_eq!(icon.size, [135.0, 44.0]);
    assert!(text.image(8, "600").is_some_and(|number| number.size[1] > 20.0));
    assert!(hud.conditions().iter().any(|name| name == "weapon is backpacked"));
}

/// The Spartan's grenade collection draws once per grenade in the game
/// globals, frag then plasma, each naming its grenade and showing its own
/// schematic.
#[test]
fn grenades_draw_once_per_grenade() {
    use super::read::{WidgetKind, read_hud_definition};
    use crate::app::model_preview::load::TagReader;
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let reader = TagReader::new(&source);
    let tag = reader.load(r"ui\chud\spartan", "chud_definition", *b"chdt").unwrap();
    let mut hud = read_hud_definition(&reader, &tag);
    let grenades = super::sources::grenade_names(&reader);
    assert_eq!(grenades, ["frag grenade", "plasma grenade"]);
    hud.repeat_grenades(&grenades);
    let copies: Vec<_> = hud.collections.iter().filter(|collection| collection.base.name == "grenades").collect();
    assert_eq!(copies.len(), 2);
    let sequences = copies.iter().map(|copy| match &copy.widgets[0].kind {
        WidgetKind::Bitmap { sequence, .. } => *sequence,
        WidgetKind::Text { .. } => usize::MAX,
    });
    assert_eq!(sequences.collect::<Vec<_>>(), [0, 1]);
    let conditions = hud.conditions();
    assert!(conditions.iter().any(|name| name == "plasma grenade selected"));
    assert!(!conditions.iter().any(|name| name.contains("<grenade>")));
}

/// Each kind of object names its HUDs: a player biped through the globals'
/// player representations (the elite in the Dervish skin), a weapon its
/// own, a vehicle each seat's.
#[test]
fn objects_name_their_huds() {
    use super::sources::object_huds;
    use crate::app::model_preview::load::TagReader;
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let reader = TagReader::new(&source);
    let huds = |path: &str, extension: &str, group: [u8; 4]| {
        let tag = reader.load(path, extension, group).unwrap();
        object_huds(&reader, &tag, &format!("{path}.{extension}"))
            .into_iter()
            .map(|choice| (choice.label, choice.path, choice.skin))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        huds(r"objects\characters\elite\elite", "biped", *b"bipd"),
        [("Player HUD".to_owned(), r"ui\chud\elite".to_owned(), 1)]
    );
    assert_eq!(
        huds(r"objects\weapons\rifle\assault_rifle\assault_rifle", "weapon", *b"weap"),
        [("HUD".to_owned(), r"ui\chud\assault_rifle".to_owned(), 0)]
    );
    assert_eq!(
        huds(r"objects\vehicles\human\warthog\warthog", "vehicle", *b"vehi"),
        [("Driver Seat".to_owned(), r"ui\chud\v_driver".to_owned(), 0)]
    );
}

/// The Spartan's boot-up: its wipes and grid cover the screen partway
/// through it, and rest hidden (faded out or slid off the screen) once it
/// is over, whether or not the HUD's animations play.
#[test]
fn the_boot_up_plays_then_rests_hidden() {
    use super::layout::{Motion, default_states, lay_out};
    use super::read::{ScreenMode, read_hud_definition, read_hud_globals};
    use crate::app::model_preview::load::TagReader;
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let reader = TagReader::new(&source);
    let tag = reader.load(r"ui\chud\spartan", "chud_definition", *b"chdt").unwrap();
    let hud = read_hud_definition(&reader, &tag);
    let curvature = read_hud_globals(&reader, 0).curvature(ScreenMode::FullscreenWide);
    assert!(super::layout::boot_length(&hud) > 1000.0);
    let boot_alpha = |motion: Motion| {
        lay_out(&hud, ScreenMode::FullscreenWide, &curvature, &default_states(), &super::layout::Values::default(), motion, &|_, _| Some(([32.0, 32.0], [32.0, 32.0])))
            .into_iter()
            .filter(|quad| hud.collections[quad.collection].base.name == "boot_sequence")
            // Slid off the screen counts as hidden: the wipes end 400
            // pixels away.
            .filter(|quad| {
                let [x, y] = quad.transform.apply([0.5, 0.5]);
                (0.0..=1280.0).contains(&x) && (0.0..=720.0).contains(&y)
            })
            .map(|quad| quad.alpha)
            .fold(0.0, f32::max)
    };
    let settled = f32::INFINITY;
    assert!(boot_alpha(Motion { animate: true, boot: Some(300.0), clock: 300.0 }) > 0.0);
    assert_eq!(boot_alpha(Motion { animate: true, boot: None, clock: settled }), 0.0);
    assert_eq!(boot_alpha(Motion::STILL), 0.0);
}

/// Halo 3's Spartan HUD reads as Reach's does: its placements straight off
/// each widget's base, its states from flag words, and its globals' sphere bending
/// the corners onto the safe area's.
#[test]
fn halo_3s_spartan_hud_reads_and_lays_out() {
    use super::layout::{default_states, lay_out};
    use super::read::{ScreenMode, read_hud_definition, read_hud_globals};
    use crate::app::model_preview::load::TagReader;
    let Some(source) = kit_source(GameId::Halo3) else {
        return;
    };
    let reader = TagReader::new(&source);
    let tag = reader.load(r"ui\chud\spartan", "chud_definition", *b"chdt").unwrap();
    let hud = read_hud_definition(&reader, &tag);
    let tracker = hud.collections.iter().find(|collection| collection.base.name == "motion_tracker").unwrap();
    let placement = &tracker.base.placements[0];
    assert_eq!(placement.anchor, "bottom left");
    // Offsets count down the screen, as Reach's do.
    assert_eq!(placement.offset, [5.0, 3.0]);
    // The shield meter waits on its shield, among other states.
    let shield = hud.collections.iter().find(|collection| collection.base.name == "shield_meter").unwrap();
    assert!(shield.base.states.active.iter().flatten().any(|condition| condition.name == "shield available"));
    let globals = read_hud_globals(&reader, 0);
    let curvature = globals.curvature(ScreenMode::FullscreenWide);
    let sphere = curvature.sphere.unwrap();
    for (corner, expected) in [([0.0, 0.0], [-1.0, -1.0]), ([1.0, 1.0], [1.0, 1.0])] {
        let bent = sphere.bend(corner);
        assert!((bent[0] - expected[0]).abs() < 1e-3 && (bent[1] - expected[1]).abs() < 1e-3, "{bent:?}");
    }
    assert!(curvature.grenade_spacing > 0.0);
    let quads = lay_out(&hud, ScreenMode::FullscreenWide, &curvature, &default_states(), &super::layout::Values::default(), super::layout::Motion::STILL, &|_, _| Some(([32.0, 32.0], [32.0, 32.0])));
    assert!(quads.len() > 5, "{}", quads.len());
}

/// Halo 2's Master Chief HUD: its widgets gathered by anchor, placed by
/// their own offsets, shown by `[Y]` words any of whose bits will do and
/// hidden by any `[N]` bit, on a flat screen 960 units high.
#[test]
fn halo_2s_master_chief_hud_reads_and_lays_out() {
    let Some(source) = kit_source(crate::core::game::GameId::Halo2) else {
        return;
    };
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let tag = h2_hud(&reader, "masterchief", r"objects\characters\unsc\masterchief\masterchief");
    let hud = super::read_h2::read_h2_hud_definition(&tag, super::read::ScreenMode::FullscreenWide);
    let widget = |name: &str| {
        hud.collections
            .iter()
            .flat_map(|collection| &collection.widgets)
            .find(|widget| widget.base.name == name)
            .unwrap()
    };
    let shield = widget("shield_meter");
    assert_eq!(shield.base.placements[0].anchor, "motion sensor");
    assert_eq!(shield.base.placements[0].offset, [-1.0, -192.0]);
    assert!(shield.base.states.active.iter().flatten().any(|state| state.name == "shield enabled"));
    assert!(shield.base.states.hidden.iter().flatten().any(|state| state.name == "binoculars enabled"));
    assert!(shield.base.h2_shader.is_some());
    // The frag panel shows only with frag grenades picked.
    let frag = widget("frag_grenade_default");
    assert!(frag.base.states.active.iter().flatten().any(|state| state.name == "grenade type is frag"));
    let globals = super::read_h2::h2_hud_globals();
    let curvature = globals.curvature(super::read::ScreenMode::FullscreenWide);
    assert_eq!(curvature.virtual_size[1], 960.0);
    assert_eq!(super::layout::anchor_point("health and shield", &curvature), [curvature.virtual_size[0] - 48.0, 48.0]);
    let laid_out = super::layout::lay_out(
        &hud,
        super::read::ScreenMode::FullscreenWide,
        &curvature,
        &super::layout::default_states(),
        &Default::default(),
        super::layout::Motion::STILL,
        &|_, _| Some(([10.0, 10.0], [10.0, 10.0])),
    );
    assert!(laid_out.len() >= 4, "{} widgets drawn", laid_out.len());
}

/// A Halo 2 HUD definition: the stock kit keeps it at `ui\hud\<name>`,
/// some kits (Halo 2 Rebalanced's) beside its object at `elsewhere`.
fn h2_hud(reader: &crate::app::model_preview::load::TagReader, name: &str, elsewhere: &str) -> std::sync::Arc<blam_tags::TagFile> {
    let stock = format!(r"ui\hud\{name}");
    reader
        .load(&stock, "new_hud_definition", *b"nhdt")
        .or_else(|_| reader.load(elsewhere, "new_hud_definition", *b"nhdt"))
        .unwrap_or_else(|error| panic!("{name}'s HUD, at {stock} or {elsewhere}: {error}"))
}

/// Halo 2's font files decode, and its HUD numbers draw in them. The
/// stock kit ships no `h2_fonts` folder, so it's skipped without one.
#[test]
fn halo_2s_fonts_read_their_glyphs() {
    let Some(root) = kit_root(GameId::Halo2).and_then(|tags| tags.parent().map(std::path::Path::to_path_buf)) else { return };
    if crate::core::folder_merge::matching_path_under(&root, &["h2_fonts"]).ok().flatten().is_none() {
        eprintln!("skipped: no h2_fonts folder in the Halo 2 kit");
        return;
    }
    let font = crate::core::h2_font::H2Font::load(&root, 0).expect("font slot 0 loads");
    for digit in '0'..='9' {
        let glyph = font.glyph(digit).expect("every digit has a glyph");
        assert_eq!(glyph.rgba.len(), glyph.width * glyph.height * 4);
        assert!(glyph.rgba.chunks(4).any(|texel| texel[3] > 200), "{digit} has ink");
    }
    assert!(font.glyph('\u{4e00}').is_none(), "a character the font lacks has no glyph");
}

#[test]
fn halo_ces_unit_and_weapon_huds_read_their_elements() {
    use super::read_ce::{CeLook, load_ce_hud};
    use crate::app::model_preview::load::TagReader;
    let Some(source) = kit_source(GameId::HaloCe) else { return };
    let reader = TagReader::new(&source);
    let unit = load_ce_hud(&reader, r"ui\hud\cyborg", super::read::ScreenMode::FullscreenWide).expect("the Cyborg's HUD");
    let shield = unit
        .collections
        .iter()
        .flat_map(|collection| &collection.widgets)
        .find(|widget| widget.base.name == "shield meter")
        .expect("a shield meter");
    // Anchored top right, 14 in from the right edge.
    let placement = &shield.base.placements[0];
    assert_eq!((placement.anchor.as_str(), placement.offset, placement.origin), ("top right", [-14.0, 0.0], [1.0, -1.0]));
    assert!(matches!(&shield.base.ce, Some(CeLook::Meter { input, .. }) if input == "unit shield"));
    // The motion sensor sits at the bottom left.
    let sensor = unit.collections.iter().find(|collection| collection.base.name == "motion sensor").expect("a motion sensor");
    assert!(sensor.widgets.iter().all(|widget| widget.base.placements[0].anchor == "bottom left"));
    // Its offset of 20 counts down the screen, as every CE offset does.
    assert_eq!(sensor.widgets[0].base.placements[0].offset, [20.0, 20.0]);
    // The assault rifle's HUD and its child's: statics, overlays and its
    // aiming crosshair at the centre.
    let weapon = load_ce_hud(&reader, r"weapons\assault rifle\assault rifle", super::read::ScreenMode::FullscreenWide).expect("the rifle's HUD");
    let names: Vec<&str> = weapon.collections.iter().map(|collection| collection.base.name.as_str()).collect();
    assert!(names.contains(&"weapon") && names.contains(&"crosshair"), "{names:?}");
    // Its total ammo, from the child HUD, starts a digit cell (24) left of
    // its offset of 58, three digits with leading zeros; the split-screen
    // numbers are left out.
    let numbers: Vec<_> = weapon
        .collections
        .iter()
        .flat_map(|collection| &collection.widgets)
        .filter_map(|widget| match &widget.kind {
            super::read::WidgetKind::Text { input, format, .. } => Some((input.as_str(), format.digits, widget.base.placements[0].offset)),
            super::read::WidgetKind::Bitmap { .. } => None,
        })
        .collect();
    assert_eq!(numbers, [("weapon total ammo", 3, [34.0, 6.0])]);
    // The digits make a font: every digit, written a screen digit width
    // (18) apart, the last as wide as its sprite.
    let text = super::text::HudText::read(&reader, &weapon, &super::read_ce::ce_hud_globals());
    let image = text.image(0, "0123456789").expect("the digits");
    assert!(image.size[0] > 9.0 * 18.0 && image.size[0] < 9.0 * 18.0 + 48.0, "{:?}", image.size);
    // A point is narrower than a digit (12 to 18).
    let width = |written: &str| text.image(0, written).expect("the digits").size[0];
    assert_eq!(width("1.1") - width("11"), 12.0);
    // Split screen shows its own numbers in place of the full screen's.
    let split = load_ce_hud(&reader, r"weapons\assault rifle\assault rifle", super::read::ScreenMode::Halfscreen).expect("the rifle's HUD");
    let offsets: Vec<_> = split
        .collections
        .iter()
        .flat_map(|collection| &collection.widgets)
        .filter(|widget| matches!(widget.kind, super::read::WidgetKind::Text { .. }))
        .map(|widget| widget.base.placements[0].offset)
        .collect();
    assert!(!offsets.is_empty() && offsets != [[34.0, 6.0]], "{offsets:?}");
}

/// A Halo 2 widget draws the sequence, font and text size it names for the
/// screen it is on: split screen's are its own, and -1 draws nothing.
#[test]
fn halo_2s_split_screens_have_sprites_and_text_of_their_own() {
    use super::read::{ScreenMode, WidgetKind};
    use blam_tags::TagFieldData;
    let mut tag = blam_tags::TagFile::new(crate::app::loose_fixture::definition("halo2_mcc", "new_hud_definition")).unwrap();
    for block in ["bitmap widgets", "text widgets"] {
        tag.root_mut().field_path_mut(block).unwrap().as_block_mut().unwrap().add_element();
    }
    let mut set = |path: &str, value: TagFieldData| {
        tag.root_mut().field_path_mut(path).unwrap_or_else(|| panic!("no {path}")).set(value).unwrap();
    };
    let plate = blam_tags::TagReferenceData { group_tag_and_name: Some((u32::from_be_bytes(*b"bitm"), "ui\\plate".to_owned())) };
    set("bitmap widgets[0]/bitmap", TagFieldData::TagReference(plate));
    set("bitmap widgets[0]/fullscreen sequence index", TagFieldData::CharInteger(2));
    set("bitmap widgets[0]/halfscreen sequence index", TagFieldData::CharInteger(7));
    set("bitmap widgets[0]/quarterscreen sequence index", TagFieldData::CharInteger(-1));
    set("text widgets[0]/halfscreen scale", TagFieldData::Real(0.75));
    set("text widgets[0]/halfscreen font index", TagFieldData::CharEnum { value: 1, name: None });
    let read = |mode: ScreenMode| {
        let hud = super::read_h2::read_h2_hud_definition(&tag, mode);
        let (mut sprite, mut text) = (None, None);
        for widget in hud.collections.iter().flat_map(|collection| &collection.widgets) {
            match &widget.kind {
                WidgetKind::Bitmap { bitmap, sequence, .. } => sprite = bitmap.as_ref().map(|_| *sequence),
                WidgetKind::Text { font, .. } => {
                    let placement = super::layout::placement_for(&widget.base.placements, mode).unwrap();
                    text = Some((*font, super::layout::scale_of(placement)));
                }
            }
        }
        (sprite, text)
    };
    assert_eq!(read(ScreenMode::FullscreenWide), (Some(2), Some((6, [1.0, 1.0]))));
    assert_eq!(read(ScreenMode::Halfscreen), (Some(7), Some((8, [0.75, 0.75]))));
    assert_eq!(read(ScreenMode::QuarterscreenWide), (None, Some((6, [1.0, 1.0]))));
    // A window of a split screen is half the original's 480 units high, and
    // keeps the full screen's margins.
    let globals = super::read_h2::h2_hud_globals();
    let full = globals.curvature(ScreenMode::FullscreenWide);
    let half = globals.curvature(ScreenMode::Halfscreen);
    let quarter = globals.curvature(ScreenMode::QuarterscreenWide);
    assert_eq!((full.virtual_size, full.anchor_inset), ([1707.0, 960.0], [48.0, 48.0]));
    assert_eq!((half.virtual_size, half.anchor_inset), ([853.0, 240.0], [24.0, 24.0]));
    assert_eq!((quarter.virtual_size, quarter.anchor_inset), ([427.0, 240.0], [24.0, 24.0]));
}

/// With `BLAM_TEST_H2EK`: Halo 2's widget effects scale, turn and move a
/// widget by their functions, read with the game values its inputs name.
#[test]
fn halo_2s_widget_effects_scale_turn_and_move() {
    use super::layout::{Pose, Values};
    let Some(source) = kit_source(GameId::Halo2) else {
        return;
    };
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let effect = |path: (&str, &str), name: &str| {
        let tag = h2_hud(&reader, path.0, path.1);
        let hud = super::read_h2::read_h2_hud_definition(&tag, super::read::ScreenMode::FullscreenWide);
        let widget = hud.collections.iter().flat_map(|collection| &collection.widgets).find(|widget| widget.base.name == name).unwrap();
        (widget.base.clone(), widget.base.h2_effect.clone().expect("an effect"))
    };
    let mut values = Values::default();
    // The battle rifle's headshot crosshair grows 1.1 times its input 4.
    let (base, headshot) = effect(("battle_rifle", r"objects\weapons\rifle\battle_rifle\battle_rifle"), "crosshair_headshot");
    let input = base.reads().next().unwrap().clone();
    values.0.insert(input, 1.0);
    let mut pose = Pose::REST;
    headshot.apply(&mut pose, &values, f32::INFINITY);
    assert!((pose.scale[0] - 1.1).abs() < 1e-4 && (pose.scale[1] - 1.1).abs() < 1e-4, "{pose:?}");
    assert_eq!(pose.rotation, 0.0);
    // The warthog's pointer turns a whole turn, clockwise, over its input
    // 2, its scale and offset functions left unapplied.
    let (base, pointer) = effect(("warthog", r"objects\vehicles\warthog\warthog"), "pointer");
    assert!(pointer.scale.is_none() && pointer.offset.is_none());
    let input = base.reads().next().unwrap().clone();
    values.0.insert(input, 0.25);
    let mut pose = Pose::REST;
    pointer.apply(&mut pose, &values, f32::INFINITY);
    assert!((pose.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "{pose:?}");
}

/// With `BLAM_TEST_H2EK` and `BLAM_TEST_HCEEK`: Halo 2's and CE's widgets
/// say where Edit mode writes a move, as their own fields rather than a
/// `placement data` element.
#[test]
fn halo_2_and_ce_widgets_name_the_fields_a_move_writes() {
    use crate::app::model_preview::load::TagReader;
    let find = |hud: &super::read::HudDefinition, name: &str| {
        hud.collections.iter().flat_map(|collection| &collection.widgets).find(|widget| widget.base.name == name).cloned().unwrap()
    };
    if let Some(source) = kit_source(GameId::Halo2) {
        let reader = TagReader::new(&source);
        let tag = h2_hud(&reader, "battle_rifle", r"objects\weapons\rifle\battle_rifle\battle_rifle");
        let hud = super::read_h2::read_h2_hud_definition(&tag, super::read::ScreenMode::FullscreenWide);
        let meter = find(&hud, "ammo_meter_single");
        // Each screen mode's offset and registration point, of the widget.
        let fullscreen = &meter.base.placements[0];
        let write = fullscreen.write.as_deref().expect("a write");
        assert_eq!((write.offset.as_str(), write.origin.as_deref()), ("fullscreen offset", Some("fullscreen registration point")));
        assert_eq!(write.stored(fullscreen.offset), fullscreen.offset);
        let at = meter.base.fields_at.as_deref().expect("its fields");
        assert_eq!((at.hud.as_deref(), at.steps.as_slice(), at.run), (None, &[("bitmap widgets", meter.source.1)][..], None));
    }
    if let Some(source) = kit_source(GameId::HaloCe) {
        let reader = TagReader::new(&source);
        let unit = super::read_ce::load_ce_hud(&reader, r"ui\hud\cyborg", super::read::ScreenMode::FullscreenWide).unwrap();
        // The shield meter, a fixed run of the unit HUD's fields: its
        // anchor offset counts inward from the right edge.
        let shield = find(&unit, "shield meter");
        let placement = &shield.base.placements[0];
        assert_eq!(placement.write.as_deref().unwrap().stored(placement.offset), [14.0, 0.0]);
        assert!(shield.base.fields_at.as_deref().is_some_and(|at| at.steps.is_empty() && at.run.is_some()));
        // The rifle's ammo count is its child HUD's, a digit cell left of
        // its anchor offset of 58.
        let weapon = super::read_ce::load_ce_hud(&reader, r"weapons\assault rifle\assault rifle", super::read::ScreenMode::FullscreenWide).unwrap();
        let count = find(&weapon, "number 0");
        let placement = &count.base.placements[0];
        assert_eq!(placement.write.as_deref().unwrap().stored(placement.offset), [58.0, 6.0]);
        let at = count.base.fields_at.as_deref().unwrap();
        assert_eq!((at.hud.as_deref(), at.steps.as_slice()), (Some(r"ui\hud\master rounds"), &[("number elements", 0)][..]));
    }
}

/// The options of the enum or flags `field_enum` in a game's definitions,
/// as the editors show them.
fn options(game: &str, group: &str, field_enum: &str) -> Vec<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions").join(game).join(format!("{group}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let definition: serde_json::Value = serde_json::from_str(&text).unwrap();
    let options = definition["enums_flags"][field_enum]["options"].as_array().unwrap_or_else(|| panic!("{game} {group}: {field_enum}"));
    options.iter().map(|option| super::read::plain(option.as_str().unwrap())).collect()
}

/// Every game value that rests at nothing is spelled as a game's input
/// list spells it, but the few Halo 2's shaders name themselves.
#[test]
fn rest_values_are_named_as_the_games_name_them() {
    let gen3 = ["halo3_mcc", "halo3odst_mcc", "haloreach_mcc"];
    let mut names: Vec<String> =
        gen3.iter().flat_map(|game| options(game, "chud_definition", "chud_render_external_input_enum")).collect();
    names.extend(options("halo2_mcc", "new_hud_definition", "input 1"));
    let shaders = [super::layout::ELITE, "emblem_toggle_foreground", "hud_wp_theta", "hud_wp_os_amt"];
    for rest in super::layout::AT_REST {
        assert!(names.iter().any(|name| name == rest) || shaders.contains(rest), "no game has {rest:?}");
    }
}

/// Halo 3's, ODST's and Reach's `window state` and `res flags` options all
/// name a screen mode, whatever order they come in.
#[test]
fn every_window_state_names_a_screen_mode() {
    for (game, field_enum) in [
        ("halo3_mcc", "chud_window_state_enum"),
        ("halo3odst_mcc", "chud_window_state_enum"),
        ("haloreach_mcc", "chud_curvature_res_flags"),
    ] {
        for option in options(game, "chud_definition", field_enum) {
            assert!(super::read::ScreenMode::named(&option).is_some(), "{game}: {option:?}");
        }
    }
}

/// With the gen3 kits set: every shader type a kit's HUDs use finds its
/// file in the kit's HUD globals by name.
#[test]
fn every_huds_shaders_are_found_by_name() {
    for game in [GameId::HaloReach, GameId::Halo3, GameId::Halo3Odst] {
        let Some((source, root)) = kit_source(game).zip(kit_root(game)) else { continue };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let globals = super::read::read_hud_globals(&reader, 0);
        let folder = crate::core::folder_merge::matching_path_under(&root, &["ui", "chud"]).unwrap().expect("the kit's HUDs");
        let mut read = 0;
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "chud_definition") {
                continue;
            }
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let Ok(tag) = reader.load(&format!(r"ui\chud\{name}"), "chud_definition", *b"chdt") else { continue };
            read += 1;
            let hud = super::read::read_hud_definition(&reader, &tag);
            for render in hud.collections.iter().flat_map(|collection| &collection.widgets).filter_map(|widget| widget.base.render.as_ref()) {
                assert!(globals.shader_file(render).is_some(), "{game:?} {name}: no file for {:?}", render.shader_name);
            }
        }
        assert!(read > 0, "{game:?}: no HUDs read");
    }
}

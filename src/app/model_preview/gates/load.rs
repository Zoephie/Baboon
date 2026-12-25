//! G-load: each object of [`LOAD_SET`] loads to what it did before.

use super::*;
use crate::app::model_preview::harness::kit::try_kit_preview_with;

/// A game, whose kit [`kit_root`](crate::app::model_preview::harness::kit::kit_root)
/// finds, and its objects by path, group and tag.
pub(in crate::app::model_preview) type LoadGate = (GameId, &'static [(&'static str, &'static str, &'static [u8; 4])]);

/// The objects each game loads: a biped, weapons and vehicles, chosen to reach
/// as many of the preview's features as one load can.
pub(in crate::app::model_preview) const LOAD_SET: &[LoadGate] = &[
    (
        GameId::HaloCe,
        &[
            ("characters\\cyborg\\cyborg", "biped", b"bipd"),
            ("vehicles\\warthog\\warthog", "vehicle", b"vehi"),
            ("vehicles\\banshee\\banshee", "vehicle", b"vehi"),
            ("weapons\\plasma rifle\\plasma rifle", "weapon", b"weap"),
            ("weapons\\assault rifle\\assault rifle", "weapon", b"weap"),
        ],
    ),
    (
        GameId::Halo2,
        &[
            (
                "objects\\characters\\masterchief\\masterchief",
                "biped",
                b"bipd",
            ),
            ("objects\\characters\\elite\\elite", "biped", b"bipd"),
            (
                "objects\\weapons\\rifle\\plasma_rifle\\plasma_rifle",
                "weapon",
                b"weap",
            ),
            ("objects\\vehicles\\warthog\\warthog", "vehicle", b"vehi"),
            ("objects\\vehicles\\banshee\\banshee", "vehicle", b"vehi"),
        ],
    ),
    (
        GameId::Halo3,
        &[
            (
                "objects\\characters\\masterchief\\masterchief",
                "biped",
                b"bipd",
            ),
            ("objects\\characters\\cortana\\cortana", "biped", b"bipd"),
            (
                "objects\\weapons\\rifle\\assault_rifle\\assault_rifle",
                "weapon",
                b"weap",
            ),
            (
                "objects\\weapons\\pistol\\plasma_pistol\\plasma_pistol",
                "weapon",
                b"weap",
            ),
            ("objects\\vehicles\\warthog\\warthog", "vehicle", b"vehi"),
            ("objects\\vehicles\\phantom\\phantom", "vehicle", b"vehi"),
        ],
    ),
    (
        GameId::Halo3Odst,
        &[
            ("objects\\characters\\odst\\odst", "biped", b"bipd"),
            (
                "objects\\characters\\odst_recon\\odst_recon",
                "biped",
                b"bipd",
            ),
            (
                "objects\\weapons\\rifle\\smg_silenced\\smg_silenced",
                "weapon",
                b"weap",
            ),
            ("objects\\vehicles\\phantom\\phantom", "vehicle", b"vehi"),
            (
                "objects\\vehicles\\brute_chopper\\brute_chopper",
                "vehicle",
                b"vehi",
            ),
        ],
    ),
    (
        GameId::HaloReach,
        &[
            ("objects\\characters\\spartans\\spartans", "biped", b"bipd"),
            ("objects\\characters\\elite\\elite", "biped", b"bipd"),
            (
                "objects\\weapons\\rifle\\assault_rifle\\assault_rifle",
                "weapon",
                b"weap",
            ),
            (
                "objects\\weapons\\melee\\energy_sword\\energy_sword",
                "weapon",
                b"weap",
            ),
            (
                "objects\\vehicles\\human\\warthog\\warthog",
                "vehicle",
                b"vehi",
            ),
            (
                "objects\\vehicles\\covenant\\banshee\\banshee",
                "vehicle",
                b"vehi",
            ),
        ],
    ),
    (
        GameId::Halo4,
        &[
            (
                "objects\\characters\\storm_masterchief\\storm_masterchief",
                "biped",
                b"bipd",
            ),
            (
                "objects\\characters\\storm_cortana\\storm_cortana",
                "biped",
                b"bipd",
            ),
            (
                "objects\\weapons\\rifle\\storm_assault_rifle\\storm_assault_rifle",
                "weapon",
                b"weap",
            ),
            (
                "objects\\vehicles\\human\\storm_warthog\\storm_warthog",
                "vehicle",
                b"vehi",
            ),
            (
                "objects\\vehicles\\covenant\\storm_banshee\\storm_banshee",
                "vehicle",
                b"vehi",
            ),
        ],
    ),
];

/// A line per field of the preview, and for each game's group of fields a line
/// per field in it, named `preview.group.field`, as though the group's fields
/// were the preview's own (as they were before they were grouped).
fn preview_lines(out: &mut String, preview: &blam_sim::models::models::LoadedRenderModel) {
    const GROUPS: [&str; 6] = ["h2", "gen3", "h3", "reach", "h4", "ce"];
    field_lines_grouped(out, "preview", preview, &GROUPS);
}

/// `preview`'s lines with the compiled passes the load keeps beside the
/// model (`data.passes`) written where they were the model's own fields, as
/// the baselines name them: Reach's `light_passes` after its `cheap_lights`,
/// Halo 4's `light_passes` after its `cheap_lights` and `flare_pass` after
/// its `flares`. Each is hashed as a field line is: its `Debug` text with
/// the comma that ended it among the group's fields.
fn pass_lines(out: &mut String, preview: &str, passes: &blam_render::render_methods::render_method_submit::ObjectPasses) {
    for row in preview.lines() {
        out.push_str(row);
        out.push('\n');
        let name = row.split(' ').next().unwrap_or("");
        match name {
            "preview.reach.cheap_lights" => line(out, "preview.reach.light_passes", &format!("{},", debug_text(&passes.reach_light_passes))),
            "preview.h4.cheap_lights" => line(out, "preview.h4.light_passes", &format!("{},", debug_text(&passes.h4_light_passes))),
            "preview.h4.flares" => line(out, "preview.h4.flare_pass", &format!("{},", debug_text(&passes.h4_flare_pass))),
            _ => {}
        }
    }
}

/// What a load produced, without the ids that count loads.
fn load_snapshot(data: &ModelPreviewData) -> String {
    let mut out = String::new();
    line(&mut out, "render_model_path", &data.render_model_path);
    let mut preview = String::new();
    preview_lines(&mut preview, &data.model);
    pass_lines(&mut out, &preview, &data.passes);
    for variant in &data.variants {
        let mut regions: Vec<_> = variant.regions.iter().collect();
        regions.sort();
        let mut hidden: Vec<_> = variant.hidden_regions.iter().collect();
        hidden.sort();
        let text = format!(
            "{} {} {}",
            debug_text(&regions),
            debug_text(&hidden),
            debug_text(&variant.muted_nodes)
        );
        line(&mut out, &format!("variant {}", variant.name), &text);
    }
    line(
        &mut out,
        "default_variant",
        &debug_text(&data.default_variant),
    );
    line(&mut out, "change_colors", &debug_text(&data.change_colors));
    line(
        &mut out,
        "ce_object_functions",
        &debug_text(&data.ce.functions),
    );
    line(&mut out, "ce_attached", &debug_text(&data.ce.attached));
    line(&mut out, "ce_weapons", &debug_text(&data.ce.weapons));
    line(
        &mut out,
        "object_functions",
        &debug_text(&data.object_functions),
    );
    line(&mut out, "weapons", &debug_text(&data.weapons));
    line(&mut out, "attached", &debug_text(&data.attached));
    line(&mut out, "scenario_bsps", &debug_text(&data.scenario_bsps));
    line(&mut out, "notes", &debug_text(&data.notes));
    out
}

/// G-load: each object of [`LOAD_SET`] loads to what it did before.
#[test]
fn gate_load() {
    let Some(dir) = gate_dir() else {
        eprintln!("skipping: BABOON_GATE_DIR is not set");
        return;
    };
    let mut failures = Vec::new();
    for (game, objects) in LOAD_SET {
        let Some(root) = crate::app::model_preview::harness::kit::kit_root(*game) else {
            continue;
        };
        let mut snapshot = String::new();
        // An object that will not load is reported with the rest, and keeps
        // its game from blessing half a set.
        let mut unloaded = Vec::new();
        for (path, extension, group) in *objects {
            eprintln!("{game:?} {path}.{extension}: loading");
            let started = std::time::Instant::now();
            let settings = crate::app::model_preview::load::PreviewLoadSettings::default();
            let data = match try_kit_preview_with(&root, *game, path, extension, **group, &settings) {
                Ok(data) => data,
                Err(error) => {
                    unloaded.push(format!("{game:?} {path}: {error}"));
                    continue;
                }
            };
            let loaded = started.elapsed();
            // Each line names its object, so a report says whose field moved.
            let object = path.rsplit('\\').next().unwrap_or(path);
            for row in load_snapshot(&data).lines() {
                let _ = writeln!(snapshot, "{object}.{extension} {row}");
            }
            eprintln!(
                "{path}: load {loaded:.1?}, snapshot {:.1?}",
                started.elapsed() - loaded
            );
        }
        if !unloaded.is_empty() {
            failures.extend(unloaded);
            continue;
        }
        if let Err(report) =
            bless_or_compare(&dir.join("load"), &format!("{game:?}.txt"), &snapshot)
        {
            failures.push(report);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Objects the flag-name gate loads beside [`LOAD_SET`], for names only
/// newer tag layouts carry: they stay out of the load gate's snapshots.
/// Halo 4's fuel rod bolt carries a tracer saved after `tracerAppearanceFlags`
/// gained `can render low res`; the banshee's tracers predate it. Turf's
/// hornet is the only Halo 3 object with a flare saved after its reflections'
/// `flags` gained `use legacy H3 flares system`.
const FLAG_ONLY_SET: &[LoadGate] = &[
    (
        GameId::Halo4,
        &[(
            "objects\\weapons\\support_high\\storm_fuel_rod_cannon\\projectiles\\flak_bolt",
            "projectile",
            b"proj",
        )],
    ),
    (
        GameId::Halo3,
        &[("objects\\levels\\multi\\s3d_turf\\turf_hornet\\turf_hornet", "scenery", b"scen")],
    ),
];

/// Every flag name the preview's loaders read from a field over the objects
/// of [`LOAD_SET`] and [`FLAG_ONLY_SET`] is in that field's list in at least
/// one of them. A misspelt or stale name in product code reads unset forever
/// without an error, which the option gate's own table cannot see.
#[test]
fn every_flag_name_the_preview_reads_resolves_in_some_loaded_object() {
    use blam_sim::tag_files::tag_fields::name_reads;
    let mut resolved = std::collections::BTreeSet::new();
    let mut unresolved = std::collections::BTreeMap::new();
    let mut loaded = 0;
    for (game, objects) in LOAD_SET.iter().chain(FLAG_ONLY_SET) {
        let Some(root) = crate::app::model_preview::harness::kit::kit_root(*game) else {
            continue;
        };
        for (path, extension, group) in *objects {
            let (_, read) = name_reads::recording(|| kit_preview(&root, *game, path, extension, **group));
            loaded += 1;
            for (field, option, found) in read {
                if found {
                    resolved.insert((field, option));
                } else {
                    unresolved
                        .entry((field, option))
                        .or_insert_with(|| format!("{game:?} {path}"));
                }
            }
        }
    }
    if loaded == 0 {
        eprintln!("skipping: no editing kit is set");
        return;
    }
    let stale: Vec<String> = unresolved
        .iter()
        .filter(|(key, _)| !resolved.contains(*key))
        .map(|((field, option), first)| format!("{field} / {option} (first in {first})"))
        .collect();
    assert!(
        stale.is_empty(),
        "flag names no loaded object's field lists:\n{}",
        stale.join("\n")
    );
}

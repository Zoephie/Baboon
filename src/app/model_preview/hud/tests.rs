use crate::app::model_preview::gen3::shaders::Gen3Sources;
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
        let mut sources = Gen3Sources::new(&source);
        for file in chud_files(game) {
            match sources.chud_pass(&file) {
                Ok(_) => translated += 1,
                Err(error) => failures.push(format!("{game:?} {file}: {error}")),
            }
        }
    }
    for failure in &failures {
        eprintln!("FAIL {failure}");
    }
    eprintln!("translated {translated}");
    assert!(failures.is_empty(), "{} HUD shaders failed", failures.len());
}

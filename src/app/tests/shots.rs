use crate::core::format::TagNameIndexExt as _;
use super::*;

mod scenario_rotation;
mod object_rotation;

#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
impl Harness {
    /// A recording harness on a windowless wgpu device of its own, with the
    /// renderer installed on it as the app installs it: what
    /// [`Harness::shoot`] paints with. A shot is asked for by hand, so a
    /// machine with no adapter panics rather than skipping.
    pub(super) fn shooting() -> Self {
        let mut harness = Self::recording();
        let render_state = wgpu_render_state().expect("a wgpu adapter to shoot with");
        crate::app::model_preview::next::host::install(&harness.ctx, &render_state);
        if let Some(recording) = &mut harness.recording {
            recording.wgpu = Some(render_state);
        }
        harness
    }

    /// Paint the last frame, the 3D viewport included, through egui's wgpu
    /// renderer (its paint callbacks prepared and painted as eframe does)
    /// into an offscreen target, and save it as a PNG. Needs
    /// [`Harness::shooting`]. Nothing is shown, so this works with no
    /// screen: what a screenshot of the window would be, without one. While
    /// a preview's picture is not whole yet, frames run until it is, so the
    /// shot shows it drawn; a frame with no preview is shot as it is.
    pub(super) fn shoot(&mut self, path: &std::path::Path) {
        let render_state = self
            .recording
            .as_ref()
            .and_then(|recording| recording.wgpu.clone())
            .expect("a shooting harness (Harness::shooting)");
        let image = self.shoot_settled(&render_state);
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        image.save(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }

    /// [`Harness::shoot_wgpu`], running frames until the views have settled.
    /// The picture is of a frame built once they had: a view learns how its
    /// frame came out only when the shot prepares it, so the frame shot then
    /// was built on what the view knew before (a HUD whose pipelines were
    /// still being made draws its loading card in that frame).
    fn shoot_settled(&mut self, render_state: &eframe::egui_wgpu::RenderState) -> image::RgbaImage {
        let started = Instant::now();
        loop {
            let built_settled = self.unsettled_views().is_empty();
            let image = self.shoot_wgpu(render_state);
            let unsettled = self.unsettled_views();
            if built_settled && unsettled.is_empty() {
                return image;
            }
            if started.elapsed() > SHOT_SETTLE {
                let huds: Vec<&String> = unsettled.iter().filter(|(_, hud)| *hud).map(|(key, _)| key).collect();
                assert!(huds.is_empty(), "HUDs did not settle: {huds:?}");
                return image;
            }
            self.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The open pages whose previews do not show a whole picture yet, and
    /// whether each shows its HUD Preview. A HUD the renderer reports a
    /// problem with fails here: its picture would lack something.
    fn unsettled_views(&self) -> Vec<(String, bool)> {
        use crate::app::model_preview::state::ModelTagPanelTab;

        let mut unsettled = Vec::new();
        // The last frame painted no preview: nothing to wait for.
        if self.paint_callback_rects().is_empty() {
            return unsettled;
        }
        for kit in &self.app.model.kits {
            let view = &self.app.views[kit.id];
            for (_, tree) in view.tag_trees.iter() {
                for tile in tree.active_tiles() {
                    let Some(egui_tiles::Tile::Pane(key)) = tree.tiles.get(tile) else { continue };
                    let Some(tab) = view.caches.model_previews.get(key) else { continue };
                    // A HUD's own page shows its HUD Preview by `hud.open`
                    // (`editor::draw_tag`). `active_tab` is an object page's
                    // tab row: a HUD page resets it to Tag Fields each frame
                    // its preview is closed, and does not read it again.
                    let hud = tab.hud.open || tab.active_tab == ModelTagPanelTab::HudPreview;
                    // The fields are in front, whatever the preview last drew.
                    if !hud && tab.active_tab == ModelTagPanelTab::Fields {
                        continue;
                    }
                    let Some(pane) = tab.views.last_pane() else { continue };
                    if hud {
                        let problem = tab.views.report(pane, |report| report.problem.clone()).flatten();
                        assert_eq!(problem, None, "the HUD of {key}");
                    }
                    if !tab.views.settled() {
                        unsettled.push((key.clone(), hud));
                    }
                }
            }
        }
        unsettled
    }
}

/// The longest [`Harness::shoot`] waits for a view to settle.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
const SHOT_SETTLE: Duration = Duration::from_secs(120);

/// Opens a kit's `subtree` as the active kit, from the kit at `root`.
pub(super) fn install_kit_subtree(
    h: &mut Harness,
    root: &std::path::Path,
    game: GameId,
    subtree: &str,
) -> Vec<TagEntry> {
    let names = TagNameIndex::load_game(&locate_definitions_root(), game).expect("group names");
    // The kit's own separators, as a folder load names its tags.
    let subtree = subtree.replace('/', std::path::MAIN_SEPARATOR_STR);
    let entries = crate::core::source::scan_folder_subtree_entries(
        root,
        std::path::Path::new(&subtree),
        &names,
    )
    .expect("scan the kit");
    h.app.install_loaded_source(LoadedSourceData {
        // Only this scenario's subtree was enumerated. Treating that list
        // as complete makes a refresh report the rest of the kit as new
        // files during a camera benchmark.
        complete_scan: false,
        tree: crate::core::source::build_folder_directory_tree(root).unwrap(),
        ..LoadedSourceData::for_entries(
            format!("{game:?}"),
            TagSource::LooseFolder {
                root: root.to_owned(),
                game: Some(game),
                definitions_root: locate_definitions_root(),
            },
            Some(game),
            names,
            entries.clone(),
        )
    });
    entries
}

/// The entry of `entries` whose path ends `rel` (with its extension),
/// either separator and any letter case on either side, as the shot
/// variables are typed by hand.
fn entry_ending_with<'a>(entries: &'a [TagEntry], rel: &str) -> &'a TagEntry {
    let wanted = crate::core::tag_path::comparable(rel);
    entries
        .iter()
        .find(|entry| crate::core::tag_path::comparable(&entry.display_path).ends_with(&wanted))
        .unwrap_or_else(|| panic!("{rel} is not in the kit: {:?}", entries.first().map(|entry| &entry.display_path)))
}

/// Opens the tag of `entries` whose path ends `rel` (with its
/// extension), and runs frames until its model preview has loaded and
/// settled.
pub(super) fn open_model_page(h: &mut Harness, entries: &[TagEntry], rel: &str) -> String {
    let key = entry_ending_with(entries, rel).key.clone();
    h.app.select_entry(key.clone(), &h.ctx.clone());
    let started = Instant::now();
    loop {
        h.frame(Vec::new());
        // The page opens on its fields; the preview is its other tab.
        if h.painted.iter().any(|text| text == "Model Preview")
            && !h.painted.iter().any(|text| text.trim() == "Refresh Model")
        {
            h.click("Model Preview", 0);
        }
        let loaded = preview_page(h, &key).is_some_and(|page| page.object.job.is_none() && page.shown().is_some());
        if loaded && h.painted.iter().any(|text| text.trim() == "Refresh Model") {
            break;
        }
        assert!(started.elapsed().as_secs() < 120, "{rel} never loaded: {:?}", h.painted);
        std::thread::sleep(Duration::from_millis(10));
    }
    // Textures and the layout settle over a few more.
    for _ in 0..60 {
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(10));
    }
    key
}

/// Screenshots of the whole app with Reach's banshee imposter open, on
/// its own and beside its model, as PNGs in `BABOON_APP_SHOTS`, with
/// `BLAM_TEST_HREK` naming the kit's tags.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_the_banshee_imposter() {
    let (Some(dir), Ok(root)) = (
        std::env::var_os("BABOON_APP_SHOTS"),
        std::env::var("BLAM_TEST_HREK"),
    ) else {
        return;
    };
    // The kit's own separators, as a folder load would name its tags.
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    let mut h = Harness::shooting();
    h.frame(Vec::new());
    let entries = install_kit_subtree(
        &mut h,
        &root,
        GameId::HaloReach,
        "objects/vehicles/covenant/banshee",
    );
    let base = "objects/vehicles/covenant/banshee/banshee";
    open_model_page(&mut h, &entries, &format!("{base}.imposter_model"));
    h.shoot(&dir.join("app_banshee_imposter.png"));
    let key = open_model_page(&mut h, &entries, &format!("{base}.model"));
    h.shoot(&dir.join("app_banshee_model.png"));
    let id = h.app.model.kits[h.app.model.active].id;
    if let Some(page) = h.app.views[id].caches.model_previews.get_mut(&key) {
        page.object.show_imposter = true;
    }
    for _ in 0..10 {
        h.frame(Vec::new());
    }
    h.shoot(&dir.join("app_banshee_model_with_imposter.png"));
}

/// A shader page in its Simplified and Classic views, as
/// `shader_simplified.png` and `shader_classic.png` in `BABOON_APP_SHOTS`.
/// `BLAM_TEST_H2EK` names the kit's tags (any game's, with
/// `BABOON_SHOT_GAME`), and `BABOON_SHOT_TAG` the shader.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_a_shader_page() {
    let (Some(dir), Ok(root), Ok(tag)) = (
        std::env::var_os("BABOON_APP_SHOTS"),
        std::env::var("BLAM_TEST_H2EK"),
        std::env::var("BABOON_SHOT_TAG"),
    ) else {
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    let game = std::env::var("BABOON_SHOT_GAME")
        .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
    let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
    let mut h = Harness::shooting().with_theme(std::env::var_os("BABOON_SHOT_DARK").is_some());
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, game, &subtree);
    let key = entry_ending_with(&entries, &tag).key.clone();
    h.app.select_entry(key, &h.ctx.clone());
    frames_until(&mut h, "the shader page", |h| h.painted.iter().any(|text| text == "Classic"));
    h.idle(30);
    // BABOON_SHOT_SCROLL scrolls the page down by that many points first.
    let scroll = std::env::var("BABOON_SHOT_SCROLL").ok().map(|points| points.parse::<f32>().unwrap());
    let scroll_down = |h: &mut Harness| {
        if let Some(points) = scroll {
            h.frame(vec![pointer_at(egui::pos2(1000.0, 700.0))]);
            h.frame(vec![egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -points),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }]);
            h.idle(30);
        }
    };
    scroll_down(&mut h);
    h.shoot(&dir.join("shader_simplified.png"));
    h.click("Classic", 0);
    h.idle(30);
    h.shoot(&dir.join("shader_classic.png"));
}

/// The Help window on each of its tabs, as PNGs in `BABOON_APP_SHOTS`.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes pictures; run with BABOON_APP_SHOTS"]
fn app_shots_of_the_help_window() {
    let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    for (tab, name) in [
        (HelpPanelTab::About, "about"),
        (HelpPanelTab::Doc, "doc"),
        (HelpPanelTab::Tutorials, "tutorials"),
        (HelpPanelTab::ScriptDoc, "script_doc"),
        (HelpPanelTab::TagCompat, "tag_compat"),
        (HelpPanelTab::MapNames, "map_names"),
    ] {
        let mut h = Harness::shooting();
        h.frame(Vec::new());
        h.app.dialogs.open(HelpWindow::new(&h.app.help, tab));
        for _ in 0..6 {
            h.frame(Vec::new());
        }
        h.shoot(&dir.join(format!("help_{name}.png")));
    }
}

/// The Compare Tags window over a real weapon and an edited copy: changed
/// values, an added entry, a removed one and a move. With
/// `BABOON_APP_SHOTS` naming a folder for the pictures and
/// `BLAM_TEST_H3EK` the kit's tags.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes pictures; run with BABOON_APP_SHOTS and BLAM_TEST_H3EK"]
fn app_shots_of_the_compare_view() {
    let (Some(dir), Ok(root)) = (
        std::env::var_os("BABOON_APP_SHOTS"),
        std::env::var("BLAM_TEST_H3EK"),
    ) else {
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    // The block list, each edit's status and the diff as text, for
    // working out why a shot looks wrong; quiet unless asked for.
    let verbose = std::env::var_os("BABOON_SHOT_VERBOSE").is_some();
    let mut h = Harness::shooting();
    h.frame(Vec::new());
    let folder = "objects/weapons/rifle/assault_rifle";
    let entries = install_kit_subtree(&mut h, &root, GameId::Halo3, folder);
    let mut path = root.clone();
    for part in folder.split('/') {
        path.push(part);
    }
    path.push("assault_rifle.weapon");
    let bytes = std::fs::read(&path).expect("read the weapon");
    let shipped = TagFile::read_from_bytes(&bytes).expect("parse the weapon");
    let mut edited = TagFile::read_from_bytes(&bytes).expect("parse the weapon");
    let mut dirty = Dirty::default();
    for (field, value) in [
        ("magazines[0]/rounds loaded maximum", "36"),
        ("magazines[0]/rounds total initial", "200"),
        ("magazines[0]/flags", "3"),
        ("barrels[0]/shots per fire", "2"),
        ("barrels[0]/error angle", "1.5"),
    ] {
        let applied = crate::core::document::apply::apply_pending_edits(
            &mut edited,
            vec![PendingFieldEdit {
                path: field.to_owned(),
                input: value.to_owned(),
            }],
            &mut dirty,
            Some(GameId::Halo3),
        );
        if verbose {
            eprintln!("{field}: {:?}", applied.status);
        }
    }
    fn blocks(st: blam_tags::TagStruct<'_>, path: &str, out: &mut Vec<(String, usize)>) {
        for field in st.fields_all() {
            let here = crate::core::document::value::append_field_path(path, field.name());
            if let Some(block) = field.as_block() {
                out.push((here, block.len()));
            } else if let Some(inner) = field.as_struct() {
                blocks(inner, &here, out);
            }
        }
    }
    let mut found = Vec::new();
    blocks(edited.root(), "", &mut found);
    if verbose {
        eprintln!("{found:?}");
    }
    let path_of = |name: &str| {
        found
            .iter()
            .find(|(path, len)| path.rsplit('/').next() == Some(name) && *len > 1)
            .map(|(path, _)| path.clone())
    };
    let mut ops = vec![BlockOp {
        path: "barrels".to_owned(),
        kind: BlockEdit::Duplicate(0),
    }];
    if let Some(path) = path_of("attachments") {
        ops.push(BlockOp {
            path,
            kind: BlockEdit::Delete(0),
        });
    }
    if let Some(path) = path_of("first person") {
        ops.push(BlockOp {
            path,
            kind: BlockEdit::Reorder { order: vec![1, 0] },
        });
    }
    for op in ops {
        let status = crate::core::document::apply::apply_block_ops(&mut edited, vec![op], &mut dirty);
        if verbose {
            eprintln!("{status:?}");
        }
    }
    let results =
        crate::app::compare::tag_compare::comparison_results_with_missing(
            Some(&shipped),
            Some(&edited),
            &h.app.model.kits[h.app.model.active].names,
        );
    if verbose {
        eprintln!("{}", results.tree.copy_text("Before", "After"));
    }
    let kit = h.app.model.kits[h.app.model.active].id;
    let key = entries
        .iter()
        .find(|entry| entry.display_path.ends_with("assault_rifle.weapon"))
        .map(|entry| entry.key.clone())
        .unwrap_or_default();
    h.app.dialogs.open(TagDiffState {
        results: Some(results.clone()),
        ..TagDiffState::new(kit, key, TagCompareSource::File)
    });
    for _ in 0..6 {
        h.frame(Vec::new());
    }
    h.shoot(&dir.join("app_compare_collapsed.png"));
    if let Some(state) = h.app.dialogs.get_mut::<TagDiffState>() {
        state.view.expand_all(&results.tree.collapsible_entries());
    }
    for _ in 0..4 {
        h.frame(Vec::new());
    }
    h.shoot(&dir.join("app_compare_expanded.png"));
    crate::app::ui_kit::style::with_built_in(crate::app::ui_kit::themes::BuiltIn::Dark, || {
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h.shoot(&dir.join("app_compare_expanded_dark.png"));
    });
    // Only the added barrel open: its own blocks, named after barrels.
    if let Some(state) = h.app.dialogs.get_mut::<TagDiffState>() {
        state.view.clear();
        use crate::app::compare::DiffNode;
        let barrel = results.tree.nodes.iter().find_map(|node| match node {
            DiffNode::Group(group) if group.label == "barrels" => group.children.iter().find_map(|child| match child {
                DiffNode::Entry(entry) => Some(entry.id),
                _ => None,
            }),
            _ => None,
        });
        if let Some(barrel) = barrel {
            state.view.toggle(barrel, false);
        }
    }
    for _ in 0..4 {
        h.frame(Vec::new());
    }
    // Scrolled to the barrel, which opens below the window's edge.
    let over_list = egui::pos2(330.0, 600.0);
    h.frame(vec![egui::Event::PointerMoved(over_list)]);
    for _ in 0..12 {
        h.frame(vec![egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -150.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        }]);
    }
    for _ in 0..4 {
        h.frame(Vec::new());
    }
    h.shoot(&dir.join("app_compare_nested_blocks.png"));
}

/// A `BABOON_APP_SHOTS` shot of the AI Objectives page of `BABOON_SHOT_TAG`
/// (a `.scenario` under `BLAM_TEST_H2EK`'s tags, in `BABOON_SHOT_GAME`'s
/// kit), as `objectives_{theme}.png`; with `BABOON_SHOT_CLICK` (`x,y`, several
/// split by `;`), `objectives_{theme}_clicked.png` after them.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_ai_objectives() {
    let (Some(dir), Ok(root), Ok(tag)) =
        (std::env::var_os("BABOON_APP_SHOTS"), std::env::var("BLAM_TEST_H2EK"), std::env::var("BABOON_SHOT_TAG"))
    else {
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
    let game = std::env::var("BABOON_SHOT_GAME").map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
    let dark = std::env::var_os("BABOON_SHOT_DARK").is_some();
    let theme = if dark { "dark" } else { "light" };
    let mut h = Harness::shooting().with_theme(dark);
    // `BABOON_SHOT_SCREEN=<width>x<height>`: a bigger window, to see whole rows.
    if let Ok(size) = std::env::var("BABOON_SHOT_SCREEN") {
        let (w, h_) = size.split_once('x').expect("<width>x<height>");
        h.screen = egui::vec2(w.parse().expect("a width"), h_.parse().expect("a height"));
    }
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, game, &subtree);
    let key = entry_ending_with(&entries, &tag).key.clone();
    h.app.select_entry(key, &h.ctx.clone());
    let started = Instant::now();
    let mut clicked = false;
    loop {
        h.frame(Vec::new());
        if !clicked && h.painted.iter().any(|text| text.trim() == "AI Objectives") {
            h.click("AI Objectives", 0);
            clicked = true;
        }
        // `BABOON_SHOT_PAGE_ONLY`: any tag, shot on the page it opens on.
        if (clicked || std::env::var_os("BABOON_SHOT_PAGE_ONLY").is_some()) && started.elapsed().as_secs() > 3 {
            break;
        }
        assert!(started.elapsed().as_secs() < 120, "{tag} never showed: {:?}", h.painted);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.shoot(&dir.join(format!("objectives_{theme}.png")));
    let Ok(clicks) = std::env::var("BABOON_SHOT_CLICK") else {
        return;
    };
    // `r` before a click makes it a right-click; `h` only moves the pointer
    // there, to show what hovering does.
    for click in clicks.split(';') {
        if let Some(at) = click.trim().strip_prefix('h') {
            let (x, y) = at.split_once(',').expect("x,y");
            h.frame(vec![pointer_at(egui::pos2(x.trim().parse().unwrap(), y.trim().parse().unwrap()))]);
            for _ in 0..3 {
                h.frame(Vec::new());
            }
            continue;
        }
        let (button, click) = match click.trim().strip_prefix('r') {
            Some(rest) => (egui::PointerButton::Secondary, rest),
            None => (egui::PointerButton::Primary, click),
        };
        let (x, y) = click.split_once(',').expect("x,y");
        let target = egui::pos2(x.trim().parse().unwrap(), y.trim().parse().unwrap());
        let press = |pressed| egui::Event::PointerButton { pos: target, button, pressed, modifiers: egui::Modifiers::NONE };
        h.frame(vec![pointer_at(target)]);
        h.frame(vec![press(true)]);
        h.frame(vec![press(false)]);
        for _ in 0..10 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    h.shoot(&dir.join(format!("objectives_{theme}_clicked.png")));
}

/// `BABOON_APP_SHOTS` shot of the Bitmap Preview of `BABOON_SHOT_TAG` (a
/// `.bitmap` under `BLAM_TEST_H2EK`'s tags, in `BABOON_SHOT_GAME`'s kit),
/// as `bitmap_{theme}.png`; with `BABOON_SHOT_DRAG` and `BABOON_SHOT_CLICK`
/// as the Model Preview's, `bitmap_{theme}_clicked.png` after them.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_a_bitmap_preview() {
    let (Some(dir), Ok(root), Ok(tag)) =
        (std::env::var_os("BABOON_APP_SHOTS"), std::env::var("BLAM_TEST_H2EK"), std::env::var("BABOON_SHOT_TAG"))
    else {
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
    let game = std::env::var("BABOON_SHOT_GAME").map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
    let dark = std::env::var_os("BABOON_SHOT_DARK").is_some();
    let theme = if dark { "dark" } else { "light" };
    let mut h = Harness::shooting().with_theme(dark);
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, game, &subtree);
    let key = entry_ending_with(&entries, &tag).key.clone();
    h.app.select_entry(key, &h.ctx.clone());
    let started = Instant::now();
    loop {
        h.frame(Vec::new());
        if h.painted.iter().any(|text| text == "Bitmap Preview") && !h.painted.iter().any(|text| text.trim() == "Refresh Bitmap") {
            h.click("Bitmap Preview", 0);
        }
        if h.painted.iter().any(|text| text.trim() == "Refresh Bitmap") {
            break;
        }
        assert!(started.elapsed().as_secs() < 60, "{tag} never showed: {:?}", h.painted);
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..30 {
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(10));
    }
    h.shoot(&dir.join(format!("bitmap_{theme}.png")));
    if let Ok(drags) = std::env::var("BABOON_SHOT_DRAG") {
        for drag in drags.split(';') {
            let parts: Vec<f32> = drag.split(',').map(|part| part.trim().parse().unwrap()).collect();
            h.drag(egui::pos2(parts[0], parts[1]), egui::vec2(parts[2] - parts[0], parts[3] - parts[1]));
        }
    }
    if let Ok(click) = std::env::var("BABOON_SHOT_CLICK") {
        let (x, y) = click.split_once(',').expect("x,y");
        let target = egui::pos2(x.trim().parse().unwrap(), y.trim().parse().unwrap());
        h.frame(vec![pointer_at(target)]);
        h.frame(vec![primary(target, true)]);
        h.frame(vec![primary(target, false)]);
    }
    for _ in 0..20 {
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(10));
    }
    h.shoot(&dir.join(format!("bitmap_{theme}_clicked.png")));
}

/// A screenshot of Halo 2's brute on its Model Preview tab in light
/// mode, as `model_light.png` in `BABOON_APP_SHOTS`, with
/// `BLAM_TEST_H2EK` naming the kit's tags. With `BABOON_SHOT_CLICK` as
/// `x,y`, it then clicks there (the Other menu, say) and saves
/// `model_light_clicked.png`.
/// `BABOON_SHOT_DRAG` (`x,y,x,y`, several
/// split by `;`) drags first, as a setup tab to another pane, and saves
/// `model_light_dragged.png`.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_the_model_preview() {
    let (Some(dir), Ok(root)) = (
        std::env::var_os("BABOON_APP_SHOTS"),
        std::env::var("BLAM_TEST_H2EK"),
    ) else {
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    let tag = std::env::var("BABOON_SHOT_TAG")
        .unwrap_or_else(|_| "objects/characters/brute/brute.model".to_owned());
    let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
    // BABOON_SHOT_GAME names the kit's game ("halo3_mcc"; Halo 2 by
    // default), and BABOON_SHOT_DARK shoots the dark theme instead.
    let game = std::env::var("BABOON_SHOT_GAME")
        .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
    let dark = std::env::var_os("BABOON_SHOT_DARK").is_some();
    let theme = if dark { "dark" } else { "light" };
    let mut h = Harness::shooting().with_theme(dark);
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, game, &subtree);
    let key = open_model_page(&mut h, &entries, &tag);
    // BABOON_SHOT_SHADERS turns Game Shaders on, for the Effects and
    // Object Functions cards; BABOON_SHOT_WEAPON holds a weapon tag;
    // BABOON_SHOT_OVERLAYS shows collision and physics ("physics" for
    // physics alone); BABOON_SHOT_LOD picks a level of detail, lowest
    // first (Halo CE and Halo 2).
    let shaders = std::env::var_os("BABOON_SHOT_SHADERS").is_some();
    let weapon = std::env::var("BABOON_SHOT_WEAPON").ok();
    let overlays = std::env::var("BABOON_SHOT_OVERLAYS").ok();
    let physics_only = overlays.as_deref() == Some("physics");
    let overlays = overlays.is_some();
    let lod = std::env::var("BABOON_SHOT_LOD").ok().map(|level| level.parse::<usize>().unwrap());
    if shaders || weapon.is_some() || overlays || lod.is_some() {
        let id = h.app.model.kits[h.app.model.active].id;
        let state = &mut h.app.views[id].caches.model_previews.get_mut(&key).unwrap().object;
        if shaders {
            state.set_shading(crate::app::model_preview::ModelShading::GameShaders);
        }
        if weapon.is_some() {
            state.weapon = weapon;
        }
        if overlays {
            state.show_collision = !physics_only;
            state.show_physics = true;
        }
        if lod.is_some() {
            state.detail_level = lod;
        }
        // A load starts once the page has drawn with the new choices.
        h.idle(2);
        let started = Instant::now();
        loop {
            h.frame(Vec::new());
            let page = preview_page(&h, &key).unwrap();
            let shown = page.shown().filter(|_| page.object.job.is_none());
            // Collision and physics are read when they are first shown.
            if shown.is_some_and(|shown| {
                !overlays || shown.object.as_ref().is_some_and(|object| object.helpers.get().is_some())
            }) {
                break;
            }
            assert!(started.elapsed().as_secs() < 120, "{tag} never reloaded");
            std::thread::sleep(Duration::from_millis(10));
        }
        for _ in 0..60 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // BABOON_SHOT_SCROLL ("x,y,points") turns the wheel over a point
    // first, as to scroll the setup cards.
    if let Ok(scroll) = std::env::var("BABOON_SHOT_SCROLL") {
        let parts: Vec<f32> = scroll.split(',').map(|part| part.trim().parse().unwrap()).collect();
        let at = egui::pos2(parts[0], parts[1]);
        h.frame(vec![pointer_at(at)]);
        h.frame(vec![egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -parts[2]),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }]);
        for _ in 0..30 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // BABOON_SHOT_POSE turns Pose mode on, for its strip of tools.
    if std::env::var_os("BABOON_SHOT_POSE").is_some() {
        let id = h.app.model.kits[h.app.model.active].id;
        let state = &mut h.app.views[id].caches.model_previews.get_mut(&key).unwrap().object;
        state.pose.on = true;
        for _ in 0..30 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    h.shoot(&dir.join(format!("model_{theme}.png")));
    // BABOON_SHOT_CLIP names an animation to play, by part of its name,
    // for a shot of the Animation Player's scrubber.
    if let Ok(clip) = std::env::var("BABOON_SHOT_CLIP") {
        let id = h.app.model.kits[h.app.model.active].id;
        let started = Instant::now();
        let mut picked = false;
        while started.elapsed().as_secs() < 60 {
            h.frame(Vec::new());
            let page = h.app.views[id].caches.model_previews.get_mut(&key).unwrap();
            if !picked && let Some(object) = page.shown().and_then(|shown| shown.object.clone()) {
                let selected = object.entries.iter().position(|entry| entry.name.contains(&clip));
                assert!(selected.is_some(), "no clip matches {clip}");
                page.object.animation.selected = selected;
                picked = true;
            }
            std::thread::sleep(Duration::from_millis(10));
            if picked && h.painted.iter().any(|text| text.contains(" / ") && !text.contains("0 / 0")) {
                break;
            }
        }
        for _ in 0..40 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
        h.shoot(&dir.join(format!("model_{theme}_clip.png")));
    }
    if let Ok(drags) = std::env::var("BABOON_SHOT_DRAG") {
        for drag in drags.split(';') {
            let parts: Vec<f32> = drag.split(',').map(|part| part.trim().parse().unwrap()).collect();
            h.drag(egui::pos2(parts[0], parts[1]), egui::vec2(parts[2] - parts[0], parts[3] - parts[1]));
        }
        for _ in 0..20 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
        h.shoot(&dir.join(format!("model_{theme}_dragged.png")));
    }
    let Ok(clicks) = std::env::var("BABOON_SHOT_CLICK") else {
        return;
    };
    // `x,y`, or several split by `;`, each let settle.
    for click in clicks.split(';') {
        let (x, y) = click.split_once(',').expect("x,y");
        let target = egui::pos2(x.trim().parse().unwrap(), y.trim().parse().unwrap());
        h.frame(vec![pointer_at(target)]);
        h.frame(vec![primary(target, true)]);
        h.frame(vec![primary(target, false)]);
        for _ in 0..30 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    h.shoot(&dir.join(format!("model_{theme}_clicked.png")));
}

/// `BABOON_APP_SHOTS` shots of the sound player on `BABOON_SHOT_TAG`
/// (under `BLAM_TEST_H2EK`'s tags, in `BABOON_SHOT_GAME`'s kit), light and
/// dark, at the full width and about half of it, and its mini player after
/// moving on to `BABOON_SHOT_OTHER`.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_the_sound_players() {
    let (Some(dir), Ok(root), Ok(tag), Ok(other)) = (
        std::env::var_os("BABOON_APP_SHOTS"),
        std::env::var("BLAM_TEST_H2EK"),
        std::env::var("BABOON_SHOT_TAG"),
        std::env::var("BABOON_SHOT_OTHER"),
    ) else {
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
    let game = std::env::var("BABOON_SHOT_GAME")
        .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
    // The whole window, then about half its width for the player's
    // two-row header.
    for (dark, width) in [(false, SCREEN.x), (true, SCREEN.x), (false, 960.0), (true, 960.0)] {
        let mut h = Harness::shooting().with_theme(dark);
        h.screen = egui::vec2(width, SCREEN.y);
        h.frame(Vec::new());
        let entries = install_kit_subtree(&mut h, &root, game, &subtree);
        let key_of = |path: &str| entry_ending_with(&entries, path).key.clone();
        let (key, other) = (key_of(&tag), key_of(&other));
        let settle = |h: &mut Harness| {
            for _ in 0..120 {
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        h.app.select_entry(key.clone(), &h.ctx.clone());
        settle(&mut h);
        let theme = if dark { "dark" } else { "light" };
        let theme = format!("{theme}_{width}");
        h.shoot(&dir.join(format!("player_{theme}.png")));
        // BABOON_SHOT_CLICK ("x,y") opens something there, as the Zoom
        // menu, for a shot of it.
        if let Ok(at) = std::env::var("BABOON_SHOT_CLICK")
            && width == SCREEN.x
        {
            let parts: Vec<f32> = at.split(',').map(|part| part.trim().parse().unwrap()).collect();
            let at = egui::pos2(parts[0], parts[1]);
            h.frame(vec![pointer_at(at)]);
            h.frame(vec![primary(at, true)]);
            h.frame(vec![primary(at, false)]);
            settle(&mut h);
            h.shoot(&dir.join(format!("clicked_{theme}.png")));
            h.frame(vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        let kit = h.app.model.kits[h.app.model.active].id;
        h.app.audio.load_paused_for_shot(crate::app::audio::SoundOwner { kit, key }, 0.4);
        settle(&mut h);
        h.app.select_entry(other, &h.ctx.clone());
        settle(&mut h);
        h.shoot(&dir.join(format!("mini_{theme}.png")));
    }
}

#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_git_review_loading() {
    let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    for dark in [false, true] {
        let mut h = Harness::shooting().with_theme(dark);
        h.frame(Vec::new());
        staged_git_review(&mut h);
        let theme = if dark { "dark" } else { "light" };
        for (name, changes, diff) in [("idle", false, false), ("changes", true, false), ("diff", false, true)] {
            set_git_review_loading(&mut h, changes, diff);
            h.shoot(&dir.join(format!("git_review_loading_{name}_{theme}.png")));
        }
    }
}

/// Port Tags, light and dark: as a typical port shows it, with every
/// hint, and asking about one conflict. `BABOON_APP_SHOTS` names the
/// folder for the PNGs.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_port_tags() {
    let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    for dark in [false, true] {
        for shot in [
            "port_tags",
            "port_tags_missing",
            "port_tags_missing_menu",
            "port_tags_missing_alongside",
            "port_tags_decide",
            "port_tags_menu",
            "port_tags_conversion",
            "port_tags_cant_port",
            "port_tags_losses",
            "port_tags_losses_open",
            "port_tags_losses_many",
            "port_tags_lock",
            "port_tags_done",
            "port_tags_converting",
            "port_tags_unticked",
            "port_tags_major",
            "port_tags_close",
            "port_tags_routed",
        ] {
            let mut h = Harness::shooting().with_theme(dark);
            h.frame(Vec::new());
            loose_kit(&mut h);
            h.frame(Vec::new());
            if matches!(shot, "port_tags_converting" | "port_tags_conversion" | "port_tags_cant_port" | "port_tags_losses" | "port_tags_losses_open" | "port_tags_losses_many" | "port_tags_major" | "port_tags_close" | "port_tags_routed") {
                seed_port_conversion(&mut h);
            } else {
                seed_port_review(&mut h);
            }
            let dialog =
                h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
            // Another source game, keeping the staged conversion.
            let regame = |dialog: &mut crate::app::import::TagImportDialog, game: GameId| {
                dialog.source_game = game;
                let key = dialog.stage_key();
                dialog.copy.staged.as_mut().unwrap().key = key;
            };
            if shot == "port_tags_major" {
                regame(dialog, GameId::Halo2);
            }
            if shot == "port_tags_close" {
                regame(dialog, GameId::Halo3Odst);
            }
            if shot == "port_tags_routed" {
                let staged = dialog.copy.staged.as_mut().unwrap();
                for _ in 0..2 {
                    let via = vec![GameId::Halo2];
                    staged.routed.push(crate::app::import::Routed { output: None, via });
                }
            }
            if shot == "port_tags_cant_port" {
                dialog.copy.tab = crate::app::import::PortTab::CantPort;
            }
            if shot == "port_tags_losses" || shot == "port_tags_losses_open" || shot == "port_tags_losses_many" {
                dialog.copy.tab = crate::app::import::PortTab::FieldLosses;
            }
            if shot == "port_tags_losses_many" {
                dialog.copy.staged.as_mut().unwrap().losses = many_field_losses();
            }
            if shot == "port_tags_decide" {
                dialog.copy.review.as_mut().unwrap().choices = vec![None, None];
                dialog.copy.deciding = true;
            }
            if shot == "port_tags_converting" {
                converting(dialog);
            }
            if shot == "port_tags_menu" || shot == "port_tags_decide" {
                dialog.copy.tab = crate::app::import::PortTab::Conflicts;
            }
            if shot == "port_tags_unticked" {
                // barrel.model unticked, as a check would then find it.
                dialog.tick_port_tags(["barrel.model"], false);
                let review = dialog.copy.review.as_mut().unwrap();
                review.items.truncate(1);
                review.choices.truncate(1);
                review.unsaved.truncate(1);
                dialog.copy.checked_for = Some(dialog.copy_key());
            }
            if shot == "port_tags_lock" {
                dialog.copy.applying = true;
                dialog.copy.cancel =
                    Some(std::sync::Arc::new(crate::app::tag_ops::folder_merge_review::MergeControl::default()));
                h.app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
                    kind: crate::app::shell::LockKind::Port,
                    label: crate::app::import::PORT_LOCK_TITLE.to_owned(),
                    phase: "Copying 58 of 145 tags".to_owned(),
                    progress: Some(0.2),
                });
            } else if shot == "port_tags_done" {
                dialog.copy.summary = Some(
                    "136 converted \u{b7} 12 references fixed \u{b7} 5 references still missing".to_owned(),
                );
                dialog.copy.can_undo = true;
                dialog.copy.missing_after = 5;
                dialog.copy.landed = vec![(std::path::PathBuf::from("a.biped"), 0)];
            }
            for _ in 0..30 {
                h.frame(Vec::new());
            }
            if shot.starts_with("port_tags_missing") {
                h.click("Missing References", 0);
                for _ in 0..5 {
                    h.frame(Vec::new());
                }
            }
            if shot == "port_tags_missing_menu" {
                h.click("Choose\u{2026}", 0);
                h.idle(5);
            }
            if shot == "port_tags_missing_alongside" {
                let dialog =
                    h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                dialog.copy.include_missing = true;
                dialog.copy.include_place = crate::app::import::copy_import::IncludePlace::Alongside;
                dialog.copy.missing_chosen = true;
                // The seeded review, as a check would make it for a folder
                // in `objects` ported into `objects\ported`: the tags the
                // source has land under it, less the `objects` they share.
                let review = dialog.copy.review.as_mut().unwrap();
                for row in review.chain.iter().filter(|row| row.in_source) {
                    let rest = row.path.strip_prefix("objects\\").unwrap_or(&row.path);
                    review.included.push(crate::app::import::copy_import::IncludedTag {
                        from: row.path.clone(),
                        to: format!("objects\\ported\\{rest}"),
                    });
                }
                dialog.copy.checked_for = Some(dialog.copy_key());
                h.idle(5);
            }
            if shot == "port_tags_losses_open" {
                h.click("2 fields left behind", 0);
                for _ in 0..5 {
                    h.frame(Vec::new());
                }
            }
            if shot == "port_tags_losses_many" {
                // Drawn taller, as someone reading a long list would.
                let window = h.window_rect("port_tags");
                h.drag(egui::pos2(window.center().x, window.bottom() - 1.0), egui::vec2(0.0, 260.0));
                h.idle(3);
                // Open the biped and the weapon, so open and closed
                // tags sit together.
                h.click("4 fields left behind", 0);
                h.idle(3);
                h.click("6 fields left behind", 0);
                h.idle(3);
            }
            if shot == "port_tags_menu" {
                h.click("Choose\u{2026}", 0);
                for _ in 0..5 {
                    h.frame(Vec::new());
                }
            }
            let theme = if dark { "dark" } else { "light" };
            h.shoot(&dir.join(format!("{shot}_{theme}.png")));
        }
    }
}

/// `BABOON_APP_SHOTS` shots of the changed-on-disk banner over
/// `BABOON_SHOT_TAG` (under `BLAM_TEST_H2EK`'s tags), light and dark, at
/// the full width and about half of it.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_the_disk_banner() {
    let (Some(dir), Ok(root), Ok(tag)) = (
        std::env::var_os("BABOON_APP_SHOTS"),
        std::env::var("BLAM_TEST_H2EK"),
        std::env::var("BABOON_SHOT_TAG"),
    ) else {
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
    for (dark, width) in [(false, SCREEN.x), (true, SCREEN.x), (false, 960.0), (true, 960.0)] {
        let mut h = Harness::shooting().with_theme(dark);
        h.screen = egui::vec2(width, SCREEN.y);
        h.frame(Vec::new());
        let entries = install_kit_subtree(&mut h, &root, GameId::Halo2, &subtree);
        let entry = entry_ending_with(&entries, &tag).clone();
        let settle = |h: &mut Harness| {
            for _ in 0..90 {
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        h.app.select_entry(entry.key.clone(), &h.ctx.clone());
        settle(&mut h);
        let TagEntryLocation::LooseFile(path) = &entry.location else {
            panic!("a loose tag");
        };
        let now = TagFileStamp::of_file(path).unwrap();
        h.app.model.kits[h.app.model.active]
            .disk
            .notices
            .insert(entry.key.clone(), crate::app::documents::DiskNotice::Changed(now));
        settle(&mut h);
        let theme = if dark { "dark" } else { "light" };
        h.shoot(&dir.join(format!("disk_banner_{theme}_{width}.png")));
        // Save over the changed file: the window that makes the user choose.
        h.app.dialogs.open(crate::app::documents::DiskSaveConfirm {
            kit: h.app.model.kits[h.app.model.active].id,
            key: entry.key.clone(),
            display_path: entry.display_path.clone(),
            group_tag: entry.group_tag,
        });
        settle(&mut h);
        h.shoot(&dir.join(format!("disk_save_window_{theme}_{width}.png")));
        h.app.dialogs.close::<crate::app::documents::DiskSaveConfirm>();
        // The same tag deleted with unsaved edits: the red banner and dot.
        let kit = &mut h.app.model.kits[h.app.model.active];
        kit.disk.notices.insert(entry.key.clone(), crate::app::documents::DiskNotice::Missing(entry.clone()));
        kit.parsed_tags.get_mut(&entry.key).expect("the tag is open").test_touch();
        settle(&mut h);
        h.shoot(&dir.join(format!("disk_missing_{theme}_{width}.png")));
    }
}

/// `BABOON_APP_SHOTS` shots of a folder's keywords: `BABOON_SHOT_FOLDER`
/// (under `BLAM_TEST_H2EK`'s tags) open in a folder tab, its subfolders
/// and tags carrying keywords, then the keyword field's suggestions with
/// "bru" typed. Light and dark.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_folder_keywords() {
    let (Some(dir), Ok(root), Ok(folder)) = (
        std::env::var_os("BABOON_APP_SHOTS"),
        std::env::var("BLAM_TEST_H2EK"),
        std::env::var("BABOON_SHOT_FOLDER"),
    ) else {
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    let game = std::env::var("BABOON_SHOT_GAME")
        .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
    let settle = |h: &mut Harness| {
        for _ in 0..60 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    for dark in [false, true] {
        let mut h = Harness::shooting().with_theme(dark);
        h.frame(Vec::new());
        let entries = install_kit_subtree(&mut h, &root, game, &folder);
        let active = h.app.model.active;
        let tags_root = h.app.model.loaded_tags_root_for(active).unwrap();
        let relative = folder.replace('/', "\\");
        let folder_key = |sub: &str| {
            let path = if sub.is_empty() { relative.clone() } else { format!("{relative}\\{sub}") };
            crate::core::tag_key::folder_entry_key(&tags_root, &path)
        };
        let keywords = &mut h.app.model.kits[active].keywords;
        keywords.add(&folder_key(""), "covenant");
        keywords.add(&folder_key(""), "brute");
        keywords.add(&folder_key("bitmaps"), "textures");
        keywords.add(&folder_key("fx"), "effects");
        keywords.add(&folder_key("fx"), "brute");
        for (index, entry) in entries.iter().take(6).enumerate() {
            keywords.add(&entry.key, if index % 3 == 0 { "brutes" } else { "brute" });
            if index == 1 {
                keywords.add(&entry.key, "brute ai");
            }
        }
        h.app.handle_browser_action(
            BrowserAction::OpenFolderBrowser {
                rel_path: folder.clone().into(),
                label: folder.rsplit('/').next().unwrap().into(),
                open_in_new_tab: true,
            },
            h.ctx.clone(),
        );
        settle(&mut h);
        let theme = if dark { "dark" } else { "light" };
        h.shoot(&dir.join(format!("folder_keywords_{theme}.png")));
        // The pointer on a keyword shows its remove button, then on the
        // button its hover.
        let pill = h
            .painted_rects
            .iter()
            .find(|(text, _)| text == "covenant")
            .map(|(_, rect)| *rect)
            .expect("the covenant keyword");
        h.frame(vec![pointer_at(pill.center())]);
        settle(&mut h);
        h.shoot(&dir.join(format!("keyword_hover_{theme}.png")));
        h.frame(vec![pointer_at(egui::pos2(pill.right() + 8.0 + 10.0 - 2.0, pill.center().y))]);
        settle(&mut h);
        h.shoot(&dir.join(format!("keyword_remove_hover_{theme}.png")));
        h.click("add keyword", 0);
        h.frame(vec![egui::Event::Text("bru".to_owned())]);
        settle(&mut h);
        h.shoot(&dir.join(format!("keyword_suggestions_{theme}.png")));
    }
}

/// `BABOON_APP_SHOTS` shots of the theme with `BABOON_SHOT_TAG` open.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_the_themes() {
    let (Some(dir), Ok(root)) = (
        std::env::var_os("BABOON_APP_SHOTS"),
        std::env::var("BLAM_TEST_H2EK"),
    ) else {
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dir = std::path::PathBuf::from(dir);
    // The H2 Rebalance brute by default; BABOON_SHOT_TAG names another
    // model in the kit, as objects/characters/elite/elite.model.
    let tag = std::env::var("BABOON_SHOT_TAG")
        .unwrap_or_else(|_| "objects/characters/brute/brute.model".to_owned());
    let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
    // BABOON_SHOT_GAME names the kit's game ("halo3_mcc"; Halo 2 by default).
    let game = std::env::var("BABOON_SHOT_GAME")
        .map_or(GameId::Halo2, |id| id.parse().expect("a game id"));
    // The built-ins, then the example themes in docs/theme-examples.
    crate::app::ui_kit::themes::state::use_folder(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("docs")
            .join("theme-examples"),
    );
    for (theme, dark, name) in [
        ("baboon-light", false, "theme_light.png"),
        ("baboon-light-classic", false, "theme_classic_light.png"),
        ("baboon-dark", true, "theme_dark.png"),
        ("ember", true, "theme_ember.png"),
        ("harbor", false, "theme_harbor.png"),
        ("nightfall", true, "theme_nightfall.png"),
        ("assembly", true, "theme_assembly.png"),
    ] {
        let mut h = Harness::shooting().with_theme(dark);
        if dark {
            h.app.model.prefs.dark_theme = theme.to_owned();
        } else {
            h.app.model.prefs.light_theme = theme.to_owned();
        }
        // The status bar's one coloured message, to judge it on the bar.
        h.app.shell.last_update_check = Some(UpdateCheckResult {
            channel: UpdateChannel::Stable,
            latest_tag: "v9.9.9".to_owned(),
            release_url: String::new(),
            commit: String::new(),
        });
        h.frame(Vec::new());
        let entries = install_kit_subtree(&mut h, &root, game, &subtree);
        let key = entry_ending_with(&entries, &tag).key.clone();
        h.app.select_entry(key, &h.ctx.clone());
        for _ in 0..120 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
        // BABOON_SHOT_SCROLL ("x,y,points") turns the wheel over a point,
        // to bring fields further down the page into view.
        if let Ok(scroll) = std::env::var("BABOON_SHOT_SCROLL") {
            let parts: Vec<f32> = scroll.split(',').map(|part| part.trim().parse().unwrap()).collect();
            let at = egui::pos2(parts[0], parts[1]);
            h.frame(vec![pointer_at(at)]);
            h.frame(vec![egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -parts[2]),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }]);
            for _ in 0..30 {
                h.frame(Vec::new());
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        h.shoot(&dir.join(name));
    }
}

/// `BABOON_APP_SHOTS` shots of Settings' Interface tab in each theme,
/// to compare its sliders.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_the_interface_settings() {
    let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    use crate::app::ui_kit::themes::BuiltIn;
    for (built_in, name) in [
        (BuiltIn::Light, "settings_light.png"),
        (BuiltIn::ClassicLight, "settings_classic_light.png"),
        (BuiltIn::Dark, "settings_dark.png"),
    ] {
        let mut h = Harness::shooting().with_theme(built_in.appearance().is_dark());
        if built_in.appearance().is_dark() {
            h.app.model.prefs.dark_theme = built_in.id().to_owned();
        } else {
            h.app.model.prefs.light_theme = built_in.id().to_owned();
        }
        h.app.open_settings(Some(SettingsTab::Interface));
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        h.shoot(&dir.join(name));
    }
}

/// `BABOON_APP_SHOTS` shots of the Theme Editor in a light and a dark
/// built-in, with the accent edited live and the picker open on it.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_the_theme_editor() {
    let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    use crate::app::shell::ThemeEditorWindow;
    use crate::app::ui_kit::themes::{BuiltIn, Token};
    for (built_in, name) in [
        (BuiltIn::Light, "theme_editor_light.png"),
        (BuiltIn::Dark, "theme_editor_dark.png"),
    ] {
        let mut h = Harness::shooting().with_theme(built_in.appearance().is_dark());
        for _ in 0..5 {
            h.frame(Vec::new());
        }
        let mut editor = ThemeEditorWindow::for_active_theme();
        // fixed: a sample edit for the shot
        editor.edit_for_shot(
            Token::Accent,
            egui::Color32::from_rgb(0xE8, 0x86, 0x2A),
            Token::Accent,
        );
        h.app.dialogs.open(editor);
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        h.shoot(&dir.join(name));
        // An open editor is kept when opened again, so close this one first.
        h.app.dialogs.close::<ThemeEditorWindow>();
        h.app.dialogs.open(ThemeEditorWindow::for_active_theme().with_gallery());
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        h.shoot(&dir.join(name.replace("editor", "gallery")));
        // Cancel puts the built-in back for the next shot.
        crate::app::ui_kit::themes::install(&built_in.colors());
    }
}

/// A HUD drawn before the GPU device is lost draws the same on the device
/// that replaces it: its shaders, bitmaps and buffers are made again.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_hud_draws_the_same_after_a_lost_device() {
    use crate::app::model_preview::next::host::state::{host, sync_render_state};
    use crate::app::model_preview::state::ModelTagPanelTab;

    let root = crate::core::test_kits::kit_tags(GameId::HaloReach);
    if !root.is_dir() {
        return crate::core::test_kits::skip_missing_kit_file(GameId::HaloReach.as_str(), &root);
    }
    let Some(first) = wgpu_render_state() else {
        eprintln!("a_hud_draws_the_same_after_a_lost_device: skipped, no adapter");
        return;
    };
    let mut h = Harness::recording();
    assert!(sync_render_state(&h.ctx, Some(&first), 0));
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, GameId::HaloReach, "ui/chud");
    let key = entry_ending_with(&entries, "ui/chud/assault_rifle.chud_definition").key.clone();
    h.app.select_entry(key.clone(), &h.ctx.clone());
    frames_until(&mut h, "the HUD Preview tab", |h| h.painted.iter().any(|text| text == "HUD Preview"));
    let id = h.app.model.kits[h.app.model.active].id;
    let preview = h.app.views[id].caches.model_previews.entry(key.clone()).or_default();
    preview.active_tab = ModelTagPanelTab::HudPreview;
    preview.hud.open = true;
    frames_until(&mut h, "the HUD read", |h| h.app.views[id].caches.model_previews[&key].hud.is_read_for_shot());
    h.app.views[id].caches.model_previews.get_mut(&key).unwrap().hud.settle_clock_for_shot();
    // The boot-up, played out.
    h.idle(400);
    let [screen] = h.paint_callback_rects()[..] else { panic!("the HUD alone is painted") };
    // The screen's own pixels: the status line clears in its own time.
    let crop = |image: &image::RgbaImage, screen: egui::Rect| {
        let [left, top, width, height] = [screen.left(), screen.top(), screen.width(), screen.height()].map(|side| side as u32);
        image::imageops::crop_imm(image, left, top, width, height).to_image()
    };
    let hud = |h: &mut Harness, state: &eframe::egui_wgpu::RenderState| {
        let shot = h.shoot_settled(state);
        assert_eq!(h.paint_callback_rects(), [screen], "the HUD screen keeps its geometry");
        crop(&shot, screen)
    };
    // Repaint the same frame with only the widget callbacks removed. The
    // real background, border and every other egui shape stay in place.
    let assert_widgets = |shot: &image::RgbaImage, background: &image::RgbaImage, label: &str| {
        let inset = 2;
        assert!(
            shot.enumerate_pixels().any(|(x, y, pixel)| {
                x >= inset && y >= inset && x + inset < shot.width() && y + inset < shot.height()
                    && pixel != background.get_pixel(x, y)
            }),
            "{label}: HUD widgets must change the screen interior",
        );
    };
    let assert_healthy = |h: &Harness, state: &eframe::egui_wgpu::RenderState| {
        assert!(!state.renderer.read().upload_failed(), "egui uploaded the frame without a GPU error");
        let failure = host(&h.ctx)
            .expect("the preview renderer is installed")
            .with_viewport(|viewport| viewport.failure().map(str::to_owned));
        assert_eq!(failure, Some(None), "preview renderer diagnostics");
    };
    let before = hud(&mut h, &first);
    assert_widgets(&before, &crop(&h.shoot_without_callbacks(&first), screen), "first device");
    assert_healthy(&h, &first);
    h.idle(3);
    assert!(before == hud(&mut h, &first), "it holds still with no loss");

    // Hidden behind the tag's fields, then shown again: whole on its first frame.
    h.app.views[id].caches.model_previews.get_mut(&key).unwrap().hud.open = false;
    h.idle(3);
    assert!(h.paint_callback_rects().is_empty(), "the HUD is hidden");
    h.app.views[id].caches.model_previews.get_mut(&key).unwrap().hud.open = true;
    h.frame(Vec::new());
    assert_eq!(h.paint_callback_rects().len(), 1, "the HUD is shown again");
    h.shoot_wgpu(&first);
    assert!(h.unsettled_views().is_empty(), "a HUD that was only hidden comes back whole");
    h.idle(3);
    assert!(before == hud(&mut h, &first), "the same picture once shown again");

    let old_gpu = host(&h.ctx).expect("the first preview host").gpu().id;
    first.device.destroy();
    let second = wgpu_render_state().expect("a second device");
    assert!(sync_render_state(&h.ctx, Some(&second), 1), "installed again");
    assert_ne!(host(&h.ctx).expect("the replacement preview host").gpu().id, old_gpu);
    h.idle(3);
    assert!(h.app.views[id].caches.model_previews[&key].hud.is_read_for_shot(), "the HUD stays loaded after replacement");
    let after = hud(&mut h, &second);
    assert_widgets(&after, &crop(&h.shoot_without_callbacks(&second), screen), "replacement device");
    assert!(before == after, "the same picture on the new device");
    assert_healthy(&h, &second);

    // Open another HUD beside the restored one. Both have drawn with their
    // own owners before either tab closes.
    let other = entry_ending_with(&entries, "ui/chud/dmr.chud_definition").key.clone();
    let active = h.app.model.active;
    h.app.kit_and_view(active).open_tag_pane_beside(&other);
    h.app.load_tag_in(active, other.clone(), &h.ctx.clone(), false);
    frames_until(&mut h, "the second HUD document", |h| h.app.model.kits[active].parsed_tags.contains_key(&other));
    let preview = h.app.views[id].caches.model_previews.entry(other.clone()).or_default();
    preview.active_tab = ModelTagPanelTab::HudPreview;
    preview.hud.open = true;
    frames_until(&mut h, "the second HUD read", |h| h.app.views[id].caches.model_previews[&other].hud.is_read_for_shot());
    h.app.views[id].caches.model_previews.get_mut(&other).unwrap().hud.settle_clock_for_shot();
    h.idle(400);
    let split = h.shoot_settled(&second);
    let screens = h.paint_callback_rects();
    assert_eq!(screens.len(), 2, "both HUDs are painted");
    let background = h.shoot_without_callbacks(&second);
    for screen in screens {
        assert_widgets(&crop(&split, screen), &crop(&background, screen), "split HUD");
    }

    h.app.close_tab(&key);
    h.frame(Vec::new());
    assert!(!h.app.views[id].caches.model_previews.contains_key(&key), "closing the tab drops its HUD owner");
    let remaining = h.shoot_settled(&second);
    let [remaining_screen] = h.paint_callback_rects()[..] else { panic!("only the surviving HUD is painted") };
    assert_widgets(
        &crop(&remaining, remaining_screen),
        &crop(&h.shoot_without_callbacks(&second), remaining_screen),
        "surviving HUD",
    );

    h.app.close_tab(&other);
    h.frame(Vec::new());
    assert!(h.paint_callback_rects().is_empty(), "closing the HUD tab stops drawing it");
    assert_healthy(&h, &second);
}

/// Exercise the lazy picker, rather than injecting a weapon with `hold_for_shot`.
#[test]
fn ce_biped_hud_picker_loads_a_weapon_overlay() {
    let game = GameId::HaloCe;
    let root = crate::core::test_kits::kit_tags(game);
    let tag = "characters/cyborg/cyborg.biped";
    if !root.join(tag).is_file() {
        return crate::core::test_kits::skip_missing_kit_file(game.as_str(), &root.join(tag));
    }
    let mut h = Harness::new();
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, game, "characters/cyborg");
    let key = entry_ending_with(&entries, tag).key.clone();
    h.app.select_entry(key.clone(), &h.ctx.clone());
    frames_until(&mut h, "the CE biped HUD tab", |h| h.painted_contains("HUD Preview"));
    let id = h.app.model.kits[h.app.model.active].id;
    let preview = h.app.views[id].caches.model_previews.entry(key.clone()).or_default();
    preview.active_tab = crate::app::model_preview::state::ModelTagPanelTab::HudPreview;
    preview.hud.open = true;
    preview.hud.sidebar_for_shot("weapons");
    frames_until(&mut h, "the CE weapon slots", |h| h.painted_contains("Backpack"));
    h.idle(3);
    let before = h.app.views[id].caches.model_previews[&key].hud.shown_huds();
    let primary = h.painted_rect("Primary");
    let button = h.painted_rects.iter().find(|(text, rect)| {
        text == "None" && rect.right() > primary.right() && rect.y_range().contains(primary.center().y)
    }).expect("an empty Primary slot").1;
    h.click_at(button.center());
    frames_until(&mut h, "the CE weapon list", |h| {
        h.painted_contains("search weapons") || h.painted.iter().any(|text| text == "assault rifle")
    });
    if h.painted_contains("search weapons") {
        h.idle(3);
        h.click("search weapons…", 0);
        h.frame(vec![egui::Event::Text("assault r".into())]);
    }
    frames_until(&mut h, "the assault rifle in the CE dropdown", |h| h.painted.iter().any(|text| text == "assault rifle"));
    h.idle(3);
    h.click("assault rifle", 0);
    frames_until(&mut h, "the selected weapon HUD", |h| {
        let hud = &h.app.views[id].caches.model_previews[&key].hud;
        hud.is_read_for_shot() && hud.shown_huds().iter().any(|path| !before.contains(path))
    });
    assert!(h.painted_contains("assault rifle"));
}

/// Reach's assault rifle HUD in its HUD Preview tab, as `app_hud_ar.png` in
/// `BABOON_APP_SHOTS`, with `BLAM_TEST_HREK` naming the kit's tags
/// (or `BABOON_SHOT_GAME` another game, read from its own kit's variable).
/// `BABOON_SHOT_TAG` names another HUD, or a weapon, vehicle or biped
/// whose HUD Preview tab is shot, its `BABOON_SHOT_HUD`th HUD.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "writes screenshots for a person to look at; run with BABOON_APP_SHOTS"]
fn app_shots_of_a_hud_preview() {
    let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    // `BABOON_SHOT_GAME` (`h3`, `odst`, `h2`, `ce`) shoots that game's HUD.
    let game = match std::env::var("BABOON_SHOT_GAME").as_deref() {
        Ok("h3") => GameId::Halo3,
        Ok("odst") => GameId::Halo3Odst,
        Ok("h2") => GameId::Halo2,
        Ok("ce") => GameId::HaloCe,
        _ => GameId::HaloReach,
    };
    let root = crate::core::test_kits::kit_tags(game);
    if !root.is_dir() {
        return crate::core::test_kits::skip_missing_kit_file(game.as_str(), &root);
    }
    let root = std::path::PathBuf::from(root.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR));
    let tag = std::env::var("BABOON_SHOT_TAG").unwrap_or_else(|_| "ui/chud/assault_rifle.chud_definition".to_owned());
    let mut h = Harness::shooting().with_theme(std::env::var_os("BABOON_SHOT_DARK").is_some());
    h.frame(Vec::new());
    let subtree = tag.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
    let entries = install_kit_subtree(&mut h, &root, game, &subtree);
    let key = entry_ending_with(&entries, &tag).key.clone();
    h.app.select_entry(key.clone(), &h.ctx.clone());
    frames_until(&mut h, "the HUD Preview tab", |h| h.painted.iter().any(|text| text == "HUD Preview"));
    let id = h.app.model.kits[h.app.model.active].id;
    let model_preview = &mut h.app.views[id].caches.model_previews.entry(key.clone()).or_default();
    model_preview.active_tab = crate::app::model_preview::state::ModelTagPanelTab::HudPreview;
    let hud = &mut model_preview.hud;
    hud.open = true;
    if let Some(index) = std::env::var("BABOON_SHOT_HUD").ok().and_then(|index| index.parse().ok()) {
        hud.pick_hud_for_shot(index);
    }
    // `BABOON_SHOT_BLOOM` sets the bloom, `BABOON_SHOT_AMMO` the ammo
    // loaded; `BABOON_SHOT_BITMAPS` the Bitmaps Only look and
    // `BABOON_SHOT_FLAT` the Flat shape.
    let value = |name: &str| std::env::var(name).ok().and_then(|value| value.parse::<f32>().ok());
    let bitmaps = std::env::var_os("BABOON_SHOT_BITMAPS").is_some();
    let flat = std::env::var_os("BABOON_SHOT_FLAT").is_some();
    hud.set_for_shot(value("BABOON_SHOT_BLOOM").map(|bloom| ("weapon barrel error scale", bloom)), bitmaps, flat);
    hud.set_for_shot(value("BABOON_SHOT_AMMO").map(|ammo| ("weapon ammo loaded", ammo)), bitmaps, flat);
    // `BABOON_SHOT_VALUE=<name>=<value>` sets any game value.
    let named = std::env::var("BABOON_SHOT_VALUE").ok();
    let named = named.as_deref().and_then(|pair| {
        let (name, value) = pair.rsplit_once('=')?;
        Some((name, value.parse::<f32>().ok()?))
    });
    hud.set_for_shot(named, bitmaps, flat);
    // `BABOON_SHOT_GREEN` shoots on the Green Screen background.
    if std::env::var_os("BABOON_SHOT_GREEN").is_some() {
        hud.green_screen_for_shot();
    }
    // `BABOON_SHOT_THEME` shoots on the theme's background.
    if std::env::var_os("BABOON_SHOT_THEME").is_some() {
        hud.theme_background_for_shot();
    }
    // `BABOON_SHOT_SIDEBAR=details|weapons|values|states|folded` picks the
    // sidebar's tab, or folds it.
    if let Ok(tab) = std::env::var("BABOON_SHOT_SIDEBAR") {
        hud.sidebar_for_shot(&tab);
    }
    // `BABOON_SHOT_ALL` shows every widget whatever the game state.
    if std::env::var_os("BABOON_SHOT_ALL").is_some() {
        hud.show_every_widget_for_shot();
    }
    // `BABOON_SHOT_LOWERED` lowers the crosshair.
    if std::env::var_os("BABOON_SHOT_LOWERED").is_some() {
        hud.lower_crosshair_for_shot();
    }
    // `BABOON_SHOT_STATES=<state>,<state>` turns game states on.
    if let Ok(states) = std::env::var("BABOON_SHOT_STATES") {
        hud.turn_on_for_shot(states.split(','));
    }
    // `BABOON_SHOT_BOOT=<ms>` holds a moment of the boot-up.
    if let Some(at) = value("BABOON_SHOT_BOOT") {
        hud.hold_boot_for_shot(at);
    }
    // `BABOON_SHOT_PRIMARY`, `_SECONDARY` and `_BACKPACK` name a biped's
    // weapons, by tag path.
    hud.hold_for_shot(["BABOON_SHOT_PRIMARY", "BABOON_SHOT_SECONDARY", "BABOON_SHOT_BACKPACK"].map(|name| std::env::var(name).ok()));
    // `BABOON_SHOT_GRID=10` or `20` draws the grid.
    if let Some(spacing) = value("BABOON_SHOT_GRID") {
        hud.grid_for_shot(spacing);
    }
    // `BABOON_SHOT_MODE=<n>` picks the screen mode menu's nth entry.
    if let Some(mode) = value("BABOON_SHOT_MODE") {
        hud.mode_for_shot(mode as usize);
    }
    if std::env::var_os("BABOON_SHOT_GUIDES").is_some() {
        hud.show_guides_for_shot();
    }
    // Read on a worker thread: shoot once it's done.
    let read_key = key.clone();
    frames_until(&mut h, "the HUD read", move |h| {
        h.app.views[id].caches.model_previews.get(&read_key).is_some_and(|preview| preview.hud.is_read_for_shot())
    });
    h.idle(10);
    // `BABOON_SHOT_OPEN` and `BABOON_SHOT_HIDE` name widget groups (by
    // comma) to open out, and to switch off, in the Widgets card.
    let names = |name: &str| std::env::var(name).map(|names| names.split(',').map(str::to_owned).collect::<Vec<_>>());
    if let (open, hide) = (names("BABOON_SHOT_OPEN").unwrap_or_default(), names("BABOON_SHOT_HIDE").unwrap_or_default())
        && !(open.is_empty() && hide.is_empty())
    {
        let hud = &mut h.app.views[id].caches.model_previews.get_mut(&key).unwrap().hud;
        hud.layers_for_shot(&open, &hide);
        h.idle(5);
    }
    // `BABOON_SHOT_HIDE_NAV` hides the navigation pane, for a wider page.
    if std::env::var_os("BABOON_SHOT_HIDE_NAV").is_some() {
        h.app.views[id].navigation_hidden = true;
        h.idle(10);
    }
    // `BABOON_SHOT_SELECT` picks a widget by name (or `group/widget`), to
    // show its outline and origin.
    if let Ok(name) = std::env::var("BABOON_SHOT_SELECT") {
        let hud = &mut h.app.views[id].caches.model_previews.get_mut(&key).unwrap().hud;
        hud.select_for_shot(&name);
        // Long enough for a held HUD definition the Details card opens to load.
        h.idle(5);
        for _ in 0..150 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.idle(1);
        }
        h.idle(5);
    }
    // `BABOON_SHOT_TAP` ("x,y") clicks a point, as a widget on the screen.
    if let Ok(tap) = std::env::var("BABOON_SHOT_TAP") {
        let parts: Vec<f32> = tap.split(',').map(|part| part.trim().parse().unwrap()).collect();
        let at = egui::pos2(parts[0], parts[1]);
        h.frame(vec![pointer_at(at)]);
        h.frame(vec![primary(at, true)]);
        h.frame(vec![primary(at, false)]);
        h.idle(10);
    }
    // `BABOON_SHOT_DRAG` ("x,y,x,y", with a fifth part to shoot before
    // letting go) drags in Edit mode from one point to the other.
    if let Ok(drag) = std::env::var("BABOON_SHOT_DRAG") {
        h.app.views[id].caches.model_previews.get_mut(&key).unwrap().hud.edit_for_shot();
        h.idle(2);
        let parts: Vec<f32> = drag.split(',').map(|part| part.trim().parse().unwrap()).collect();
        let (from, to) = (egui::pos2(parts[0], parts[1]), egui::pos2(parts[2], parts[3]));
        h.frame(vec![pointer_at(from)]);
        h.frame(vec![primary(from, true)]);
        // `BABOON_SHOT_DRAG_SHIFT` holds Shift while it moves.
        let modifiers = if std::env::var_os("BABOON_SHOT_DRAG_SHIFT").is_some() { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
        for step in 1..=12 {
            h.frame(vec![egui::Event::ModifiersChanged(modifiers), pointer_at(from + (to - from) * step as f32 / 12.0)]);
        }
        if parts.len() < 5 {
            h.frame(vec![primary(to, false)]);
        }
        h.idle(10);
        // `BABOON_SHOT_KEYS` ("R,R,SD": an arrow each, S for Shift) nudges.
        if let Ok(keys) = std::env::var("BABOON_SHOT_KEYS") {
            for name in keys.split(',') {
                let (shift, arrow) = name.strip_prefix('S').map_or((false, name), |arrow| (true, arrow));
                let key = match arrow {
                    "L" => egui::Key::ArrowLeft,
                    "R" => egui::Key::ArrowRight,
                    "U" => egui::Key::ArrowUp,
                    _ => egui::Key::ArrowDown,
                };
                let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
                h.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
                h.idle(3);
            }
            h.idle(10);
        }
        // `BABOON_SHOT_THEN_TAPS` ("x,y;x,y") clicks after it, in turn.
        if let Ok(taps) = std::env::var("BABOON_SHOT_THEN_TAPS") {
            for tap in taps.split(';') {
                let parts: Vec<f32> = tap.split(',').map(|part| part.trim().parse().unwrap()).collect();
                let at = egui::pos2(parts[0], parts[1]);
                h.frame(vec![pointer_at(at)]);
                h.frame(vec![primary(at, true)]);
                h.frame(vec![primary(at, false)]);
                h.idle(5);
            }
        }
        // `BABOON_SHOT_UNDO` presses Ctrl+Z after it.
        if std::env::var_os("BABOON_SHOT_UNDO").is_some() {
            h.frame(vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }]);
            h.idle(10);
        }
    }
    // `BABOON_SHOT_WHEEL` ("x,y,points") turns the wheel over a point, as
    // to scroll the sidebar down to the Widgets card.
    if let Ok(scroll) = std::env::var("BABOON_SHOT_WHEEL") {
        let parts: Vec<f32> = scroll.split(',').map(|part| part.trim().parse().unwrap()).collect();
        let at = egui::pos2(parts[0], parts[1]);
        h.frame(vec![pointer_at(at)]);
        h.frame(vec![egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -parts[2]),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }]);
        h.idle(20);
    }
    // `BABOON_SHOT_SETTLED` plays every `time` animation out first.
    if std::env::var_os("BABOON_SHOT_SETTLED").is_some() {
        h.app.views[id].caches.model_previews.get_mut(&key).unwrap().hud.settle_clock_for_shot();
        h.idle(2);
    }
    // `BABOON_SHOT_WAIT` (milliseconds) lets what's loading finish first.
    if let Some(wait) = std::env::var("BABOON_SHOT_WAIT").ok().and_then(|wait| wait.parse::<u64>().ok()) {
        for _ in 0..wait / 20 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.idle(1);
        }
        h.idle(5);
    }
    let name = std::env::var("BABOON_SHOT_NAME").unwrap_or_else(|_| "app_hud_ar.png".to_owned());
    h.shoot(&dir.join(name));
}

/// A windowless egui-wgpu render state whose device comes from the
/// renderer's descriptor, as `startup.rs` asks eframe for one; `None` with
/// no adapter.
pub(in crate::app) fn wgpu_render_state() -> Option<eframe::egui_wgpu::RenderState> {
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer::block_on;
    if blam_render::rasterizer::rasterizer::gpu_tests_skipped() {
        return None;
    }
    use eframe::egui_wgpu::{RenderState, RendererOptions, WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    let config = WgpuConfiguration {
        wgpu_setup: WgpuSetup::CreateNew(WgpuSetupCreateNew {
            device_descriptor: std::sync::Arc::new(Gpu::device_descriptor),
            ..WgpuSetupCreateNew::without_display_handle()
        }),
        ..Default::default()
    };
    let instance = block_on(config.wgpu_setup.new_instance());
    block_on(RenderState::create(&config, &instance, None, RendererOptions::default())).ok()
}

impl Harness {
    /// [`Harness::shoot`] through egui's wgpu renderer on `render_state`:
    /// the last frame's textures and shapes, paint callbacks
    /// prepared and painted as eframe does, read back as an image.
    pub(super) fn shoot_wgpu(&self, render_state: &eframe::egui_wgpu::RenderState) -> image::RgbaImage {
        self.shoot_primitives(render_state, &self.shot_primitives())
    }

    #[cfg(any(target_os = "macos", windows))]
    fn shoot_without_callbacks(&self, render_state: &eframe::egui_wgpu::RenderState) -> image::RgbaImage {
        let mut primitives = self.shot_primitives();
        primitives.retain(|clipped| !matches!(&clipped.primitive, egui::epaint::Primitive::Callback(_)));
        self.shoot_primitives(render_state, &primitives)
    }

    fn shot_primitives(&self) -> Vec<egui::epaint::ClippedPrimitive> {
        let recording = self.recording.as_ref().expect("a recording harness");
        self.ctx.tessellate(recording.shapes.clone(), recording.pixels_per_point)
    }

    fn shoot_primitives(
        &self,
        render_state: &eframe::egui_wgpu::RenderState,
        primitives: &[egui::epaint::ClippedPrimitive],
    ) -> image::RgbaImage {
        use eframe::egui_wgpu::ScreenDescriptor;
        let recording = self.recording.as_ref().expect("a recording harness");
        let pixels_per_point = recording.pixels_per_point;
        let width = (self.screen.x * pixels_per_point).round() as u32;
        let height = (self.screen.y * pixels_per_point).round() as u32;
        let (device, queue) = (&render_state.device, &render_state.queue);
        let mut renderer = render_state.renderer.write();
        for (id, delta) in &recording.textures {
            renderer.update_texture(device, queue, *id, delta);
        }
        let screen = ScreenDescriptor { size_in_pixels: [width, height], pixels_per_point };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("app shot"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: render_state.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("app shot") });
        let prepared = renderer.update_buffers(device, queue, &mut encoder, primitives, &screen);
        let background = self.ctx.global_style().visuals.panel_fill;
        let [r, g, b, _] = egui::Rgba::from(background).to_array();
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("app shot"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: f64::from(r), g: f64::from(g), b: f64::from(b), a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut pass = pass.forget_lifetime();
            renderer.render(&mut pass, primitives, &screen);
        }
        // Rows padded to the copy alignment, read back and unpadded.
        let row = width * 4;
        let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("app shot read-back"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(height) },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        queue.submit(prepared.into_iter().chain(std::iter::once(encoder.finish())));
        buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("the shot maps"));
        let _ = device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(30)) });
        let mapped = buffer.slice(..).get_mapped_range().expect("the shot's bytes");
        let bgra = matches!(render_state.target_format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        let mut pixels = Vec::with_capacity((row * height) as usize);
        for y in 0..height as usize {
            let start = y * padded as usize;
            for px in mapped[start..start + row as usize].as_chunks::<4>().0 {
                let (r, b) = if bgra { (px[2], px[0]) } else { (px[0], px[2]) };
                // Opaque: the window has no see-through parts.
                pixels.extend_from_slice(&[r, px[1], b, 255]);
            }
        }
        drop(mapped);
        buffer.unmap();
        image::RgbaImage::from_raw(width, height, pixels).expect("the shot's size")
    }

    /// The rects of the last frame's paint callbacks, in points.
    pub(super) fn paint_callback_rects(&self) -> Vec<egui::Rect> {
        let recording = self.recording.as_ref().expect("a recording harness");
        recording
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Callback(callback) => Some(callback.rect),
                _ => None,
            })
            .collect()
    }
}

/// Distinct colours of `image` inside `rect` (points at `pixels_per_point`).
fn distinct_colours(image: &image::RgbaImage, rect: egui::Rect, pixels_per_point: f32) -> usize {
    let mut colours = std::collections::HashSet::new();
    let x0 = (rect.min.x * pixels_per_point).max(0.0) as u32;
    let y0 = (rect.min.y * pixels_per_point).max(0.0) as u32;
    let x1 = ((rect.max.x * pixels_per_point) as u32).min(image.width());
    let y1 = ((rect.max.y * pixels_per_point) as u32).min(image.height());
    for y in (y0..y1).step_by(2) {
        for x in (x0..x1).step_by(2) {
            colours.insert(image.get_pixel(x, y).0);
        }
    }
    colours.len()
}

/// The whole app on wgpu: a scenario tab's preview is the level page, drawn
/// by one paint callback into targets of its own, and a structure BSP tab's
/// is drawn the same way. `BLAM_TEST_H3EK` names the Halo 3 kit's tags;
/// `BABOON_APP_SHOTS`, if set, keeps the shots.
#[test]
fn app_on_wgpu_draws_a_scenario() {
    use crate::app::model_preview::next::camera::ViewCamera;
    use crate::app::model_preview::next::host;
    // `BABOON_APP_GAME=h2` shoots a Halo 2 kit's level (its kit variable
    // set), Halo 3's by default.
    let game = match std::env::var("BABOON_APP_GAME").as_deref() {
        Ok("h2") => GameId::Halo2,
        _ => GameId::Halo3,
    };
    let root = crate::core::test_kits::kit_tags(game);
    // `BABOON_APP_SCENARIO` (a Halo 3 kit path) shoots another level the
    // same way, to look at with `BABOON_APP_SHOTS`.
    let wanted = std::env::var("BABOON_APP_SCENARIO").unwrap_or_else(|_| "levels/multi/guardian/guardian.scenario".to_owned());
    let scenario = root.join(&wanted);
    let subtree = std::env::var("BABOON_APP_SUBTREE")
        .unwrap_or_else(|_| std::path::Path::new(&wanted).parent().and_then(|p| p.to_str()).unwrap_or("levels").replace('\\', "/"));
    let scenario_leaf = std::path::Path::new(&wanted).file_name().and_then(|n| n.to_str()).unwrap_or("guardian.scenario").to_owned();
    if !scenario.exists() {
        crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("BLAM_TEST_H3EK"), &scenario);
        return;
    }
    let Some(render_state) = wgpu_render_state() else {
        eprintln!("skip: no wgpu adapter");
        return;
    };
    println!("adapter: {:?}, target {:?}", render_state.adapter.get_info().name, render_state.target_format);
    let mut h = Harness::recording();
    host::install(&h.ctx, &render_state);
    assert!(host::active(&h.ctx), "the host installs from a render state");
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, game, &subtree);
    println!("{} tags in the subtree", entries.len());
    // Opens the preview of `rel` and waits for it to load; its key.
    let open_preview = |h: &mut Harness, rel: &str| {
        let entry = entry_ending_with(&entries, rel);
        let (key, group_tag) = (entry.key.clone(), entry.group_tag);
        // The preview tab is named for what it draws (`Scenario Geometry`,
        // `Structure BSP`).
        let tab = crate::app::model_preview::preview_panel_title(group_tag);
        h.app.select_entry(key.clone(), &h.ctx.clone());
        let started = Instant::now();
        loop {
            h.frame(Vec::new());
            if let Some(page) = preview_page(h, &key) {
                let failed = page.level.as_ref().and_then(|level| level.failed.as_ref());
                assert_eq!(failed, None, "{rel} did not load");
                if page.shown().is_some() {
                    break;
                }
            }
            if h.painted.iter().any(|text| text == tab) {
                h.click(tab, 0);
            }
            assert!(started.elapsed().as_secs() < 180, "{rel} never showed: {:?}", h.painted);
            std::thread::sleep(Duration::from_millis(10));
        }
        for _ in 0..30 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
        key
    };
    // `BABOON_APP_FIRST` (a scenario leaf in the subtree, which
    // `BABOON_APP_SUBTREE` can widen) opens another level first, in the same session.
    if let Ok(first) = std::env::var("BABOON_APP_FIRST") {
        open_preview(&mut h, &first);
        for _ in 0..60 {
            let _ = h.shoot_wgpu(&render_state);
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let key = open_preview(&mut h, &scenario_leaf);
    let id = h.app.model.kits[h.app.model.active].id;
    // `BABOON_APP_CAMERA=x,y,z,yaw,pitch` places the view's camera there.
    if let Ok(spec) = std::env::var("BABOON_APP_CAMERA") {
        let v: Vec<f32> = spec.split(',').map(|n| n.trim().parse().expect("a number")).collect();
        let page = h.app.views[id].caches.model_previews.get_mut(&key).expect("the level's page");
        let Some(ViewCamera::Fly(camera)) = page.level.as_mut().and_then(|level| level.camera.as_mut()) else {
            panic!("the level is looked at with a flying camera");
        };
        camera.position.x = v[0];
        camera.position.y = v[1];
        camera.position.z = v[2];
        camera.yaw = v[3];
        camera.pitch = v[4];
        for _ in 0..30 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // The level's own state on its page.
    fn level_tab<'h>(h: &'h mut Harness, id: crate::app::kits::kit::KitId, key: &str) -> &'h mut host::level_tab::LevelTab {
        let page = h.app.views[id].caches.model_previews.get_mut(key).expect("the level's page");
        page.level.as_mut().expect("the level's state")
    }
    // `BABOON_APP_MOVE=<tab>:<place>,…` moves tabs in order: `left` or
    // `right` joins that column's first pane (`view:left`), and a tab's
    // name goes in a pane of its own under that tab's (`log:properties`).
    if let Ok(moves) = std::env::var("BABOON_APP_MOVE") {
        let state = &mut level_tab(&mut h, id, &key).sidebar;
        for spec in moves.split(',') {
            use crate::app::ui_kit::pane_grid::{Side, TabDrop};
            let (tab, place) = spec.split_once(':').expect("tab:place");
            let into = |side| TabDrop::Into { side, pane: 0, index: usize::MAX };
            let to = match place {
                "left" => into(Side::Left),
                "right" => into(Side::Right),
                other => {
                    let (side, pane, _) = state.grid.place(other).expect("a tab with a place");
                    TabDrop::Split { side, pane, below: true }
                }
            };
            let tab: &'static str = Box::leak(tab.to_owned().into_boxed_str());
            state.move_tab(host::sidebar::Cards::level(Some(game)), tab, to);
        }
        for _ in 0..30 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // `BABOON_APP_NODE=<catalog key>` (`scen` for Scenery) picks that
    // Hierarchy node, so its elements list under the tree.
    if let Ok(node) = std::env::var("BABOON_APP_NODE") {
        let node: &'static str = Box::leak(node.into_boxed_str());
        let state = &mut level_tab(&mut h, id, &key).hierarchy;
        state.node = Some(node);
        // `BABOON_APP_SINGLE=1` lays it out as one list.
        if std::env::var_os("BABOON_APP_SINGLE").is_some() {
            state.layout = host::sidebar::hierarchy::HierarchyLayout::Single;
        }
        // `BABOON_APP_FOLDERS=1` ticks Group by folder.
        state.folders = std::env::var_os("BABOON_APP_FOLDERS").is_some();
        // `BABOON_APP_EXPAND=<key>,…` opens those nodes too (`item,unit`).
        for key in std::env::var("BABOON_APP_EXPAND").unwrap_or_default().split(',').filter(|key| !key.is_empty()) {
            state.expanded.insert(Box::leak(key.to_owned().into_boxed_str()));
        }
        // `BABOON_APP_SELECT=<n>` selects the node's nth listed element, so
        // the Properties card shows it, once the listing is built.
        if let Some(n) = std::env::var("BABOON_APP_SELECT").ok().and_then(|n| n.parse::<usize>().ok()) {
            let started = Instant::now();
            let listed = loop {
                h.frame(Vec::new());
                if let Some(listed) = level_tab(&mut h, id, &key).hierarchy.listed(node) {
                    break listed;
                }
                assert!(started.elapsed().as_secs() < 60, "the Hierarchy never listed {node}");
                std::thread::sleep(Duration::from_millis(20));
            };
            let subject = *listed.get(n).expect("a listed element to select");
            println!("selected {}", subject.label());
            // `BABOON_APP_TAB=<tab>` shows that right-pane tab (`properties`).
            if let Ok(tab) = std::env::var("BABOON_APP_TAB") {
                let tab: &'static str = Box::leak(tab.into_boxed_str());
                level_tab(&mut h, id, &key).sidebar.show_tab(host::sidebar::Cards::level(Some(game)), tab, f32::INFINITY);
            }
            level_tab(&mut h, id, &key).editor.select(crate::app::model_preview::next::editor::selection::Selection::single(subject));
        }
        for _ in 0..30 {
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // `BABOON_APP_MENU=windows` opens the Windows menu for the shot.
    if std::env::var("BABOON_APP_MENU").as_deref() == Ok("windows") {
        h.click("Windows", 0);
        h.idle(6);
    }
    // `BABOON_APP_TAB_MENU=<tab>` right-clicks that tab in its strip
    // (`view`, `markers`), opening its menu for the shot.
    if let Ok(tab) = std::env::var("BABOON_APP_TAB_MENU") {
        // The panel sits inside the tag page, under its header: move the
        // page's edges by however far the view laid out from it misses the
        // view drawn.
        let mut page = h.tag_page_rect(id, &key);
        let drawn = h.paint_callback_rects()[0];
        let rects_of = |h: &mut Harness, page| host::panel::page_rects(&mut level_tab(h, id, &key).sidebar, Some(game), page);
        let guess = rects_of(&mut h, page).view;
        page.min += drawn.min - guess.min;
        page.max += drawn.max - guess.max;
        let rects = rects_of(&mut h, page);
        assert_eq!(rects.view, drawn, "the panel's page found");
        let at = [host::sidebar::Side::Left, host::sidebar::Side::Right]
            .into_iter()
            .filter_map(|side| rects.sidebar.column(side))
            .flat_map(|column| &column.panes)
            .find_map(|pane| Some(pane.tab_rect(pane.tabs.iter().position(|held| held.id == tab)?).center()))
            .expect("the tab is in a pane");
        h.press_at(at, egui::PointerButton::Secondary);
        h.idle(6);
    }
    let rects = h.paint_callback_rects();
    assert_eq!(rects.len(), 1, "one paint callback for the scenario's view");
    // Shaders and textures are made on workers: shoot until the level's
    // picture is whole.
    let started = Instant::now();
    let mut whole_before_paint = false;
    let shot = loop {
        let shot = h.shoot_wgpu(&render_state);
        let views = &h.app.views[id].caches.model_previews[&key].views;
        // The UI paints its loading card from the previous submission's
        // report. Wait for the first repaint after the gate opened too.
        let whole = views.last_pane().and_then(|pane| views.report(pane, scenario_rotation::is_whole)) == Some(true);
        if let Some(pane) = views.last_pane()
            && whole_before_paint && whole
        {
            views.report(pane, |report| {
                let stats = &report.stats;
                println!("frame: {} draws, {} instances, {} triangles", stats.draws, stats.instances, stats.triangles);
            });
            break shot;
        }
        whole_before_paint = whole;
        assert!(started.elapsed().as_secs() < 120, "the level's picture was never whole");
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(50));
    };
    if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
        let dir = std::path::PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&dir);
        shot.save(dir.join("app_wgpu_scenario.png")).expect("save the shot");
    }
    let ppp = h.recording.as_ref().map_or(1.0, |recording| recording.pixels_per_point);
    let colours = distinct_colours(&shot, rects[0], ppp);
    println!("{colours} colours in the view");
    assert!(colours >= 16, "the view must hold a drawn scene, not a flat fill: {colours} colours");

    // A structure BSP of its own: one paint callback too.
    let bsp = entries
        .iter()
        .find(|entry| entry.display_path.ends_with(".scenario_structure_bsp"))
        .expect("guardian has a structure BSP")
        .display_path
        .clone();
    open_preview(&mut h, &bsp);
    assert_eq!(h.paint_callback_rects().len(), 1, "one paint callback draws the structure BSP");
}

/// The app's shots paint through wgpu ([`Harness::shoot`]): a Halo 3 model
/// page shot on a shooting harness shows the model's whole picture, drawn
/// by the preview's paint callback, in the viewport's rect. The control: the
/// same page with the render model hidden, whose viewport holds only the
/// backdrop and grid. With `BLAM_TEST_H3EK` naming the kit's tags.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn app_shots_paint_the_model_view_through_wgpu() {
    let root = crate::core::test_kits::kit_tags(GameId::Halo3);
    let folder = "objects/characters/ambient_life/butterfly_b";
    if !root.join(folder).exists() {
        crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &root.join(folder));
        return;
    }
    if wgpu_render_state().is_none() {
        eprintln!("skip: no wgpu adapter");
        return;
    }
    let dir = crate::core::test_kits::guarded_temp_dir("app-shots-wgpu");
    let mut h = Harness::shooting();
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, GameId::Halo3, folder);
    let key = open_model_page(&mut h, &entries, &format!("{folder}/butterfly_b.render_model"));
    let path = dir.join("model.png");
    h.shoot(&path);
    let rects = h.paint_callback_rects();
    assert_eq!(rects.len(), 1, "the object view's one paint callback");
    assert!(h.unsettled_views().is_empty(), "shot once the view settled");
    let id = h.app.model.kits[h.app.model.active].id;
    // The control: the render model hidden, as its header toggle hides it.
    // One frame: it sees the change and builds the frame without the model.
    // The frames after it find that frame made of the present world and the
    // view settled (from the shot's prepare), so they paint the kept picture.
    // The app prepares every frame it paints, but a harness frame prepares
    // nothing, so with more frames between the shot would be of the kept
    // picture, the model still in it.
    h.app.views[id].caches.model_previews.get_mut(&key).expect("the page's preview").object.show_render = false;
    h.frame(Vec::new());
    let hidden_path = dir.join("hidden.png");
    h.shoot(&hidden_path);
    let ppp = h.recording.as_ref().map_or(1.0, |recording| recording.pixels_per_point);
    let shot = image::open(&path).expect("the shot's PNG").to_rgba8();
    let hidden = image::open(&hidden_path).expect("the control's PNG").to_rgba8();
    // The viewport's inside, short of its frame's edge.
    let inside = rects[0].shrink(4.0);
    let changed = changed_pixels(&shot, &hidden, inside, ppp);
    let (drawn, flat) = (distinct_colours(&shot, inside, ppp), distinct_colours(&hidden, inside, ppp));
    println!("{drawn} colours in the view, {flat} with the model hidden; {changed} pixels changed");
    assert!(drawn >= 16, "the view holds a drawn model: {drawn} colours");
    assert!(changed >= 500, "hiding the model changes the shot's view: {changed} pixels");
}

/// Pixels of `a` and `b` inside `rect` (points at `pixels_per_point`) whose
/// colours differ.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
fn changed_pixels(a: &image::RgbaImage, b: &image::RgbaImage, rect: egui::Rect, pixels_per_point: f32) -> usize {
    let x0 = (rect.min.x * pixels_per_point).max(0.0) as u32;
    let y0 = (rect.min.y * pixels_per_point).max(0.0) as u32;
    let x1 = ((rect.max.x * pixels_per_point) as u32).min(a.width()).min(b.width());
    let y1 = ((rect.max.y * pixels_per_point) as u32).min(a.height()).min(b.height());
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| a.get_pixel(x, y).0[..3] != b.get_pixel(x, y).0[..3]).count()
}

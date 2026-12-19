use super::*;
#[cfg(any(target_os = "macos", windows))]
use crate::app::tests::shots::install_kit_subtree;
#[cfg(any(target_os = "macos", windows))]
use crate::app::tests::shots::open_model_page;
use crate::app::tests::typed_edits::press_key;

/// The preview's snapshot: a camera right of the View menu, then its
/// scale menu. Pressed, it asks for the frame on screen at the scale's
/// size; once drawn, the image goes to the clipboard and the status bar
/// says so.
#[test]
fn the_camera_copies_the_frame_on_screen_at_its_scale() {
    use crate::app::model_preview::snapshot::{SnapshotImage, SnapshotPhase, TEST_CLIPBOARD};
    let mut h = Harness::new();
    let _kit = model_preview_pane(&mut h);
    h.idle(4);
    let rect = |h: &Harness, needle: &str| {
        h.painted_rects.iter().find(|(text, _)| text.trim() == needle).map(|(_, rect)| *rect)
    };
    let view = rect(&h, "View").expect("the View menu");
    let scale = rect(&h, "1×").expect("the camera, with its scale");
    let chevron = h.ctx.data(|data| data.get_temp::<egui::Rect>(crate::app::model_preview::snapshot_chevron_id())).expect("its chevron");
    assert!(scale.left() > view.right() + 16.0, "the camera right of View: {view:?} {scale:?}");
    assert!(chevron.left() >= scale.right() && chevron.left() - scale.right() < 16.0, "one button: the chevron joined on its right");
    let id = h.app.model.kits[0].id;
    let key = h.app.views[id].caches.model_previews.keys().next().unwrap().clone();
    fn preview<'a>(h: &'a Harness, id: crate::app::kits::KitId, key: &str) -> &'a crate::app::model_preview::state::ModelPreviewState {
        &h.app.views[id].caches.model_previews[key]
    }
    let points = preview(&h, id, &key).snapshot_source.as_ref().expect("the frame on screen kept").points;

    // The camera half: the icon and its scale.
    h.click_at(scale.center());
    let SnapshotPhase::Drawing(request) = &preview(&h, id, &key).snapshot else {
        panic!("asked for a snapshot")
    };
    let ppp = h.ctx.pixels_per_point();
    assert_eq!(request.size, [points.x, points.y].map(|edge| (edge * ppp).round() as i32), "the viewport's size at 1×");
    // The paint draws it (no GL here): as it leaves its result.
    request.set_result(Ok(SnapshotImage { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 0, 0], finish: None }));
    frames_until(&mut h, "the copy", |h| matches!(preview(h, id, &key).snapshot, SnapshotPhase::Idle));
    h.idle(4);
    let copied = TEST_CLIPBOARD.lock().unwrap().take().expect("written to the clipboard");
    assert_eq!((copied.width, copied.height), (2, 1));
    assert!(h.painted_contains("Copied the preview to the clipboard (2 × 1)"), "{:?}", h.painted);

    // Past a gigabyte of image, the first press asks; the second copies.
    h.app.model.prefs.model_preview_snapshot_scale = 25.0;
    h.idle(4);
    let scale = rect(&h, "25×").expect("the camera at 25×");
    h.click_at(scale.center());
    h.idle(4);
    assert!(matches!(preview(&h, id, &key).snapshot, SnapshotPhase::Confirming(_)), "asks first");
    assert!(h.painted.iter().any(|text| text.contains("press the camera again")), "{:?}", h.painted);
    h.click_at(scale.center());
    let SnapshotPhase::Drawing(request) = &preview(&h, id, &key).snapshot else {
        panic!("the second press copies")
    };
    assert_eq!(request.size, [points.x, points.y].map(|edge| (edge * ppp * 25.0).round() as i32));
}

/// The scale menu: a typed scale past the slider's reach is taken and
/// kept in the preferences, the size it gives shown; 0, a negative and
/// text are refused, the scale kept as it was.
#[test]
fn the_snapshot_scale_menu_takes_any_scale_above_zero() {
    let mut h = Harness::new();
    let _kit = model_preview_pane(&mut h);
    h.idle(4);
    let id = h.app.model.kits[0].id;
    let key = h.app.views[id].caches.model_previews.keys().next().unwrap().clone();
    let points = h.app.views[id].caches.model_previews[&key].snapshot_source.as_ref().unwrap().points;
    let ppp = h.ctx.pixels_per_point();
    let open_menu = |h: &mut Harness| {
        let chevron = h.ctx.data(|data| data.get_temp::<egui::Rect>(crate::app::model_preview::snapshot_chevron_id())).expect("the chevron");
        h.click_at(chevron.center());
        h.idle(4);
    };
    open_menu(&mut h);
    assert!(h.painted_contains("Snapshot scale"), "{:?}", h.painted);
    let id_preview = h.app.views[id].caches.model_previews[&key].snapshot.busy();
    assert!(!id_preview, "the chevron opens the menu; it copies nothing");
    let size = |scale: f32| [points.x, points.y].map(|edge| (edge * ppp * scale).round() as i32);
    let shows = |h: &Harness, [width, height]: [i32; 2]| {
        [width, height].iter().all(|edge| h.painted.iter().any(|text| text.trim() == edge.to_string()))
    };
    assert!(shows(&h, size(1.0)), "the size at 1×: {:?}", h.painted);
    let typed = |h: &mut Harness, text: &str| {
        let label = h.painted_rects.iter().find(|(painted, _)| painted.trim() == "Scale").map(|(_, rect)| *rect).unwrap();
        h.click_at(egui::pos2(label.right() + 40.0, label.center().y));
        press_key(h, egui::Key::A, egui::Modifiers::COMMAND);
        h.frame(vec![egui::Event::Text(text.to_owned())]);
        press_key(h, egui::Key::Enter, egui::Modifiers::NONE);
        h.idle(4);
    };
    typed(&mut h, "25");
    assert_eq!(h.app.model.prefs.model_preview_snapshot_scale, 25.0, "past the slider, kept");
    if !h.painted_contains("Snapshot scale") {
        open_menu(&mut h);
    }
    assert!(shows(&h, size(25.0)), "the size at 25×: {:?}", h.painted);
    // The size boxes: a width typed sets the scale, the height following
    // at the viewport's ratio; a height typed, the width.
    let in_box = |h: &mut Harness, nth: usize, text: &str| {
        if !h.painted_contains("Snapshot scale") {
            open_menu(h);
        }
        let size = h.painted_rects.iter().find(|(painted, _)| painted.trim() == "Size").map(|(_, rect)| *rect).unwrap();
        let times = h.painted_rects.iter().find(|(painted, rect)| painted.trim() == "×" && (rect.center().y - size.center().y).abs() < 6.0).map(|(_, rect)| *rect).unwrap();
        let x = if nth == 0 { (size.right() + times.left()) / 2.0 } else { times.right() + 30.0 };
        h.click_at(egui::pos2(x, size.center().y));
        press_key(h, egui::Key::A, egui::Modifiers::COMMAND);
        h.frame(vec![egui::Event::Text(text.to_owned())]);
        press_key(h, egui::Key::Enter, egui::Modifiers::NONE);
        h.idle(4);
    };
    let viewport = [points.x * ppp, points.y * ppp];
    in_box(&mut h, 0, "2000");
    let scale = h.app.model.prefs.model_preview_snapshot_scale;
    assert!((scale - 2000.0 / viewport[0]).abs() < 1e-4, "the width sets the scale: {scale}");
    assert!(h.painted.iter().any(|text| text.trim() == ((viewport[1] * scale).round() as i32).to_string()), "the height follows: {:?}", h.painted);
    in_box(&mut h, 1, "500");
    let scale = h.app.model.prefs.model_preview_snapshot_scale;
    assert!((scale - 500.0 / viewport[1]).abs() < 1e-4, "the height sets the scale: {scale}");
    assert!(h.painted.iter().any(|text| text.trim() == ((viewport[0] * scale).round() as i32).to_string()), "the width follows: {:?}", h.painted);
    in_box(&mut h, 0, "12.5");
    assert!(
        (h.app.model.prefs.model_preview_snapshot_scale - scale).abs() < 1e-6,
        "a fraction of a pixel refused: {} was {scale}",
        h.app.model.prefs.model_preview_snapshot_scale
    );
    h.app.model.prefs.model_preview_snapshot_scale = 25.0;
    h.idle(4);
    for refused in ["0", "-2", "abc"] {
        if !h.painted_contains("Snapshot scale") {
            open_menu(&mut h);
        }
        typed(&mut h, refused);
        assert_eq!(h.app.model.prefs.model_preview_snapshot_scale, 25.0, "{refused:?} refused");
    }
}

/// The shading last picked from the Shading menu is kept, and a preview
/// opens on it; a preview made later of another model opens on Game
/// Shaders too, without the menu. Only a pick is kept: a preview drawing
/// Solid because its game draws no textures doesn't change it.
#[test]
fn the_preview_opens_on_the_shading_last_picked() {
    use crate::app::model_preview::ModelShading;
    let mut h = Harness::new();
    let _kit = model_preview_pane(&mut h);
    h.idle(4);
    assert_eq!(h.app.model.prefs.model_preview_shading, ModelShading::Textured, "Textured to begin with");
    // The menu's button pads its label.
    let menu = h.painted_rects.iter().find(|(text, _)| text.trim() == "Textured").map(|(_, rect)| *rect).expect("the Shading menu");
    h.click_at(menu.center());
    h.idle(4);
    h.click("Game Shaders", 0);
    h.idle(4);
    assert_eq!(h.app.model.prefs.model_preview_shading, ModelShading::GameShaders, "the pick kept");

    // A preview made afresh (as for another tag) opens on it.
    let id = h.app.model.kits[0].id;
    let key = h.app.views[id].caches.model_previews.keys().next().unwrap().clone();
    h.app.views[id].caches.model_previews.insert(
        key.clone(),
        crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test(&key),
    );
    h.idle(4);
    assert_eq!(h.app.views[id].caches.model_previews[&key].shading(), ModelShading::GameShaders, "opens on it");

    // A game's own fallback isn't a pick.
    if let Some(state) = h.app.views[id].caches.model_previews.get_mut(&key) {
        state.set_shading(ModelShading::Solid);
    }
    h.idle(4);
    assert_eq!(h.app.model.prefs.model_preview_shading, ModelShading::GameShaders, "kept as picked");
}

/// Refresh Model sits in the viewport's header, left of the Shading
/// menu, not in the sidebar, and pressing it loads the preview again.
#[test]
fn refresh_model_is_in_the_viewport_header_and_reloads() {
    let mut h = Harness::new();
    let _kit = model_preview_pane(&mut h);
    let rect_of = |h: &Harness, needle: &str| {
        h.painted_rects
            .iter()
            .filter(|(text, _)| text.trim() == needle)
            .map(|(_, rect)| *rect)
            .collect::<Vec<_>>()
    };
    let refresh = rect_of(&h, "Refresh Model");
    assert_eq!(refresh.len(), 1, "{:?}", h.painted);
    let refresh = refresh[0];
    // The Shading menu, labelled with its choice.
    let shading = rect_of(&h, "Textured")[0];
    let setup = rect_of(&h, "Permutations")[0];
    // The card's title, under the page's tab of the same name.
    let title = rect_of(&h, "Model Preview")
        .into_iter()
        .max_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap();
    assert!(refresh.right() < shading.left(), "refresh {refresh:?}, shading {shading:?}");
    assert!(refresh.right() < setup.left(), "not left of the sidebar: {refresh:?}");
    // The sidebar's panel starts level with the viewport's card, and
    // its first card inside it, past its border and padding.
    let inset = crate::app::model_preview::SETUP_PANEL_PADDING + 1.0;
    assert!(
        (setup.center().y - title.center().y - inset).abs() < 1.0,
        "first card {setup:?}, viewport title {title:?}"
    );
    // Its cards stop short of the sidebar's right edge by the same
    // border and padding as at the left; the scroll bar floats over that
    // padding. The rightmost control on the card's title row is its
    // Reset. The sidebar starts 36 points left of the card's title (8 of
    // padding, a 24-point toggle and a 4-point gap), and the panel's
    // border and padding before that.
    // The width kept is the cards', the tab strip beside them.
    let sidebar_right =
        setup.left() - 36.0 - inset + h.app.model.prefs.model_setup_width + crate::app::ui_kit::dock::TAB_RAIL_WIDTH;
    let reset = h.ctx.viewport(|viewport| {
        viewport
            .prev_pass
            .widgets
            .layers()
            .flat_map(|(_, widgets)| widgets.iter())
            .filter(|widget| {
                widget.sense.senses_click()
                    && widget.rect.left() > setup.right()
                    && widget.rect.top() < setup.center().y
                    && widget.rect.bottom() > setup.center().y
            })
            .map(|widget| widget.rect)
            .max_by(|a, b| a.right().total_cmp(&b.right()))
            .expect("the card's Reset")
    });
    assert!(
        reset.right() <= sidebar_right - inset - 7.0,
        "Reset {reset:?} in the padding of a sidebar ending at {sidebar_right}"
    );
    assert!((refresh.center().y - title.center().y).abs() < 4.0, "not on the header row");
    let id = h.app.model.kits[h.app.model.active].id;
    // The geometry the page shows, once loaded: every load gets a new
    // id. A small model can load again within the click's frames, so
    // the check is that it's not the same load, not that it's loading.
    let loaded = |h: &Harness| {
        let previews = &h.app.views[id].caches.model_previews;
        let (key, state) = previews.iter().next().unwrap();
        let data = state.data.as_ref().and_then(|data| data.as_ref().ok());
        data.filter(|_| !state.needs_preview_load(key)).map(|data| data.geometry_id)
    };
    let before = loaded(&h);
    assert!(before.is_some());
    h.click("Refresh Model", 0);
    assert_ne!(loaded(&h), before, "Refresh Model left the same load in place");
}

/// Switching Game Shaders loads the model again, and only the viewport
/// waits on it: the header keeps its buttons rather than the bare title,
/// and the sidebar keeps its cards, every pass until the load lands.
#[test]
fn a_game_shaders_switch_keeps_the_page_while_the_model_reloads() {
    let mut h = Harness::new();
    let _kit = model_preview_pane(&mut h);
    fn state(h: &mut Harness) -> &mut crate::app::model_preview::state::ModelPreviewState {
        let id = h.app.model.kits[h.app.model.active].id;
        h.app.views[id]
            .caches
            .model_previews
            .values_mut()
            .next()
            .unwrap()
    }
    let painted = |h: &Harness, needle: &str| h.painted.iter().any(|text| text.trim() == needle);
    assert!(painted(&h, "Refresh Model") && painted(&h, "Permutations"));
    state(&mut h).game_shaders = true;
    // The pass that asks for the load, then passes with it out: its
    // answer is held off by taking it for a superseded one.
    for pass in 0..4 {
        h.frame(Vec::new());
        assert!(painted(&h, "Refresh Model"), "the header lost its buttons: {:?}", h.painted);
        assert!(painted(&h, "Permutations"), "the sidebar lost its cards: {:?}", h.painted);
        if pass == 0 {
            assert!(state(&mut h).reloading.is_some(), "the old model was not held aside");
            state(&mut h).preview_load_id = Some(u64::MAX);
        }
    }
    // Asked for again, it lands, and the old model goes.
    state(&mut h).preview_load_id = None;
    for _ in 0..400 {
        h.frame(Vec::new());
        let key = state(&mut h).loaded_key.clone().unwrap();
        if !state(&mut h).needs_preview_load(&key) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(state(&mut h).reloading.is_none(), "the old model was kept past its load");
}

/// A loaded model's viewport draws it: the page holds the model's data
/// out of its state while it draws, and asked of the state then, the
/// viewport took itself for reloading and showed loading rings forever.
/// Drawn, the viewport queues the wgpu object view's paint callback once
/// the view's draws have built; the control, the same page with no
/// renderer installed, queues none, so the callback is the view's. Skipped
/// with no wgpu adapter.
#[test]
fn a_loaded_models_viewport_draws_instead_of_waiting() {
    let painted = |h: &Harness| {
        h.recording.as_ref().unwrap().shapes.iter().any(|clipped| matches!(clipped.shape, egui::Shape::Callback(_)))
    };
    let mut bare = Harness::recording();
    let _bare_kit = model_preview_pane(&mut bare);
    bare.frame(Vec::new());
    assert!(!painted(&bare), "control: no renderer installed, no view painted");

    let Some(render_state) = crate::app::tests::shots::wgpu_render_state() else {
        eprintln!("skip: no wgpu adapter");
        return;
    };
    let mut h = Harness::recording();
    crate::app::model_preview::next::host::install(&h.ctx, Some(&render_state));
    let _kit = model_preview_pane(&mut h);
    // The view's draws build in the background, then it paints.
    frames_until(&mut h, "the viewport to paint the model", painted);
}

/// The sidebar's left edge drags its width, which is saved and kept
/// within its clamp; a drag inside the sidebar leaves it.
#[test]
fn dragging_the_model_setup_edge_sets_and_saves_its_width() {
    use crate::app::model_preview::{DEFAULT_MODEL_SETUP_WIDTH, MIN_MODEL_SETUP_WIDTH};
    let mut h = Harness::new();
    let _kit = model_preview_pane(&mut h);
    let setup_title = |h: &Harness| {
        h.painted_rects
            .iter()
            .find(|(text, _)| text == "Permutations")
            .map(|(_, rect)| *rect)
            .expect("the sidebar's first card's title")
    };
    assert_eq!(h.app.model.prefs.model_setup_width, DEFAULT_MODEL_SETUP_WIDTH);
    // Inside the sidebar's header: nothing changes.
    let title = setup_title(&h);
    h.drag(title.center(), egui::vec2(-100.0, 0.0));
    assert_eq!(h.app.model.prefs.model_setup_width, DEFAULT_MODEL_SETUP_WIDTH);
    // The gap left of the sidebar (the title sits past 8 points of header
    // padding, 8 of the panel's, the border and the 34-point tab strip; then the
    // 8-point gap): wider by what it moved.
    let edge = egui::pos2(title.left() - 47.0, title.center().y + 100.0);
    h.drag(edge, egui::vec2(-100.0, 0.0));
    let widened = h.app.model.prefs.model_setup_width;
    assert!((widened - (DEFAULT_MODEL_SETUP_WIDTH + 100.0)).abs() < 1.0, "{widened}");
    assert!((setup_title(&h).left() - (title.left() - 100.0)).abs() < 1.0);
    // Far to the right: no narrower than its least.
    let edge = egui::pos2(setup_title(&h).left() - 47.0, edge.y);
    h.drag(edge, egui::vec2(2_000.0, 0.0));
    assert_eq!(h.app.model.prefs.model_setup_width, MIN_MODEL_SETUP_WIDTH);
    // Far to the left: the viewport keeps its least width.
    let edge = egui::pos2(setup_title(&h).left() - 47.0, edge.y);
    h.drag(edge, egui::vec2(-3_000.0, 0.0));
    let widest = h.app.model.prefs.model_setup_width;
    assert!(widest > DEFAULT_MODEL_SETUP_WIDTH + 400.0, "{widest}");
    assert!(widest < SCREEN.x - 320.0, "{widest}");
}

/// The Model Preview tab fills the pane: its Animation Player sits on
/// screen and a wheel over the page header moves nothing. A short pane
/// takes exactly its height too (no least height that overflowed into a
/// scrolling page, as the scenario panel): the player still sits on screen
/// and the page still does not move.
#[test]
fn the_model_preview_tab_fills_the_pane_without_scrolling() {
    let header_after_wheel = |height: f32| {
        let mut h = Harness::new();
        h.screen = egui::vec2(SCREEN.x, height);
        let _kit = model_preview_pane(&mut h);
        let rect_of = |h: &Harness, text: &str| {
            h.painted_rects.iter().find(|(painted, _)| painted == text).map(|(_, rect)| *rect)
        };
        let player = rect_of(&h, "Animation Player");
        let screen = h.screen;
        // The page's own tab row: in the page, and over nothing that
        // scrolls on its own.
        let tabs = rect_of(&h, "Tag Fields").expect("the page's tabs");
        h.frame(vec![pointer_at(tabs.center())]);
        for _ in 0..20 {
            h.frame(vec![wheel(-200.0)]);
        }
        h.idle(4);
        let after = rect_of(&h, "Tag Fields").map(|rect| rect.top());
        (player, screen, tabs.top(), after)
    };
    let (player, screen, before, after) = header_after_wheel(SCREEN.y);
    let player = player.unwrap_or_else(|| panic!("no Animation Player drawn"));
    assert!(player.bottom() <= screen.y, "player {player:?} on a {screen:?} screen");
    assert_eq!(after, Some(before), "the page scrolled");
    // A short pane: squeezed to the pane, not scrolled past it.
    let (player, screen, before, after) = header_after_wheel(420.0);
    let player = player.unwrap_or_else(|| panic!("no Animation Player drawn in a short pane"));
    assert!(player.bottom() <= screen.y, "player {player:?} on a {screen:?} screen");
    assert_eq!(after, Some(before), "a short pane scrolled");
}

/// A real model's preview notes every tag file its jobs read, its
/// shaders and bitmaps among them: what a save or the folder watch checks
/// to reload it. Reads the kit only. With `BLAM_TEST_H3EK` naming the
/// kit's tags.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn model_preview_reads_note_a_real_models_shaders_and_bitmaps() {
    let Ok(root) = std::env::var("BLAM_TEST_H3EK") else {
        eprintln!("skipping: BLAM_TEST_H3EK is not set");
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let mut h = Harness::recording();
    h.frame(Vec::new());
    let folder = "objects/characters/ambient_life/butterfly_b";
    let entries = install_kit_subtree(&mut h, &root, GameId::Halo3, folder);
    let key = open_model_page(&mut h, &entries, &format!("{folder}/butterfly_b.render_model"));
    let id = h.app.model.kits[h.app.model.active].id;
    let read = |h: &Harness, extension: &str| {
        h.app.views[id].caches.model_previews[&key].reads.contains_extension(extension)
    };
    let started = Instant::now();
    while !(read(&h, "shader") && read(&h, "bitmap")) {
        assert!(started.elapsed() < WORKER_WAIT, "the preview never read its shaders and bitmaps");
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(read(&h, "render_model"));
}

/// With View > Show Unsaved Edits on, a real preview draws its shader's
/// unsaved edits: an edit made in memory loads the model again, reading
/// the shader from the document; closing the shader without saving loads
/// it from the file again. Nothing is written to the kit. With
/// `BLAM_TEST_H3EK` naming the kit's tags.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_real_preview_draws_and_drops_a_shaders_unsaved_edits() {
    use crate::core::source::reads::{ReadAs, file_key};
    let Ok(root) = std::env::var("BLAM_TEST_H3EK") else {
        eprintln!("skipping: BLAM_TEST_H3EK is not set");
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let mut h = Harness::recording();
    h.frame(Vec::new());
    h.app.model.prefs.model_preview_unsaved_edits = true;
    let entries = install_kit_subtree(&mut h, &root, GameId::Halo3, "objects/characters/ambient_life");
    let key = open_model_page(&mut h, &entries, "butterfly_b/butterfly_b.render_model");
    let id = h.app.model.kits[h.app.model.active].id;
    let wait = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
        let started = Instant::now();
        while !done(h) {
            assert!(started.elapsed() < WORKER_WAIT, "timed out waiting for {what}");
            h.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait(&mut h, "the shader to be read", &|h| {
        h.app.views[id].caches.model_previews[&key].reads.contains_extension("shader")
    });
    let shader_file = h.app.views[id].caches.model_previews[&key]
        .reads
        .keys()
        .into_iter()
        .find(|file| file.ends_with(".shader"))
        .unwrap();
    let shader = entries
        .iter()
        .find(|entry| matches!(&entry.location, TagEntryLocation::LooseFile(path) if file_key(path) == shader_file))
        .expect("the shader is in the kit")
        .key
        .clone();
    let shader_path = std::path::PathBuf::from(&shader_file);
    let active = h.app.model.active;
    // Beside the preview, as when tuning a shader while watching it.
    h.app.kit_and_view(active).open_tag_pane_beside(&shader);
    h.app.load_tag_in(active, shader.clone(), &h.ctx.clone(), false);
    wait(&mut h, "the shader to open", &|h| h.app.model.kits[active].parsed_tags.contains_key(&shader));

    h.app.model.kits[active].parsed_tags.get_mut(&shader).unwrap().dirty.touch();
    let stamp = h.app.model.kits[active].parsed_tags[&shader].content_stamp();
    wait(&mut h, "the preview to draw the edits", &|h| {
        let state = &h.app.views[id].caches.model_previews[&key];
        state.reads.read_as(&shader_path) == Some(ReadAs::Edits(stamp)) && !state.needs_preview_load(&key)
    });

    // Closed without saving.
    h.app.kit_and_view(active).drop_document(&shader);
    wait(&mut h, "the preview to draw the file again", &|h| {
        let state = &h.app.views[id].caches.model_previews[&key];
        matches!(state.reads.read_as(&shader_path), Some(ReadAs::Disk(_))) && !state.needs_preview_load(&key)
    });
}

/// Refresh Bitmap reads the tag from disk again: a bitmap reimported
/// outside Baboon shows its new image without closing the tab. It is
/// greyed out while the tag has unsaved edits, which a reload would
/// drop. With `BLAM_TEST_H2EK` naming the kit's tags.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn refresh_bitmap_shows_the_bitmap_changed_on_disk() {
    let Ok(kit) = std::env::var("BLAM_TEST_H2EK") else {
        eprintln!("skipping: BLAM_TEST_H2EK is not set");
        return;
    };
    let kit = std::path::PathBuf::from(kit.replace('/', std::path::MAIN_SEPARATOR_STR));
    let root = crate::core::test_kits::guarded_temp_dir("refresh-bitmap");
    let folder = root.join("ui").join("refresh");
    std::fs::create_dir_all(&folder).unwrap();
    let tag = folder.join("picture.bitmap");
    let blip = kit.join("ui").join("hud").join("bitmaps").join("hud_sensor_blip.bitmap");
    let null = kit.join("ui").join("global_bitmaps").join("null.bitmap");
    std::fs::copy(&blip, &tag).unwrap();

    let mut h = Harness::recording();
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, GameId::Halo2, "ui/refresh");
    let key = entries[0].key.clone();
    h.app.select_entry(key.clone(), &h.ctx.clone());
    let id = h.app.model.kits[h.app.model.active].id;
    let decoded = |h: &Harness| {
        h.app.views[id].caches.bitmap_previews.get(&key).and_then(|preview| {
            preview.decoded.as_ref().and_then(|data| data.as_ref().ok()).map(|data| {
                (data.width, data.height, data.rgba.clone())
            })
        })
    };
    let settle = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
        let started = Instant::now();
        while !done(h) {
            h.frame(Vec::new());
            if h.painted.iter().any(|text| text == "Bitmap Preview")
                && !h.painted.iter().any(|text| text.trim() == "Refresh Bitmap")
            {
                h.click("Bitmap Preview", 0);
            }
            assert!(started.elapsed().as_secs() < 60, "{what}: {:?}", h.painted);
            std::thread::sleep(Duration::from_millis(10));
        }
        h.idle(5);
    };
    settle(&mut h, "the first decode", &|h| {
        decoded(h).is_some() && h.painted.iter().any(|text| text.trim() == "Refresh Bitmap")
    });
    let before = decoded(&h).unwrap();
    // BABOON_APP_SHOTS saves the header with Refresh Bitmap.
    if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
        h.shoot(&std::path::PathBuf::from(dir).join("refresh_bitmap.png"));
    }

    // Reimported outside Baboon: the tab still shows the old image.
    std::fs::copy(&null, &tag).unwrap();
    h.idle(5);
    assert_eq!(decoded(&h).unwrap(), before, "nothing reads the disk on its own");

    h.click("Refresh Bitmap", 0);
    settle(&mut h, "the refreshed decode", &|h| {
        decoded(h).is_some_and(|now| now != before)
    });
    assert_eq!(h.app.model.status, "Bitmap refreshed from disk");

    // Unsaved edits grey it out rather than drop them.
    h.app.model.kits[h.app.model.active]
        .parsed_tags
        .get_mut(&key)
        .unwrap()
        .dirty
        .touch();
    h.idle(3);
    assert_eq!(
        h.app.views[id].caches.bitmap_previews[&key].refresh,
        Some(false),
        "greyed out with unsaved edits",
    );
}

/// Halo 2's brute biped, Game Shaders on and a clip playing, switched to
/// its lowest level of detail: only the viewport changes. The sidebar's
/// cards and the player stay as they were, frame by frame, while the
/// model loads and while its materials, collision and physics, weapons
/// and clip follow. With `BLAM_TEST_H2EK` naming the kit's tags.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_level_of_detail_switch_keeps_the_page_steady() {
    let Ok(root) = std::env::var("BLAM_TEST_H2EK") else {
        eprintln!("skipping: BLAM_TEST_H2EK is not set");
        return;
    };
    let root = std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR));
    let mut h = Harness::recording();
    // Tall enough for every card it watches, the Materials card's header
    // among them.
    h.screen = egui::vec2(SCREEN.x, SCREEN.y + 200.0);
    h.frame(Vec::new());
    // Kits lay the brute out either way.
    let folder = ["objects/characters/brute", "objects/characters/covenant/brute"]
        .into_iter()
        .find(|folder| folder.split('/').fold(root.clone(), |path, name| path.join(name)).is_dir())
        .expect("the kit's brute");
    let entries = install_kit_subtree(&mut h, &root, GameId::Halo2, folder);
    let key = open_model_page(&mut h, &entries, &format!("{folder}/brute.biped"));
    let id = h.app.model.kits[h.app.model.active].id;
    let state = h.app.views[id].caches.model_previews.get_mut(&key).unwrap();
    state.set_shading(crate::app::model_preview::ModelShading::GameShaders);
    let started = Instant::now();
    let watch = [
        "Permutations", "Weapons", "Effects", "Object Functions", "Primary", "body",
        "Animation Player", "combat:rifle:idle", "physics",
    ];
    let shown = |h: &Harness| -> Vec<&str> {
        watch
            .iter()
            .copied()
            .filter(|label| h.painted.iter().any(|text| text.contains(label)))
            .collect()
    };
    // Settled: Game Shaders' cards drawn and the clip playing.
    let mut picked = false;
    loop {
        h.frame(Vec::new());
        let state = h.app.views[id].caches.model_previews.get_mut(&key).unwrap();
        if !picked
            && !state.needs_preview_load(&key)
            && let Some(Ok(data)) = &state.data
            && let Some(animations) = &data.animations
        {
            state.animation.selected =
                animations.iter().position(|entry| entry.name.contains("rifle:idle"));
            picked = true;
        }
        let now = shown(&h);
        // The Model tab's cards are the ones on show (Object Functions has
        // a tab of its own).
        if now.contains(&"Permutations") && now.contains(&"body") && now.contains(&"combat:rifle:idle") {
            break;
        }
        assert!(started.elapsed().as_secs() < 120, "never settled: {now:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    h.idle(30);
    let before = shown(&h);
    assert!(!before.contains(&"physics"), "the physics overlay is no region: {before:?}");
    h.app.views[id].caches.model_previews.get_mut(&key).unwrap().detail_level = Some(0);
    let started = Instant::now();
    let mut frame = 0;
    loop {
        h.frame(Vec::new());
        assert_eq!(shown(&h), before, "frame {frame} of the switch");
        let state = &h.app.views[id].caches.model_previews[&key];
        if !state.needs_preview_load(&key) && state.settling.is_none() {
            break;
        }
        assert!(started.elapsed().as_secs() < 120, "the switch never settled");
        frame += 1;
        std::thread::sleep(Duration::from_millis(5));
    }
    // The page drawn live again is the page it held.
    h.idle(30);
    assert_eq!(shown(&h), before, "after the switch");
    let state = &h.app.views[id].caches.model_previews[&key];
    assert_eq!(state.loaded.detail_level, Some(0));
    assert!(frame > 0, "the switch loaded nothing");
}

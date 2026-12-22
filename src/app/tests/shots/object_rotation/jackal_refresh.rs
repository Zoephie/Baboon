//! Full-app Halo 2 bitmap refresh with a real folder watch and wgpu.
//! Run this ignored test in its own process under an external timeout: a
//! blocked UI frame cannot reach an assertion in the test loop.

use super::{Frame, GameId, Harness, ModelShading, PlaybackKey, SETUP_TIMEOUT, ViewportResources, Window};
use super::{entry_ending_with, frames_until, install_kit_subtree, last_view_settled, preview};
use crate::app::loose_fixture::{edit_field, real_of};
use crate::core::source::reads::ReadAs;
use crate::core::source::TagEntryLocation;
use crate::core::test_kits::{guarded_temp_dir, h2ek_tags};
use blam_tags::tag_files::tag_fields::TagFieldData;
use blam_tags::tag_files::tag_files_sync::TagFileCheck;
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const CROUCH_TIME: &str = "crouch transition time";
const INTERRUPT: &str = "BABOON_H2_JACKAL_REFRESH_INTERRUPT";

/// Run in a fresh process over the interrupted fixture. Neither the
/// preview's copy of the tag nor its parsed tag cache can satisfy the read.
#[test]
#[ignore = "run on BLAM_TEST_H2EK pointing to a disposable interrupted Jackal refresh fixture"]
fn interrupted_jackal_reopens_from_a_fresh_browser_scan() {
    let root = h2ek_tags();
    let before = fs::read(root.parent().unwrap().join("jackal.before")).expect("interrupted fixture");
    let mut h = Harness::recording();
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, GameId::Halo2, "objects/characters");
    let entry = entry_ending_with(&entries, "jackal/jackal.biped");
    let TagEntryLocation::LooseFile(biped) = &entry.location else { panic!("loose fixture") };
    let active = h.app.model.active;
    let names = &h.app.model.kits[active].names;
    let index = crate::core::source::refresh_entry_index("halo2_mcc", &root, names).unwrap();
    assert!(index.entries.iter().any(|e| e.key == entry.key));
    h.app.apply_entry_index_refresh(active, index, &h.ctx);
    h.app.select_entry(entry.key.clone(), &h.ctx.clone());
    frames_until(&mut h, "Jackal after interrupt", |h| h.app.model.kits[active].parsed_tags.contains_key(&entry.key));
    let doc = &h.app.model.kits[active].parsed_tags[&entry.key];
    assert!(real_of(doc.tag(), CROUCH_TIME).is_some() && !doc.dirty.is_set());
    assert!(fs::read(biped).unwrap() == before, "tag changed on restart");
}

/// Make independent copies. The only mutable tag fixture is under `tags`
/// in the test's disposable directory.
fn copy_stock(from: &Path, to: &Path) {
    let kind = fs::symlink_metadata(from)
        .unwrap_or_else(|error| panic!("{}: {error}", from.display()))
        .file_type();
    if kind.is_dir() {
        fs::create_dir_all(to).unwrap();
        for child in fs::read_dir(from).unwrap() {
            let child = child.unwrap();
            copy_stock(&child.path(), &to.join(child.file_name()));
        }
    } else {
        assert!(kind.is_file(), "expected a regular kit file: {}", from.display());
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(from, to).unwrap_or_else(|error| panic!("copy {}: {error}", from.display()));
    }
}

fn copy_jackal(stock: &Path, scratch: &Path) -> (&'static str, PathBuf) {
    let jackal = ["objects/characters/jackal", "objects/characters/covenant/jackal"]
        .into_iter()
        .find(|folder| stock.join(folder).join("jackal.biped").is_file())
        .expect("BLAM_TEST_H2EK must name the stock Halo 2 tags folder containing Jackal");
    let tags = scratch.join("tags");
    for folder in [
        jackal,
        "shaders",
        "rasterizer/pixel_shaders_dx9",
        "rasterizer/vertex_shaders_dx9",
    ] {
        copy_stock(&stock.join(folder), &tags.join(folder));
    }
    // Shared default textures and shaders outside the DX9 directories.
    for file in fs::read_dir(stock.join("rasterizer")).unwrap() {
        let file = file.unwrap();
        if file.file_type().unwrap().is_file() {
            copy_stock(&file.path(), &tags.join("rasterizer").join(file.file_name()));
        }
    }
    let tag_test = stock.parent().unwrap().join("halo2_tag_test.exe");
    if tag_test.is_file() {
        copy_stock(&tag_test, &scratch.join("halo2_tag_test.exe"));
    }
    (jackal, tags)
}

/// Atomically replace a valid bitmap with a different valid serialization,
/// without depending on Tool or changing its GPU texture shape. Blur filter
/// size is an import setting; the existing stored mipmaps stay usable.
fn rewrite_bitmap(path: &Path) {
    let before = fs::read(path).unwrap();
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    let decode = |bytes: &[u8]| crate::core::source::read_tag_from_bytes(
        bytes, Some(GameId::Halo2), Some(crate::core::bundled::definitions_root()), u32::from_be_bytes(*b"bitm"),
    ).expect("a Halo 2 bitmap");
    let mut bitmap = decode(&before);
    let blur = bitmap.root().read_real("blur filter size").unwrap();
    let changed = if blur == 0.0 { 1.0 } else { 0.0 };
    bitmap.root_mut().field_mut("blur filter size").unwrap()
        .set(TagFieldData::Real(changed)).unwrap();
    let after = bitmap.write_to_bytes().unwrap();
    assert!(after != before, "bitmap rewrite must change the file's bytes");
    assert_eq!(decode(&after).root().read_real("blur filter size"), Some(changed));
    crate::core::fs_atomic::write_atomic(path, &after).unwrap();
    // Detect the rewrite even on a file system with coarse timestamps.
    fs::File::options().write(true).open(path).unwrap()
        .set_modified(modified + Duration::from_secs(120)).unwrap();
}

/// Return the base load ID only while this frame is drawing settled Game
/// Shaders for a current load. Overlay arrival alone never changes this ID.
fn drawn_load(window: &Window, frame: &Frame, h: &Harness, object: &PlaybackKey) -> Option<u64> {
    let state = h.app.views[object.kit].caches.model_previews.get(&object.key)?;
    let data = match state.data.as_ref()? {
        Ok(data) => data,
        Err(error) => panic!("Jackal preview: {error}"),
    };
    if state.needs_preview_load(&object.key) || state.textures_pending
        || frame.viewport.is_none() || frame.building || !last_view_settled(&h.ctx)
    {
        return None;
    }
    let textures = data.textures_for(true)?;
    assert!(state.game_shaders);
    assert!(textures.iter().any(|material| material.dx9_layers.iter().any(|passes| !passes.is_empty())),
        "the copied kit must resolve Jackal's Halo 2 shader passes");
    let renderer = window.state.renderer.read();
    let resources = renderer.callback_resources.get::<ViewportResources>().expect("installed viewport renderer");
    assert!(resources.failure().is_none(), "{:?}", resources.failure());
    (resources.view_count() == 1 && resources.pipelines_idle()).then_some(data.geometry_id)
}

#[test]
#[ignore = "stock BLAM_TEST_H2EK and GPU required; run in isolation under an external timeout"]
fn jackal_preview_refreshes_after_an_external_bitmap_rewrite() {
    assert!(std::env::var_os("BLAM_TEST_H2EK").is_some(), "set BLAM_TEST_H2EK to the Halo 2 tags folder");
    let scratch = guarded_temp_dir("h2-jackal-refresh");
    let scratch_path = crate::core::tag_key::without_verbatim_prefix(&fs::canonicalize(scratch.path()).unwrap());
    eprintln!("Jackal refresh fixture: {}", scratch_path.display());
    let (jackal, tags) = copy_jackal(&h2ek_tags(), &scratch_path);
    let relative_biped = format!("{jackal}/jackal.biped");

    let mut h = Harness::shooting();
    h.app.model.prefs.model_preview_shading = ModelShading::GameShaders;
    let entries = install_kit_subtree(&mut h, &tags, GameId::Halo2, jackal);
    let entry = entry_ending_with(&entries, &relative_biped);
    let TagEntryLocation::LooseFile(biped) = &entry.location else { panic!("expected a copied loose biped") };
    let original = fs::read(biped).unwrap();
    let active = h.app.model.active;
    let kit = h.app.model.kits[active].id;
    assert!(h.app.model.kits[active].disk.folder.is_some(), "expected a real folder watch");
    let object = PlaybackKey { kit, key: entry.key.clone() };
    h.app.select_entry(object.key.clone(), &h.ctx.clone());
    let tab = crate::app::model_preview::preview_panel_title(entry.group_tag);
    frames_until(&mut h, tab, |h| {
        h.app.model.kits[active].parsed_tags.contains_key(&object.key)
            && h.painted.iter().any(|text| text == tab)
    });
    let document = &h.app.model.kits[active].parsed_tags[&object.key];
    let edited = if real_of(document.tag(), CROUCH_TIME).unwrap() == 0.25 { 0.5 } else { 0.25 };
    edit_field(&mut h.app, &object.key, CROUCH_TIME, &edited.to_string());
    let edited_stamp = h.app.model.kits[active].parsed_tags[&object.key].content_stamp();
    let check_document = |h: &Harness| {
        assert!(h.app.views[kit].has_pane(&object.key), "the Jackal tab closed");
        let document = &h.app.model.kits[active].parsed_tags[&object.key];
        assert!(document.dirty.is_set(), "the Jackal edit was cleared");
        assert_eq!(document.content_stamp(), edited_stamp, "the open document changed");
        assert_eq!(real_of(document.tag(), CROUCH_TIME), Some(edited));
    };
    check_document(&h);

    h.click(tab, 0);
    let window = Window::new(&mut h);
    let started = Instant::now();
    let (original_load, bitmap, old_stamp) = loop {
        let frame = window.frame(&mut h, Vec::new());
        if let Some(load) = drawn_load(&window, &frame, &h, &object) {
            let reads = &preview(&h, &object).reads;
            // Pick a real, present Jackal bitmap the preview opened. Prefer
            // the torso, but account for kit variants and suppressed maps.
            let mut bitmaps: Vec<_> = fs::read_dir(tags.join(jackal).join("bitmaps")).unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("bitmap")))
                .collect();
            bitmaps.sort();
            let torso = tags.join(jackal).join("bitmaps/torso.bitmap");
            if let Some(index) = bitmaps.iter().position(|path| *path == torso) {
                bitmaps.swap(0, index);
            }
            let (bitmap, stamp) = bitmaps.into_iter().find_map(|path| match reads.read_as(&path) {
                Some(ReadAs::Disk(Some(stamp))) => Some((path, stamp)),
                _ => None,
            }).expect("the shaded preview must read a copied Jackal bitmap");
            break (load, bitmap, stamp);
        }
        assert!(started.elapsed() < SETUP_TIMEOUT, "the initial Jackal preview never settled");
        std::thread::sleep(Duration::from_millis(10));
    };

    let away_at = Instant::now();
    h.time += 1.0 / 60.0;
    let frame = window.with_focus(&mut h, false, vec![egui::Event::WindowFocused(false)]);
    assert!(frame.viewport.is_some());
    assert!(!h.app.documents.window_focused);
    assert_eq!(old_stamp.check(&bitmap), TagFileCheck::Same);
    rewrite_bitmap(&bitmap);
    assert!(matches!(old_stamp.check(&bitmap), TagFileCheck::Changed(_)), "the rewritten bitmap must invalidate its recorded stamp");

    // Let the native watch accumulate and settle while no UI frame consumes
    // it, as with the application covered by Tool.
    std::thread::sleep(Duration::from_secs(10).saturating_sub(away_at.elapsed()));
    let interrupt = std::env::var_os(INTERRUPT).is_some();
    let previous_reads = preview(&h, &object).reads.clone();

    // Resume through the app's normal focus/watch logic.
    assert!(h.app.model.kits[active].disk.trusted(), "the native watch did not hear the bitmap rewrite");
    h.time += away_at.elapsed().as_secs_f64();
    let resumed = Instant::now();
    let mut frame = window.with_focus(&mut h, true, vec![egui::Event::WindowFocused(true)]);
    assert!(h.app.documents.window_focused);
    let mut longest_ui = frame.ui;
    let mut frames = 1;
    let fresh_load = loop {
        check_document(&h);
        if interrupt && !previous_reads.same_recording(&preview(&h, &object).reads) {
            // The replacement load has started. The external runner kills
            // only this child and examines the disposable directory.
            fs::write(scratch_path.join("jackal.before"), &original).unwrap();
            let ready = scratch_path.join("ready");
            crate::core::fs_atomic::write_atomic(&ready, format!(
                "pid={}\nbiped={}\noriginal={}\nbitmap={}\n",
                std::process::id(), biped.display(), scratch_path.join("jackal.before").display(), bitmap.display(),
            ).as_bytes()).unwrap();
            eprintln!("Jackal interrupt window ready: {}", ready.display());
            std::thread::park_timeout(Duration::from_secs(30));
            panic!("interrupt requested but the test runner did not terminate the child");
        }
        if let Some(id) = drawn_load(&window, &frame, &h, &object)
            && id != original_load
            && matches!(preview(&h, &object).reads.read_as(&bitmap),
                Some(ReadAs::Disk(Some(stamp))) if stamp != old_stamp && stamp.check(&bitmap) == TagFileCheck::Same)
        {
            break id;
        }
        assert!(resumed.elapsed() < SETUP_TIMEOUT, "no settled reload of {}", bitmap.display());
        std::thread::sleep(Duration::from_millis(10));
        frame = window.frame(&mut h, Vec::new());
        longest_ui = longest_ui.max(frame.ui);
        frames += 1;
    };
    for _ in 0..3 {
        let frame = window.frame(&mut h, Vec::new());
        assert_eq!(drawn_load(&window, &frame, &h, &object), Some(fresh_load));
        check_document(&h);
    }
    assert!(fs::read(biped).unwrap() == original, "the on-disk biped bytes changed");

    eprintln!("Jackal refresh: {original_load} -> {fresh_load}, {frames} frames in {:?}, longest UI frame {longest_ui:?}", resumed.elapsed());
}

use super::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::app::model_preview::ModelShading;
use crate::app::model_preview::state::{ModelPreviewState, ModelTagPanelTab, PreviewTab};
#[cfg(any(target_os = "macos", windows))]
use crate::app::tests::shots::{install_kit_subtree, open_model_page};
use crate::app::tests::shots::wgpu_render_state;
use crate::app::tests::typed_edits::press_key;
#[cfg(any(target_os = "macos", windows))]
use blam_tags::{TagKey, TagVersion};

/// An app whose previews draw, on a graphics device of the test's own: every
/// window of it is painted as eframe does, one inside the frame of the first.
pub(super) struct Drawn {
    pub(super) h: Harness,
    render_state: eframe::egui_wgpu::RenderState,
    other_windows: Rc<RefCell<Vec<OtherWindow>>>,
}

/// What a window but the first has drawn in an app frame.
struct OtherWindow {
    shapes: Vec<egui::epaint::ClippedShape>,
    textures: Vec<(egui::TextureId, egui::epaint::ImageDelta)>,
}

/// A tab's preview page: its kit and tag.
#[derive(Clone, Debug)]
pub(super) struct PageOf {
    pub(super) kit: KitId,
    pub(super) key: String,
}

impl PageOf {
    pub(super) fn of<'a>(&self, h: &'a Harness) -> &'a PreviewTab {
        &h.app.views[self.kit].caches.model_previews[&self.key]
    }

    pub(super) fn of_mut<'a>(&self, h: &'a mut Harness) -> &'a mut PreviewTab {
        h.app.views[self.kit].caches.model_previews.get_mut(&self.key).expect("the tag's preview page")
    }

    /// Which load is on show: another one after every load.
    fn load(&self, h: &Harness) -> Option<u64> {
        self.of(h).shown().map(|shown| shown.world.id.get())
    }
}

impl Drawn {
    /// `None`, said, on a machine without a graphics device.
    pub(super) fn new() -> Option<Self> {
        let Some(render_state) = wgpu_render_state() else {
            eprintln!("skipping: no graphics device");
            return None;
        };
        let h = Harness::recording();
        crate::app::model_preview::next::host::install(&h.ctx, &render_state);
        let other_windows = keep_other_windows(&h.ctx);
        Some(Self { h, render_state, other_windows })
    }

    /// The page of the active kit's tag, which is the only one with a preview.
    fn only_page(&self) -> PageOf {
        let kit = self.h.app.model.kits[self.h.app.model.active].id;
        let mut keys = self.h.app.views[kit].caches.model_previews.keys();
        let key = keys.next().expect("a preview page").clone();
        assert_eq!(keys.next(), None, "one preview page");
        PageOf { kit, key }
    }

    /// One app frame without input, painted: the renderer draws only then,
    /// and what it says of its picture is there at the next.
    pub(super) fn frame(&mut self) {
        let uploaded = self.recording().textures.len();
        self.h.frame(Vec::new());
        let (mut shapes, mut textures) = (Vec::new(), Vec::new());
        for window in self.other_windows.take() {
            shapes.push(window.shapes);
            textures.extend(window.textures);
        }
        // Their passes end before the first window's, so what they upload
        // comes before what that one does.
        drop(self.recording().textures.splice(uploaded..uploaded, textures));
        self.h.shoot_wgpu(&self.render_state);
        for shapes in shapes {
            let first = std::mem::replace(&mut self.recording().shapes, shapes);
            self.h.shoot_wgpu(&self.render_state);
            self.recording().shapes = first;
        }
    }

    /// The app as it is, saved as `name`.png in the folder `BABOON_APP_SHOTS`
    /// names; nothing without one.
    pub(super) fn shoot(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("BABOON_APP_SHOTS") {
            let path = std::path::PathBuf::from(folder).join(format!("{name}.png"));
            self.h.shoot_wgpu(&self.render_state).save(path).expect("the picture is written");
        }
    }

    fn recording(&mut self) -> &mut super::harness::Recording {
        self.h.recording.as_mut().expect("a recording harness")
    }

    /// Painted frames until `done`, or a panic naming `what`.
    pub(super) fn until(&mut self, what: &str, done: impl Fn(&Harness) -> bool) {
        let started = Instant::now();
        while !done(&self.h) {
            assert!(started.elapsed() < WORKER_WAIT, "timed out waiting for {what}; status: {}", self.h.app.model.status);
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Painted frames until `page` shows a whole picture and nothing it was
    /// loaded without is missing.
    pub(super) fn settle(&mut self, page: &PageOf, what: &str) {
        let waited = format!("{what} to show a whole picture");
        let whole = |h: &Harness| {
            let page = page.of(h);
            let loading = match &page.level {
                Some(level) => {
                    assert_eq!(level.failed, None, "{what} did not load");
                    level.job.is_some()
                }
                None => page.object.job.is_some() || page.object.complete.is_some(),
            };
            !loading && page.shown().is_some_and(|shown| shown.complete) && page.views.settled()
        };
        self.until(&waited, whole);
        // A pane that is given another size draws at the old one for up to a
        // quarter of a second.
        for _ in 0..16 {
            self.frame();
        }
        self.until(&waited, whole);
    }

    /// Ten app frames without input keep the frame whose draw counters
    /// were reported. Blitting the retained picture needs no world draws.
    pub(super) fn assert_rests(&mut self, page: &PageOf, what: &str) {
        let last = |h: &Harness| {
            let views = &page.of(h).views;
            let pane = views.last_pane().expect("a pane");
            let drawn = Arc::clone(views.frame(pane).expect("the page has drawn"));
            let calls = views.report(pane, |report| (report.stats.passes, report.stats.draws, report.stats.bytes_uploaded))
                .expect("the renderer's counts");
            (drawn, calls)
        };
        let (drawn, calls) = last(&self.h);
        for frame in 1..=10 {
            self.frame();
            let (current, current_calls) = last(&self.h);
            assert!(Arc::ptr_eq(&drawn, &current), "{what} drew again in app frame {frame} at rest");
            assert_eq!(current_calls, calls, "{what}: draw counts changed in app frame {frame} at rest");
            assert!(page.of(&self.h).views.settled(), "{what}: whole at rest, app frame {frame}");
        }
    }
}

/// Lets `ctx` open windows beside the first, which a headless context does
/// not: each is run inside the first one's pass, and what it drew is kept for
/// [`Drawn::frame`].
fn keep_other_windows(ctx: &egui::Context) -> Rc<RefCell<Vec<OtherWindow>>> {
    ctx.set_embed_viewports(false);
    let windows: Rc<RefCell<Vec<OtherWindow>>> = Rc::default();
    let kept = Rc::clone(&windows);
    egui::Context::set_immediate_viewport_renderer(move |ctx, window| {
        let egui::ImmediateViewport { ids, mut viewport_ui_cb, .. } = window;
        let mut input = egui::RawInput {
            viewport_id: ids.this,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(ctx.input(|input| input.time)),
            ..Default::default()
        };
        let info = input.viewports.entry(ids.this).or_default();
        info.parent = Some(ids.parent);
        info.native_pixels_per_point = Some(1.0);
        let mut output = ctx.run_ui(input, |ui| {
            viewport_ui_cb(ui);
        });
        let mut textures = Vec::new();
        for (id, deltas) in output.textures_delta.set.drain() {
            textures.extend(deltas.into_iter().map(|delta| (id, delta)));
        }
        output.textures_delta.clear();
        kept.borrow_mut().push(OtherWindow { shapes: std::mem::take(&mut output.shapes), textures });
    });
    windows
}

/// The preview's snapshot: a camera right of the View menu, then its
/// scale menu. Pressed, it draws the picture on screen again at the scale's
/// size; once drawn, the image goes to the clipboard and the status bar
/// says so.
#[test]
fn the_camera_copies_the_frame_on_screen_at_its_scale() {
    use crate::app::model_preview::snapshot::{SnapshotPhase, TEST_CLIPBOARD, picture_size, snapshot_size};
    let Some(mut drawn) = Drawn::new() else { return };
    let _kit = model_preview_pane(&mut drawn.h);
    let page = drawn.only_page();
    drawn.settle(&page, "the model");
    let rect = |h: &Harness, needle: &str| {
        h.painted_rects.iter().find(|(text, _)| text.trim() == needle).map(|(_, rect)| *rect)
    };
    let view = rect(&drawn.h, "View").expect("the View menu");
    let scale = rect(&drawn.h, "1×").expect("the camera, with its scale");
    let chevron = drawn.h.ctx.data(|data| data.get_temp::<egui::Rect>(crate::app::model_preview::snapshot_chevron_id())).expect("its chevron");
    assert!(scale.left() > view.right() + 16.0, "the camera right of View: {view:?} {scale:?}");
    assert!(chevron.left() >= scale.right() && chevron.left() - scale.right() < 16.0, "one button: the chevron joined on its right");
    let picture = picture_size(&page.of(&drawn.h).views).expect("the picture on screen");

    // The camera half: the icon and its scale.
    drawn.h.click_at(scale.center());
    let [width, height] = picture;
    let said = format!("Copied the preview to the clipboard ({width} × {height})");
    drawn.until("the copy", |h| h.painted_contains(&said));
    let copied = TEST_CLIPBOARD.lock().unwrap().take().expect("written to the clipboard");
    assert_eq!([copied.width, copied.height], picture.map(|side| side as usize), "the viewport's size at 1×");
    assert_eq!(copied.rgba.len(), copied.width * copied.height * 4);
    assert!(matches!(page.of(&drawn.h).snapshot, SnapshotPhase::Idle));

    // Past a gigabyte of image, the first press asks; the second copies.
    drawn.h.app.model.prefs.viewport.snapshot_scale = 25.0;
    drawn.h.idle(4);
    let scale = rect(&drawn.h, "25×").expect("the camera at 25×");
    drawn.h.click_at(scale.center());
    drawn.h.idle(4);
    let asked = snapshot_size(picture, 25.0);
    assert!(matches!(page.of(&drawn.h).snapshot, SnapshotPhase::Confirming(size) if size == asked), "asks first");
    assert!(drawn.h.painted.iter().any(|text| text.contains("press the camera again")), "{:?}", drawn.h.painted);
    drawn.h.click_at(scale.center());
    assert!(matches!(page.of(&drawn.h).snapshot, SnapshotPhase::Drawing { .. }), "the second press copies");
    // Given up, as its menu's Cancel does: the image is not wanted.
    page.of_mut(&mut drawn.h).snapshot = SnapshotPhase::Idle;
}

/// The scale menu: a typed scale past the slider's reach is taken and
/// kept in the preferences, the size it gives shown; 0, a negative and
/// text are refused, the scale kept as it was.
#[test]
fn the_snapshot_scale_menu_takes_any_scale_above_zero() {
    use crate::app::model_preview::snapshot::{picture_size, snapshot_size};
    let Some(mut drawn) = Drawn::new() else { return };
    let _kit = model_preview_pane(&mut drawn.h);
    let page = drawn.only_page();
    drawn.settle(&page, "the model");
    let picture = picture_size(&page.of(&drawn.h).views).expect("the picture on screen");
    let mut h = drawn.h;
    let open_menu = |h: &mut Harness| {
        let chevron = h.ctx.data(|data| data.get_temp::<egui::Rect>(crate::app::model_preview::snapshot_chevron_id())).expect("the chevron");
        h.click_at(chevron.center());
        h.idle(4);
    };
    open_menu(&mut h);
    assert!(h.painted_contains("Snapshot scale"), "{:?}", h.painted);
    assert!(!page.of(&h).snapshot.busy(), "the chevron opens the menu; it copies nothing");
    let shows = |h: &Harness, size: [u32; 2]| {
        size.iter().all(|edge| h.painted.iter().any(|text| text.trim() == edge.to_string()))
    };
    assert!(shows(&h, picture), "the size at 1×: {:?}", h.painted);
    let typed = |h: &mut Harness, text: &str| {
        let label = h.painted_rects.iter().find(|(painted, _)| painted.trim() == "Scale").map(|(_, rect)| *rect).unwrap();
        h.click_at(egui::pos2(label.right() + 40.0, label.center().y));
        press_key(h, egui::Key::A, egui::Modifiers::COMMAND);
        h.frame(vec![egui::Event::Text(text.to_owned())]);
        press_key(h, egui::Key::Enter, egui::Modifiers::NONE);
        h.idle(4);
    };
    typed(&mut h, "25");
    assert_eq!(h.app.model.prefs.viewport.snapshot_scale, 25.0, "past the slider, kept");
    if !h.painted_contains("Snapshot scale") {
        open_menu(&mut h);
    }
    assert!(shows(&h, snapshot_size(picture, 25.0)), "the size at 25×: {:?}", h.painted);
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
    in_box(&mut h, 0, "2000");
    let scale = h.app.model.prefs.viewport.snapshot_scale;
    assert!((scale - 2000.0 / picture[0] as f32).abs() < 1e-4, "the width sets the scale: {scale}");
    assert!(shows(&h, snapshot_size(picture, scale)), "the height follows: {:?}", h.painted);
    in_box(&mut h, 1, "500");
    let scale = h.app.model.prefs.viewport.snapshot_scale;
    assert!((scale - 500.0 / picture[1] as f32).abs() < 1e-4, "the height sets the scale: {scale}");
    assert!(shows(&h, snapshot_size(picture, scale)), "the width follows: {:?}", h.painted);
    in_box(&mut h, 0, "12.5");
    assert!(
        (h.app.model.prefs.viewport.snapshot_scale - scale).abs() < 1e-6,
        "a fraction of a pixel refused: {} was {scale}",
        h.app.model.prefs.viewport.snapshot_scale
    );
    h.app.model.prefs.viewport.snapshot_scale = 25.0;
    h.idle(4);
    for refused in ["0", "-2", "abc"] {
        if !h.painted_contains("Snapshot scale") {
            open_menu(&mut h);
        }
        typed(&mut h, refused);
        assert_eq!(h.app.model.prefs.viewport.snapshot_scale, 25.0, "{refused:?} refused");
    }
}

/// The shading last picked from the Shading menu is kept, and a preview
/// opens on it; a preview made later of another model opens on Game
/// Shaders too, without the menu. Only a pick is kept: a preview drawing
/// Solid because its game draws no textures doesn't change it.
#[test]
fn the_preview_opens_on_the_shading_last_picked() {
    let mut h = Harness::new();
    let _kit = model_preview_pane(&mut h);
    h.idle(4);
    assert_eq!(h.app.model.prefs.viewport.shading, ModelShading::Textured, "Textured to begin with");
    // The menu's button pads its label.
    let menu = h.painted_rects.iter().find(|(text, _)| text.trim() == "Textured").map(|(_, rect)| *rect).expect("the Shading menu");
    h.click_at(menu.center());
    h.idle(4);
    h.click("Game Shaders", 0);
    h.idle(4);
    assert_eq!(h.app.model.prefs.viewport.shading, ModelShading::GameShaders, "the pick kept");

    // A preview made afresh (as for another tag) opens on it.
    let id = h.app.model.kits[0].id;
    let key = h.app.views[id].caches.model_previews.keys().next().unwrap().clone();
    let previews = &mut h.app.views[id].caches.model_previews;
    previews.remove(&key);
    previews.entry(key.clone()).or_default().active_tab = ModelTagPanelTab::ModelPreview;
    let page = PageOf { kit: id, key };
    h.idle(4);
    assert_eq!(page.of(&h).object.shading(), ModelShading::GameShaders, "opens on it");

    // A game's own fallback isn't a pick.
    page.of_mut(&mut h).object.set_shading(ModelShading::Solid);
    h.idle(4);
    assert_eq!(h.app.model.prefs.viewport.shading, ModelShading::GameShaders, "kept as picked");
}

/// Refresh Model sits in the viewport's header, left of the Shading
/// menu, not in the sidebar.
#[test]
fn refresh_model_is_in_the_viewport_header() {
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
        setup.left() - 36.0 - inset + h.app.model.prefs.viewport.setup_width + crate::app::ui_kit::dock::TAB_RAIL_WIDTH;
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
}

/// A loose render model the loader can draw again from disk.
fn refresh_model_fixture() -> crate::app::loose_fixture::LooseKit {
    use crate::app::loose_fixture::{LooseKit, definition};
    use blam_tags::math::{RealPoint2d, RealPoint3d, RealQuaternion, RealVector3d};
    use blam_tags::render_import::{RenderOptions, render_model_from_jms};
    use blam_tags::{JmsFile, JmsMaterial, JmsNode, JmsTriangle, JmsVertex};

    let diagonal = std::f32::consts::FRAC_1_SQRT_2;
    let jms = JmsFile {
        nodes: vec![JmsNode {
            name: "frame".into(),
            parent: -1,
            rotation: RealQuaternion { i: 0.0, j: 0.0, k: 0.0, w: 1.0 },
            translation: RealPoint3d::default(),
        }],
        materials: vec![JmsMaterial { name: "smoke".into(), material_name: "(1) default".into() }],
        vertices: [(0.0, 0.0, 0.0), (100.0, 0.0, 0.0), (0.0, 100.0, 100.0)]
            .into_iter()
            .map(|(x, y, z)| JmsVertex {
                position: RealPoint3d { x, y, z },
                normal: RealVector3d { i: 0.0, j: -diagonal, k: diagonal },
                tangent: None,
                binormal: None,
                node_sets: vec![(0, 1.0)],
                uvs: vec![RealPoint2d { x: x / 100.0, y: y / 100.0 }],
                color: None,
            })
            .collect(),
        triangles: vec![JmsTriangle { material: 0, v: [0, 1, 2], region: 0 }],
        ..Default::default()
    };
    let kit = LooseKit::new("refresh_model", "halo3_mcc");
    let options = RenderOptions { prt_samples: None, ..Default::default() };
    let (tag, _) = render_model_from_jms(&jms, &definition(kit.game, "render_model"), &options)
        .expect("a triangle is a valid render model");
    kit.write_tag("objects\\smoke.render_model", &tag);
    kit
}

/// Refresh Model loads a model again that is loaded as it was asked for.
#[test]
fn refresh_model_loads_the_model_again() {
    let Some(mut drawn) = Drawn::new() else { return };
    let kit = refresh_model_fixture();
    kit.install(&mut drawn.h.app);
    let key = kit.open(&mut drawn.h.app, "objects\\smoke.render_model");
    show_object_page(&mut drawn.h, &key, ModelPreviewState::default());
    let page = drawn.only_page();
    drawn.settle(&page, "the model");
    let initial = page.load(&drawn.h);
    let refresh = drawn.h.painted_rects.iter().find(|(text, _)| text.trim() == "Refresh Model").map(|(_, rect)| rect.center());
    let refresh = refresh.unwrap_or_else(|| panic!("no Refresh Model: {:?}", drawn.h.painted));
    // Looked at after every frame: a small model is loaded again in a few.
    let mut asked = false;
    for events in [
        vec![pointer_at(refresh - egui::vec2(4.0, 0.0))],
        vec![pointer_at(refresh)],
        vec![primary(refresh, true)],
        vec![primary(refresh, false)],
        Vec::new(),
    ] {
        drawn.h.frame(events);
        asked |= page.of(&drawn.h).object.job.is_some();
    }
    assert!(asked, "Refresh Model left the same load in place");
    drawn.until("the refreshed model", |h| page.load(h).is_some_and(|load| Some(load) != initial));
    drawn.settle(&page, "the refreshed model");
}

/// Switching Game Shaders loads the model again, and nothing on the page
/// waits for it: the header keeps its buttons rather than the bare title,
/// the sidebar keeps its cards and the viewport the old model, every frame
/// until the load lands.
#[test]
fn a_game_shaders_switch_keeps_the_page_while_the_model_reloads() {
    let Some(mut drawn) = Drawn::new() else { return };
    let _kit = model_preview_pane(&mut drawn.h);
    let page = drawn.only_page();
    drawn.settle(&page, "the model");
    let before = page.load(&drawn.h);
    let painted = |h: &Harness, needle: &str| h.painted.iter().any(|text| text.trim() == needle);
    assert!(painted(&drawn.h, "Refresh Model") && painted(&drawn.h, "Permutations"));
    page.of_mut(&mut drawn.h).object.set_shading(ModelShading::GameShaders);
    let started = Instant::now();
    let mut asked = false;
    loop {
        drawn.frame();
        let loading = page.of(&drawn.h).object.job.is_some();
        if asked && !loading {
            break;
        }
        asked |= loading;
        assert!(painted(&drawn.h, "Refresh Model"), "the header lost its buttons: {:?}", drawn.h.painted);
        assert!(painted(&drawn.h, "Permutations"), "the sidebar lost its cards: {:?}", drawn.h.painted);
        assert_eq!(page.load(&drawn.h), before, "the old model stays until the new one is there");
        assert!(started.elapsed() < WORKER_WAIT, "asked for another load: {asked}, which never landed");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A loaded model's viewport draws it, and once its picture is whole draws
/// nothing until something changes. The control, the same page with no
/// renderer installed, adds no paint callback, so the callback is the
/// view's. Skipped with no wgpu adapter.
#[test]
fn a_loaded_models_viewport_draws_and_then_rests() {
    let mut bare = Harness::recording();
    let _bare_kit = model_preview_pane(&mut bare);
    bare.frame(Vec::new());
    assert!(bare.paint_callback_rects().is_empty(), "control: no renderer installed, no view painted");

    let Some(mut drawn) = Drawn::new() else { return };
    let _kit = model_preview_pane(&mut drawn.h);
    let page = drawn.only_page();
    let object = ModelPreviewState::loaded_with_shaders_for_test(&page.key, &[(b"rmsh", "shaders\\smoke")]);
    show_object_page(&mut drawn.h, &page.key, object);
    drawn.settle(&page, "the model");
    assert_eq!(drawn.h.paint_callback_rects().len(), 1, "one callback for the viewport");
    drawn.assert_rests(&page, "the model");
}

/// A preview's tab moved to another place of the layout, to a window of its
/// own and back goes on as the view it was: what its camera led to stays, and
/// nothing is loaded again.
#[test]
fn a_moved_tab_keeps_its_view() {
    let Some(mut drawn) = Drawn::new() else { return };
    let kit = crate::app::loose_fixture::LooseKit::new("moved_preview", "halo3_mcc");
    kit.write_mcc("objects\\smoke", "render_model", |_| {});
    kit.write_mcc("objects\\other", "biped", |_| {});
    kit.install(&mut drawn.h.app);
    drawn.h.frame(Vec::new());
    kit.open(&mut drawn.h.app, "objects\\other.biped");
    let key = kit.open(&mut drawn.h.app, "objects\\smoke.render_model");
    show_object_page(&mut drawn.h, &key, ModelPreviewState::loaded_empty_for_test(&key));
    let active = drawn.h.app.model.active;
    let page = PageOf { kit: drawn.h.app.model.kits[active].id, key };
    drawn.settle(&page, "the model");
    let load = page.load(&drawn.h);
    let view = page.of(&drawn.h).views.last_pane().expect("a view");
    let place = |h: &Harness| h.app.views[page.kit].tag_trees.tile_for_key(&page.key).expect("the tab is open");
    let mut stands = place(&drawn.h);
    let mut moved = |drawn: &mut Drawn, to: &str| {
        let now = place(&drawn.h);
        assert_ne!(now, stands, "moved {to}");
        stands = now;
        // Which view a pane is shows once the frame of the move is over.
        for _ in 0..3 {
            drawn.frame();
        }
        drawn.settle(&page, to);
        assert_eq!(page.of(&drawn.h).views.last_pane(), Some(view), "the same view {to}");
        assert_eq!(page.load(&drawn.h), load, "not loaded again {to}");
        drawn.assert_rests(&page, to);
    };

    drawn.h.app.kit_and_view(active).close_tag_pane(&page.key);
    drawn.h.app.kit_and_view(active).open_tag_pane_beside(&page.key);
    moved(&mut drawn, "in a split beside the other tab");
    let first = drawn.h.app.windows.active_id();
    drawn.h.app.move_tab_to_window(page.kit, &page.key, None);
    moved(&mut drawn, "in a second window");
    drawn.h.app.move_tab_to_window(page.kit, &page.key, Some(first));
    moved(&mut drawn, "back in the first window");
}

/// A level in a second window, opened long after the first window drew its
/// own preview: both get whole pictures and keep them. Neither window's
/// frames count for what the renderer keeps of the other's view.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_level_in_a_second_window_and_a_model_in_the_first_both_rest() {
    let root = crate::core::test_kits::kit_tags(GameId::Halo3);
    let scenario = root.join("levels/multi/guardian/guardian.scenario");
    if !scenario.exists() {
        return crate::core::test_kits::skip_missing_kit_file(GameId::Halo3.as_str(), &scenario);
    }
    let Some(mut drawn) = Drawn::new() else { return };
    let _kit = model_preview_pane(&mut drawn.h);
    let model = drawn.only_page();
    drawn.settle(&model, "the model");
    drawn.h.idle(130);

    drawn.h.app.add_kit();
    let entries = install_kit_subtree(&mut drawn.h, &root, GameId::Halo3, "levels/multi/guardian");
    let key = entries.iter().find(|entry| entry.display_path.ends_with("guardian.scenario")).expect("the level").key.clone();
    let level = PageOf { kit: drawn.h.app.model.active_kit_id(), key };
    drawn.h.app.select_entry(level.key.clone(), &drawn.h.ctx.clone());
    drawn.until("the scenario to open", |h| h.app.model.kits[h.app.model.active].parsed_tags.contains_key(&level.key));
    let tab = drawn.h.app.views[level.kit].caches.model_previews.entry(level.key.clone()).or_default();
    tab.active_tab = ModelTagPanelTab::ModelPreview;
    // Guardian's lifts and man cannons loop their effects (the scenario's
    // effect scenery), so with its clock running the level never holds still
    // and never rests: the page shows it, then the clock is held.
    drawn.until("the level alone in front to show", |h| {
        let page = level.of(h);
        page.level.as_ref().is_some_and(|tab| {
            assert_eq!(tab.failed, None, "the level did not load");
            tab.job.is_none()
        }) && page.shown().is_some()
    });
    // Hold the clock after the load has selected the game's timing rules.
    level.of_mut(&mut drawn.h).clock.set_paused(true);
    drawn.frame();
    drawn.settle(&level, "the paused level");
    drawn.assert_rests(&level, "the paused level");

    let view = level.of(&drawn.h).views.last_pane();
    let first = drawn.h.app.windows.active_id();
    let second = drawn.h.app.windows.open_child();
    drawn.h.app.move_kit_to_window(level.kit, first, second);
    for _ in 0..3 {
        drawn.frame();
    }
    drawn.settle(&level, "the level in the second window");
    drawn.settle(&model, "the model in the first window");
    assert_eq!(level.of(&drawn.h).views.last_pane(), view, "the level's view went along");
    drawn.assert_rests(&level, "the level in the second window");
    drawn.assert_rests(&model, "the model in the first window");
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
    assert_eq!(h.app.model.prefs.viewport.setup_width, DEFAULT_MODEL_SETUP_WIDTH);
    // Inside the sidebar's header: nothing changes.
    let title = setup_title(&h);
    h.drag(title.center(), egui::vec2(-100.0, 0.0));
    assert_eq!(h.app.model.prefs.viewport.setup_width, DEFAULT_MODEL_SETUP_WIDTH);
    // The gap left of the sidebar (the title sits past 8 points of header
    // padding, 8 of the panel's, the border and the 34-point tab strip; then the
    // 8-point gap): wider by what it moved.
    let edge = egui::pos2(title.left() - 47.0, title.center().y + 100.0);
    h.drag(edge, egui::vec2(-100.0, 0.0));
    let widened = h.app.model.prefs.viewport.setup_width;
    assert!((widened - (DEFAULT_MODEL_SETUP_WIDTH + 100.0)).abs() < 1.0, "{widened}");
    assert!((setup_title(&h).left() - (title.left() - 100.0)).abs() < 1.0);
    // A little past its least: no narrower than that.
    let edge = egui::pos2(setup_title(&h).left() - 47.0, edge.y);
    let past = h.app.model.prefs.viewport.setup_width - MIN_MODEL_SETUP_WIDTH + 20.0;
    h.drag(edge, egui::vec2(past, 0.0));
    assert_eq!(h.app.model.prefs.viewport.setup_width, MIN_MODEL_SETUP_WIDTH);
    // Far to the right, to almost nothing: it folds, and opens at its least.
    let edge = egui::pos2(setup_title(&h).left() - 47.0, edge.y);
    h.drag(edge, egui::vec2(2_000.0, 0.0));
    h.idle(30);
    assert!(!h.painted.iter().any(|text| text == "Permutations"), "folded: {:?}", h.painted);
    h.click_rail("Show the sidebar");
    h.idle(30);
    assert_eq!(h.app.model.prefs.viewport.setup_width, MIN_MODEL_SETUP_WIDTH);
    // Far to the left: the viewport keeps its least width.
    let edge = egui::pos2(setup_title(&h).left() - 47.0, edge.y);
    h.drag(edge, egui::vec2(-3_000.0, 0.0));
    let widest = h.app.model.prefs.viewport.setup_width;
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

#[cfg(any(target_os = "macos", windows))]
const RENDER_METHOD: u32 = u32::from_be_bytes(*b"rmsh");

/// The kit named by the environment variable `var`, with the kit's own
/// separators, as a folder load names its tags.
#[cfg(any(target_os = "macos", windows))]
fn kit_from(var: &str) -> Option<std::path::PathBuf> {
    let Ok(root) = std::env::var(var) else {
        eprintln!("skipping: {var} is not set");
        return None;
    };
    Some(std::path::PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR)))
}

/// Halo 3's butterfly on its Model Preview tab, loaded and drawn by the
/// game's shaders, and the tags beside it. With `BLAM_TEST_H3EK` naming the
/// kit's tags.
#[cfg(any(target_os = "macos", windows))]
fn butterfly() -> Option<(Drawn, Vec<TagEntry>, PageOf)> {
    let root = kit_from("BLAM_TEST_H3EK")?;
    let mut drawn = Drawn::new()?;
    drawn.h.frame(Vec::new());
    drawn.h.app.model.prefs.viewport.shading = ModelShading::GameShaders;
    let entries = install_kit_subtree(&mut drawn.h, &root, GameId::Halo3, "objects/characters/ambient_life");
    let key = open_model_page(&mut drawn.h, &entries, "butterfly_b/butterfly_b.render_model");
    let page = PageOf { kit: drawn.h.app.model.active_kit_id(), key };
    Some((drawn, entries, page))
}

/// The first tag of `group` that `page` was made from, and the version it
/// was read at.
#[cfg(any(target_os = "macos", windows))]
fn read_of(h: &Harness, page: &PageOf, group: u32) -> Option<(TagKey, TagVersion)> {
    let reads = page.of(h).reads()?;
    let mut read = reads.iter().filter(|(tag, version)| tag.group == group && !matches!(version, TagVersion::Missing));
    read.next().map(|(tag, version)| (tag.clone(), version.clone()))
}

/// Whether `page` shows `tag` as `version` has it, and waits for no load.
#[cfg(any(target_os = "macos", windows))]
fn shows_version(h: &Harness, page: &PageOf, tag: &TagKey, version: &TagVersion) -> bool {
    let page = page.of(h);
    page.object.job.is_none() && page.reads().and_then(|reads| reads.get(tag)).is_some_and(|read| read.same(version))
}

/// Changes nothing in the open tag `key` of the active kit, as an edit of its
/// own, and returns the version it then has.
#[cfg(any(target_os = "macos", windows))]
fn edit_in_memory(h: &mut Harness, key: &str) -> TagVersion {
    let active = h.app.model.active;
    let document = h.app.model.kits[active].parsed_tags.get_mut(key).expect("the tag is open");
    let committed = document.test_edit(|_| {});
    let version = document.version();
    h.app.commit_documents(active, vec![(key.to_owned(), committed)]);
    version
}

/// A real model's preview notes every tag its jobs read, its shaders and
/// bitmaps among them: what a save or the folder watch checks to load it
/// again. Reads the kit only.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn model_preview_reads_note_a_real_models_shaders_and_bitmaps() {
    let Some((drawn, _, page)) = butterfly() else { return };
    for group in [b"mode", b"rmsh", b"bitm"] {
        let name = String::from_utf8_lossy(group);
        let read = read_of(&drawn.h, &page, u32::from_be_bytes(*group));
        assert!(matches!(read, Some((_, TagVersion::File(_)))), "no {name} noted: {read:?}");
    }
}

/// With View > Show Unsaved Edits on, a real preview draws its shader's
/// unsaved edits: an edit made in memory reads the shader from the document;
/// closing the shader without saving reads it from the file again. Nothing is
/// written to the kit.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_real_preview_draws_and_drops_a_shaders_unsaved_edits() {
    let Some((mut drawn, entries, page)) = butterfly() else { return };
    drawn.h.app.model.prefs.viewport.unsaved_edits = true;
    let (tag, file) = read_of(&drawn.h, &page, RENDER_METHOD).expect("its shader was read");
    let active = drawn.h.app.model.active;
    let tags = drawn.h.app.model.kits[active].source.as_ref().expect("the kit").tags.clone();
    let shader = entries
        .iter()
        .find(|entry| crate::core::source::store::tag_key(&tags, entry) == tag)
        .expect("the shader is in the kit")
        .key
        .clone();
    // Beside the preview, as when tuning a shader while watching it.
    drawn.h.app.kit_and_view(active).open_tag_pane_beside(&shader);
    drawn.h.app.load_tag_in(active, shader.clone(), &drawn.h.ctx.clone(), false);
    frames_until(&mut drawn.h, "the shader to open", |h| h.app.model.kits[active].parsed_tags.contains_key(&shader));

    let edited = edit_in_memory(&mut drawn.h, &shader);
    drawn.until("the preview to draw the edits", |h| shows_version(h, &page, &tag, &edited));

    // Closed without saving.
    drawn.h.app.kit_and_view(active).drop_document(&shader);
    drawn.until("the preview to draw the file again", |h| shows_version(h, &page, &tag, &file));
}

/// A tag edited while its preview loads is not lost, whichever of the two
/// contents the load has read: the page ends up made from the edited one.
/// Nothing is written to the kit.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_tag_edited_while_its_preview_loads_is_loaded_again() {
    let Some((mut drawn, entries, page)) = butterfly() else { return };
    let active = drawn.h.app.model.active;
    let tags = drawn.h.app.model.kits[active].source.as_ref().expect("the kit").tags.clone();
    let entry = entries.iter().find(|entry| entry.key == page.key).expect("the model's entry");
    let tag = crate::core::source::store::tag_key(&tags, entry);
    page.of_mut(&mut drawn.h).object.set_shading(ModelShading::Textured);
    drawn.until("another load to start", |h| page.of(h).object.job.is_some());
    let edited = edit_in_memory(&mut drawn.h, &page.key);
    drawn.until("the preview to be made from the edited tag", |h| shows_version(h, &page, &tag, &edited));
    drawn.settle(&page, "the edited model");
    assert_eq!(page.of(&drawn.h).object.shading(), ModelShading::Textured, "with the choice the load was for");
}

/// Refresh Bitmap reads the tag from disk again: a bitmap reimported
/// outside Baboon shows its new image without closing the tab. It is
/// greyed out while the tag has unsaved edits, which a reload would
/// drop. With `BLAM_TEST_H2EK` naming the kit's tags.
///
/// The kit is loose, so its folder watch would read the changed file on
/// its own (`documents::disk_changes`, "Reloaded …: changed on disk") and
/// race the button. The watch is stopped first, as when the OS refused
/// one: then only Refresh Bitmap reads the disk.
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
                (data.width, data.height, data.rgba())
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
    // No folder watch: once it has started (and taken its first look at
    // the unchanged files), it is dropped.
    let active = h.app.model.active;
    frames_until(&mut h, "the folder watch to start", |h| h.app.model.kits[active].disk.folder.is_some());
    h.app.model.kits[active].disk.folder = None;
    h.idle(5);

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
    h.app.model.kits[h.app.model.active].parsed_tags.get_mut(&key).unwrap().test_touch();
    h.idle(3);
    assert_eq!(
        h.app.views[id].caches.bitmap_previews[&key].refresh,
        Some(false),
        "greyed out with unsaved edits",
    );
}

/// Halo 2's brute biped, Game Shaders on and a clip playing, switched to
/// its lowest level of detail: only the viewport changes. The sidebar's
/// cards and the player stay as they were, frame by frame, until the model
/// with its materials, weapons and clip is there. With `BLAM_TEST_H2EK`
/// naming the kit's tags.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_level_of_detail_switch_keeps_the_page_steady() {
    let Some(root) = kit_from("BLAM_TEST_H2EK") else { return };
    let Some(mut drawn) = Drawn::new() else { return };
    // Tall enough for every card it watches, the Materials card's header
    // among them.
    drawn.h.screen = egui::vec2(SCREEN.x, SCREEN.y + 200.0);
    drawn.h.frame(Vec::new());
    drawn.h.app.model.prefs.viewport.shading = ModelShading::GameShaders;
    // Kits lay the brute out either way.
    let folder = ["objects/characters/brute", "objects/characters/covenant/brute"]
        .into_iter()
        .find(|folder| folder.split('/').fold(root.clone(), |path, name| path.join(name)).is_dir())
        .expect("the kit's brute");
    let entries = install_kit_subtree(&mut drawn.h, &root, GameId::Halo2, folder);
    let key = open_model_page(&mut drawn.h, &entries, &format!("{folder}/brute.biped"));
    let page = PageOf { kit: drawn.h.app.model.active_kit_id(), key };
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
    let clips = page.of(&drawn.h).object.loaded_object().expect("the brute is loaded").entries.clone();
    let clip = clips.iter().position(|clip| clip.name.contains("rifle:idle"));
    assert!(clip.is_some(), "the brute has an idle with a rifle");
    page.of_mut(&mut drawn.h).object.animation.pick(clip);
    drawn.h.pick_setup_tab("behavior");
    // Settled: Game Shaders' cards drawn and the clip playing.
    drawn.until("the cards and the clip", |h| {
        let now = shown(h);
        let object = &page.of(h).object;
        now.contains(&"Object Functions") && now.contains(&"combat:rifle:idle") && object.animation.clip.is_some()
    });
    drawn.settle(&page, "the brute");
    let before = shown(&drawn.h);
    assert!(!before.contains(&"physics"), "the physics overlay is no region: {before:?}");
    let load = page.load(&drawn.h);
    page.of_mut(&mut drawn.h).object.detail_level = Some(0);
    let started = Instant::now();
    let mut frame = 0;
    loop {
        drawn.frame();
        assert_eq!(shown(&drawn.h), before, "frame {frame} of the switch");
        let now = page.load(&drawn.h);
        assert!(now.is_some(), "frame {frame} of the switch: the old model stays until the new one is there");
        let object = &page.of(&drawn.h).object;
        if now != load && object.job.is_none() && object.animation.clip.is_some() {
            break;
        }
        assert!(started.elapsed() < WORKER_WAIT, "the switch never settled");
        frame += 1;
        std::thread::sleep(Duration::from_millis(5));
    }
    drawn.settle(&page, "the brute at its lowest level of detail");
    assert_eq!(shown(&drawn.h), before, "after the switch");
    assert_eq!(page.of(&drawn.h).object.detail_level, Some(0));
}

/// The tag a scenario's Properties card reads its fields from is held by the
/// scenario's page: neither the Materials nor the Details card lets go of it.
/// Let go of, it was read again every frame, and every frame drawn twice.
#[test]
fn a_tag_a_scenario_holds_stays_open() {
    use crate::app::tests::smoke::bases::{loose_kit, loose_path, smoke_scenario_key};
    let mut h = Harness::new();
    loose_kit(&mut h);
    let page = smoke_scenario_key(&h);
    let held = crate::core::tag_key::file_entry_key(&loose_path(&h, "objects\\weapons\\rifle\\rifle.scenery"));
    let active = h.app.model.active;
    let kit = h.app.model.kits[active].id;
    h.app.kit_and_view(active).open_tag_pane(&page);
    let ctx = h.ctx.clone();
    assert!(h.app.load_tag_in(active, page.clone(), &ctx, false), "the scenario is in the kit");
    h.app.views[kit].caches.model_previews.entry(page.clone()).or_default().active_tab = ModelTagPanelTab::ModelPreview;
    frames_until(&mut h, "the scenario", |h| h.app.model.kits[active].parsed_tags.contains_key(&page));
    h.app.model.kits[active].hold_document(&held, &page);
    assert!(h.app.load_tag_in(active, held.clone(), &ctx, false), "the scenery is in the kit");
    frames_until(&mut h, "the held tag", |h| h.app.model.kits[active].parsed_tags.contains_key(&held));
    let read = h.app.model.kits[active].parsed_tags[&held].id;
    for frame in 0..10 {
        h.idle(1);
        let kit = &h.app.model.kits[active];
        assert_eq!(kit.parsed_tags.get(&held).map(|document| document.id), Some(read), "frame {frame}: the same document");
        assert!(kit.held_documents.get(&held).is_some_and(|holders| holders.contains(&page)), "frame {frame}: held");
    }
}

/// A frame egui draws twice has its input in the first pass alone, the one
/// whose widgets are hidden: the level's view takes it there.
#[test]
fn a_frame_drawn_twice_still_turns_the_levels_camera() {
    use crate::app::tests::smoke::bases::{level_tab, open_level_view, scenario_panel_kit};
    if wgpu_render_state().is_none() {
        eprintln!("skipping: no graphics device");
        return;
    }
    let mut h = Harness::recording();
    scenario_panel_kit(&mut h);
    let key = open_level_view(&mut h);
    h.idle(4);
    let view = h.paint_callback_rects()[0];
    h.ctx.on_begin_pass("draw every frame twice", Arc::new(|ui: &mut egui::Ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("test");
        }
    }));
    let yaw = |h: &mut Harness| match level_tab(h, &key).and_then(|level| level.camera.as_ref()) {
        Some(crate::app::model_preview::next::camera::ViewCamera::Fly(camera)) => camera.yaw,
        other => panic!("a level's camera flies: {other:?}"),
    };
    let passes = h.ctx.cumulative_pass_nr();
    h.idle(2);
    assert_eq!(h.ctx.cumulative_pass_nr() - passes, 4, "each frame is drawn twice");
    let before = yaw(&mut h);
    h.drag(view.center(), egui::vec2(120.0, 0.0));
    assert!((yaw(&mut h) - before).abs() > 0.01, "the drag turned the camera from {before}");
}

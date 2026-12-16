//! The level view's Layers & render card: a checkbox per layer the level has. Which layers draw, and how a
//! hidden one leaves the frame, is blam-render's (`blam_render::render::render_layer_filter`).

use eframe::egui;

use blam_render::render::render_layer_filter::{AvailableLayers, Layer, LevelLayers};
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::button_icons::icon_text_button;
use blam_sim::camera::flying_camera::FlyingCamera;
use blam_render::render::render_debug_structure::DebugColour;  // MERGE: partially used: VisibleLevel,DebugColour
use blam_render::render::render_visibility::VisibleLevel;
use blam_render::render::render_visibility::visible_level;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::app::ui_kit::style::subtle_dark;

/// How many layers of the level `layers` hides, of those it has.
pub fn hidden_count(layers: LevelLayers, available: AvailableLayers) -> usize {
    Layer::ALL.iter().filter(|&&l| available.has(l) && !layers.shown(l)).count()
}

/// The Layers & render card's body (the object preview's View menu
/// pattern, laid out in the card): a checkbox per layer the level has,
/// grouped, VISR where the level has it, and Show every layer.
pub fn draw_layers_body(ui: &mut egui::Ui, layers: &mut LevelLayers, available: AvailableLayers) {
    let mut first = true;
    for (group, members) in Layer::GROUPS {
        if !members.iter().any(|&l| available.has(l)) && !(group == "Camera" && available.visr) {
            continue;
        }
        if !first {
            ui.add_space(4.0);
        }
        first = false;
        ui.label(egui::RichText::new(group).color(subtle_dark()).small());
        ui.horizontal_wrapped(|ui| {
            for &layer in members.iter().filter(|&&l| available.has(l)) {
                let mut shown = layers.shown(layer);
                ui.baboon_checkbox(&mut shown, layer.label()).on_hover_text(layer.hint());
                layers.set(layer, shown);
            }
            if group == "Camera" && available.visr {
                ui.baboon_checkbox(&mut layers.visr, "VISR").on_hover_text("ODST's vision mode overlay (the game starts without it).");
            }
        });
    }
    // Counted after the checkboxes, so the frame that hides a layer offers
    // the way back.
    if hidden_count(*layers, available) > 0 {
        ui.add_space(4.0);
        if icon_text_button(ui, ButtonIcon::View, "Show every layer", true).clicked() {
            *layers = LevelLayers { visr: layers.visr, ..LevelLayers::ALL_ON };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_layer_filter::fixtures::{every_instance, filter, scene};

    /// The Layers & render card's body, headless: a click on a layer's
    /// checkbox hides exactly that layer, a layer the level lacks has no
    /// checkbox, and Show every layer brings it back.
    #[test]
    fn the_card_body_toggles_only_the_clicked_layer() {
        let ctx = egui::Context::default();
        let available = AvailableLayers { mask: Layer::Sky.bit() | Layer::Objects.bit() | Layer::Fog.bit(), visr: false };
        let mut layers = LevelLayers::ALL_ON;
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>, layers: &mut LevelLayers| {
            time += 1.0 / 60.0;
            crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0))),
                    time: Some(time),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| draw_layers_body(ui, layers, available));
                },
            )
        };
        let output = frame(Vec::new(), &mut layers);
        let texts: Vec<String> = crate::app::painted_texts(&output).into_iter().map(|(text, _)| text).collect();
        assert!(texts.iter().any(|t| t == Layer::Objects.label()));
        // Control: Structure is not in the level, so it has no checkbox.
        assert!(!texts.iter().any(|t| t == Layer::Structure.label()), "{texts:?}");
        assert!(!texts.iter().any(|t| t == "Show every layer"), "nothing hidden yet");
        let objects = crate::app::text_rect(&output, Layer::Objects.label()).expect("the Objects checkbox");
        let at = objects.center();
        frame(vec![egui::Event::PointerMoved(at)], &mut layers);
        frame(
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            &mut layers,
        );
        let output = frame(
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
            &mut layers,
        );
        assert_eq!(layers, LevelLayers::ALL_ON.without(Layer::Objects), "only Objects went off");
        assert_eq!(hidden_count(layers, available), 1);
        // The filter the view runs reads the same value: unchanged path.
        let scene = scene();
        let mut visible = every_instance(&scene);
        filter(layers).filter_visible(&scene, &mut visible);
        let mut expected = every_instance(&scene);
        filter(LevelLayers::ALL_ON.without(Layer::Objects)).filter_visible(&scene, &mut expected);
        assert_eq!(visible.instances, expected.instances);
        assert!(visible.instances.len() < every_instance(&scene).instances.len(), "the objects left the set");
        let show_all = crate::app::text_rect(&output, "Show every layer").expect("offered once a layer is hidden").center();
        frame(vec![egui::Event::PointerMoved(show_all)], &mut layers);
        frame(
            vec![egui::Event::PointerButton { pos: show_all, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            &mut layers,
        );
        frame(
            vec![egui::Event::PointerButton { pos: show_all, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
            &mut layers,
        );
        assert_eq!(layers, LevelLayers::ALL_ON);
    }
}


/// Riverworld through the app's path (`visible_level_layered`,
/// `layered_frame`, the executor): hiding the sky changes the sky's pixels
/// and leaves no sky instance drawn; hiding the objects leaves no object
/// instance in the visible set or any stage's own set and changes the
/// picture, every other layer's count unchanged. The control: every layer
/// shown, drawn twice, agrees with itself.
#[cfg(test)]
mod kit {
    use blam_render::render::render_layer_filter::*;
    use blam_render::render::render_debug_structure::DebugColour;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render_visibility::{VisibleLevel, VisibleSet};
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_sim::visibility::visibility_collection::CameraClusterState;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render::LevelMoment;
    use blam_render::render::render::advance_level;
    use blam_render::render::render::scene_at;
    use blam_render::main::main_game::LevelRequest;
    use blam_render::main::main_game::LoadedLevel;
    use blam_render::main::main_game::load_level;
    use blam_render::render::render::run_frame;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [480, 270];
    const SCENARIO: &str = "levels\\multi\\riverworld\\riverworld";

    /// `loaded` from `camera` with `layers` (every cluster, the still at
    /// time 0): the picture, the visible set and the frame.
    fn shoot(loaded: &LoadedLevel, gpu: &Gpu, caches: &mut ResourceCaches, camera: &FlyingCamera, layers: LevelLayers) -> (Vec<[u8; 4]>, VisibleLevel, FrameDesc) {
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, camera, SIZE, true, &mut walk, layers);
        advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(0.0));
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        // The picture is a frame drawn after a whole frame: a frame with
        // draws still waiting on their pipelines leaves state the next one
        // reads (1-LSB sky pixels, through the bloom), so after the first
        // whole frame one more is drawn, the steady state the live view
        // reaches on its own. Without it the first shot of a fresh cache
        // differed from the next by up to 9 px.
        let mut last = Vec::new();
        let mut waited = false;
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &scene, &visible.visible, caches, &view, encoder, &targets));
            last = shot.ldr;
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                if waited {
                    last = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &scene, &visible.visible, caches, &view, encoder, &targets)).ldr;
                }
                break;
            }
            waited = true;
            caches.pipelines.wait_idle();
        }
        (last.as_chunks::<4>().0.to_vec(), visible, frame)
    }

    /// The visible instances per layer.
    fn counts(loaded: &LoadedLevel, visible: &VisibleSet) -> Vec<(Layer, usize)> {
        let scene = &loaded.scene.scene;
        Layer::ALL
            .into_iter()
            .map(|layer| (layer, visible.instances.iter().filter(|&&(i, _)| classify(scene.instances[i as usize].tags, scene.instances[i as usize].pick, false) == Some(layer)).count()))
            .collect()
    }

    fn differing(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
        a.iter().zip(b).filter(|(x, y)| x != y).count()
    }

    /// Pixels where some channel differs by more than 1.
    fn differing_beyond_one(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
        a.iter().zip(b).filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 1)).count()
    }

    #[test]
    fn riverworld_sky_and_objects_toggle_off() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("riverworld_sky_and_objects_toggle_off") else { return };
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: SCENARIO.to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
        let available = available_layers(&loaded.scene);
        let offered: Vec<&str> = Layer::ALL.into_iter().filter(|&l| available.has(l)).map(Layer::key).collect();
        println!("riverworld offers {offered:?} (VISR {})", available.visr);
        assert!(available.has(Layer::Sky) && available.has(Layer::Objects) && available.has(Layer::Fog) && available.has(Layer::Post));
        assert!(!available.has(Layer::Mirrors) && !available.has(Layer::Imposters) && !available.visr, "no Halo CE, Reach or ODST layer");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let start = loaded.start_camera();

        // The sky: looking up from the spawn.
        let mut best_sky = 0;
        for pitch in [0.5, 0.25, 0.0] {
            let camera = FlyingCamera { pitch, ..start };
            let (on, on_visible, _) = shoot(&loaded, gpu, &mut caches, &camera, LevelLayers::ALL_ON);
            let (again, _, _) = shoot(&loaded, gpu, &mut caches, &camera, LevelLayers::ALL_ON);
            let (off, off_visible, off_frame) = shoot(&loaded, gpu, &mut caches, &camera, LevelLayers::ALL_ON.without(Layer::Sky));
            // An intermittent 1-LSB difference between identical command
            // streams (cause unknown: timing or the GPU, F15-STRIP) is not
            // counted; anything larger is.
            let control = differing_beyond_one(&on, &again);
            let changed = differing(&on, &off);
            let sky = |visible: &VisibleSet| counts(&loaded, visible).into_iter().find(|(l, _)| *l == Layer::Sky).map_or(0, |(_, n)| n);
            println!("  pitch {pitch}: sky instances {} shown, {} hidden; {changed} px change without the sky; the same frame twice {control} px", sky(&on_visible.visible), sky(&off_visible.visible));
            assert!(control <= 4, "every layer shown, drawn twice, must agree ({control} px)");
            assert_eq!(sky(&off_visible.visible), 0, "no sky instance drawn with the sky hidden");
            for stage in &off_frame.stages {
                if let Some(own) = stage.view.as_ref().and_then(|v| v.visible.as_ref()) {
                    assert_eq!(sky(own), 0, "stage {:?} draws no sky instance with the sky hidden", stage.name);
                }
            }
            if sky(&on_visible.visible) > 0 {
                best_sky = best_sky.max(changed);
            }
        }
        assert!(best_sky >= 1000, "hiding riverworld's sky must change its pixels (best {best_sky} px)");

        // The objects: the spawn's own view, every cluster.
        let (on, on_visible, _) = shoot(&loaded, gpu, &mut caches, &start, LevelLayers::ALL_ON);
        let (off, off_visible, off_frame) = shoot(&loaded, gpu, &mut caches, &start, LevelLayers::ALL_ON.without(Layer::Objects));
        let (on_counts, off_counts) = (counts(&loaded, &on_visible.visible), counts(&loaded, &off_visible.visible));
        println!("  objects: shown {on_counts:?}");
        println!("  objects: hidden {off_counts:?}");
        let objects = |c: &[(Layer, usize)]| c.iter().find(|(l, _)| *l == Layer::Objects).map_or(0, |(_, n)| *n);
        assert!(objects(&on_counts) > 0, "riverworld's spawn sees objects with every cluster drawn");
        assert_eq!(objects(&off_counts), 0, "no object instance drawn with the objects hidden");
        for ((layer, a), (_, b)) in on_counts.iter().zip(&off_counts) {
            // The objects' caster mirrors go with them.
            if !matches!(layer, Layer::Objects | Layer::Shadows) {
                assert_eq!(a, b, "{layer:?}: hiding the objects leaves the other layers");
            }
        }
        let scene = &loaded.scene.scene;
        for stage in &off_frame.stages {
            if let Some(own) = stage.view.as_ref().and_then(|v| v.visible.as_ref()) {
                let left = own.instances.iter().filter(|&&(i, _)| {
                    let instance = &scene.instances[i as usize];
                    classify(instance.tags, instance.pick, false) == Some(Layer::Objects)
                        || (instance.tags.intersects(COPY_TAGS) && source_layer(scene, instance.pick) == Some(Layer::Objects))
                });
                assert_eq!(left.count(), 0, "stage {:?} draws no object (or object mirror) with the objects hidden", stage.name);
            }
        }
        let changed = differing(&on, &off);
        println!("  objects: {changed} px change without them");
        assert!(changed >= 50, "hiding riverworld's objects must change the picture ({changed} px)");
    }
}

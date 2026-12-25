//! Kit tests of what a Halo 4 level's objects and started effects light at
//! rest, which read through the viewer's kit harness. The rules are
//! blam-sim's (`objects::object_lights_halo4::{h4_attached_lights,
//! h4_effect_cheap_lights, h4_effect_marker_lights}`).

#[cfg(test)]
mod tests {
    use blam_sim::devices::devices::{DeviceAnimation, DeviceFunctions};
    use blam_sim::objects::object_functions::live::{LiveObject, NamedFunctions, Shown};
    use blam_sim::objects::object_lights_halo4::{H4LitLight, h4_attached_lights, h4_effect_cheap_lights, h4_effect_marker_lights, light_shown, read_h4_lights};
    use crate::app::model_preview::load::TagReader;
    use blam_render::render::render_objects::Halo3LevelObjects;
    use blam_render::render::render_lights_reach::tests::kit_objects;

    /// With the Halo 4 kit: m80_ar_machine is a gear whose `light_a`
    /// imports `position` and scales its `fx_light_a` light. Turning (a full
    /// turn in 10 s), the light it makes shines differently over the turn;
    /// the control: the same gear standing still (velocity 0) shines the
    /// same at every time.
    #[test]
    fn a_turning_gears_attached_light_follows_its_position() {
        use blam_sim::objects::object_functions::DeviceRestValues;
        use blam_sim::objects::object_functions::halo3_rest_inputs;
        use blam_tags_definitions::runtime::TagReference;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let path = "environments\\solo\\m80_delta\\device_machines\\m80_ar_machine\\m80_ar_machine";
        let file = tags.join(format!("{}.device_machine", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions);
        let tag = TagReference { group: Some(u32::from_be_bytes(*b"mach")), path: path.to_owned() };
        let mut warnings = Vec::new();
        let (definition, model) = blam_sim::objects::object_definitions::halo3_object_definition(&provider, &tag, &mut warnings).expect("reads");
        let model = model.expect("a model");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo4);
        let reader = TagReader::new(&source);
        let machine = reader.load(path, "device_machine", *b"mach").expect("loads");
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let marker = blam_sim::models::render_model_markers::RenderModelPreviewMarker {
            name: "fx_light_a".to_owned(),
            node_index: 0,
            position: [1.0, 2.0, 3.0],
            axes: identity,
            scale: 1.0,
            only_under: None,
        };
        let (lights, _) = read_h4_lights(&reader, &machine, 0, &[marker], blam_sim::objects::object_lights_reach::world_frame, false);
        let light = lights.iter().find(|l| l.scale_by == "light_a").expect("the `light_a` light");
        let inputs = halo3_rest_inputs(0, None, Some(DeviceRestValues { position: 0.0, power: 1.0 }));
        let device = DeviceFunctions::new(definition.functions, inputs, 1.0, 0);
        const WHITE: [[f32; 3]; 4] = [[1.0; 3]; 4];
        let brightness = |shown: &Shown<H4LitLight>, time: f32| shown.live.as_ref().expect("its intensity flickers").at(time).map(|lit| lit.color.iter().sum::<f32>());
        let full = light_shown(light, WHITE, NamedFunctions::holding(light.inputs(), 1.0)).expect("lit at its scale's full value");
        // The light's own intensity flickers whatever the gear does: how
        // much of it the scale lets through.
        let shares = |velocity: f32| -> Vec<Option<f32>> {
            let animation = std::sync::Arc::new(DeviceAnimation::new(&model.nodes, &[], &[Vec::new()], 0.0, velocity));
            let gear = std::sync::Arc::new(LiveObject::turning_device(device.clone(), animation));
            let shown = light_shown(light, WHITE, NamedFunctions::following(gear, light.inputs()));
            (0..20)
                .map(|k| {
                    let time = k as f32 * 0.5;
                    let lit = brightness(shown.as_ref()?, time)?;
                    Some(lit / brightness(&full, time).expect("lit at its scale's full value"))
                })
                .collect()
        };
        let changes = |shares: &[Option<f32>]| {
            shares.iter().any(|share| match (share, shares[0]) {
                (Some(share), Some(first)) => (share - first).abs() > 1e-3,
                (share, first) => share.is_some() != first.is_some(),
            })
        };
        let turning = shares(0.1);
        println!("m80_ar_machine light_a over a turn: {turning:?}");
        assert!(changes(&turning), "the light changes as the gear turns: {turning:?}");
        let still = shares(0.0);
        assert!(!changes(&still), "control: standing still it stays as it is: {still:?}");
    }

    /// Halo 4 ca_blood_crash: each storm warthog makes its variant's
    /// children (gun and nav point); every light and cheap light on
    /// `driver_seat_power` (headlight beam, dashboard, the ghosts' antigrav
    /// glow) stays dark parked, as does the force-always-on damaged
    /// dashboard (its scale is off: undamaged). The map's one unscaled
    /// light, the outside cannons' grav-lift `light`, sits on `fx_gravlift`,
    /// a marker their render model lacks: Halo 4's
    /// `internal_object_get_markers_by_string_id` gives no marker, so no
    /// light is made (Halo 3's root fallback would place it). The control
    /// gives the cannons that marker: the light is then placed, one per
    /// cannon, and stays dark (its definition's colour is black, so
    /// `light_color_too_dark` drops it).
    #[test]
    fn blood_crash_vehicles_carry_their_turrets_and_rest_dark() {
        let Some((objects, source)) = kit_objects(blam_tags::game::GameId::Halo4, "levels\\multi\\ca_blood_crash\\ca_blood_crash") else { return };
        let path_of = |i: usize| objects.definition_of(i).map(|d| d.tag.path.to_ascii_lowercase()).unwrap_or_default();
        let hogs: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i) == "objects\\vehicles\\human\\storm_warthog\\storm_warthog").collect();
        println!(
            "ca_blood_crash: {} objects, {} warthogs, {} variant children: {:?}",
            objects.objects.len(),
            hogs.len(),
            objects.variant_children.len(),
            objects.variant_children.iter().map(|c| path_of(c.object as usize)).collect::<Vec<_>>()
        );
        assert!(!hogs.is_empty(), "ca_blood_crash places storm warthogs");
        for &hog in &hogs {
            let parent = &objects.objects[hog];
            let wants = objects.definition_of(hog).map_or(0, |d| d.variant_children(&parent.variant).len());
            let made = objects.variant_children.iter().filter(|c| c.parent as usize == hog).count();
            assert!(wants >= 2, "a storm warthog's variant lists its gun and nav point (variant {:?})", parent.variant);
            assert_eq!(made, wants, "warthog {hog}");
        }
        let (lights, counts) = h4_attached_lights(&objects, &TagReader::new(&source));
        println!("ca_blood_crash attached lights: {}; lit {:?}; dark {:?}", counts.summary(), counts.lit_scales, counts.dark_scales);
        assert!(counts.dark_scales.iter().any(|s| s == "driver_seat_power"), "parked vehicles' driver lights are placed, and dark");
        for off in ["driver_seat_power", "dam_dash_light", "brakelights", "illumination"] {
            assert!(!counts.lit_scales.iter().any(|s| s == off), "{off} is off at rest: {:?}", counts.lit_scales);
        }
        assert!(counts.lit_scales.is_empty(), "nothing shines parked: {:?}", counts.lit_scales);
        assert!(!counts.dark_scales.iter().any(String::is_empty), "the cannons' unscaled light is not placed at a marker they lack");
        assert!(lights.is_empty());
        // The control: the cannons with an `fx_gravlift` marker (at `up`'s
        // place) make their light, unscaled, one per cannon.
        let placed_without = counts.placed;
        let cannons: Vec<u32> = (0..objects.objects.len())
            .filter(|&i| path_of(i) == "objects\\ca\\levels\\ca_crash\\outsidecannon\\outsidecannon")
            .filter_map(|i| objects.objects[i].model)
            .collect();
        assert!(!cannons.is_empty(), "ca_blood_crash places the outside cannons");
        let mut marked = objects;
        for &model in &cannons {
            let model = &mut marked.models[model as usize];
            if model.markers.iter().any(|m| m.group.eq_ignore_ascii_case("fx_gravlift")) {
                continue;
            }
            let up = model.markers.iter().find(|m| m.group.eq_ignore_ascii_case("up")).cloned().expect("the cannon's `up` marker");
            model.markers.push(blam_sim::objects::object_definitions::ModelMarker { group: "fx_gravlift".to_owned(), ..up });
        }
        let (lights, counts) = h4_attached_lights(&marked, &TagReader::new(&source));
        println!("with the marker: {}; lit {:?}; dark {:?}", counts.summary(), counts.lit_scales, counts.dark_scales);
        let unscaled = counts.dark_scales.iter().filter(|s| s.is_empty()).count() + counts.lit_scales.iter().filter(|s| s.is_empty()).count();
        assert_eq!(unscaled, cannons.len(), "the control: each cannon's grav-lift light is made at a marker it has");
        assert_eq!(counts.placed, placed_without + cannons.len(), "the control adds exactly the cannons' lights");
        assert_eq!(lights.len(), counts.lit_scales.len());
        assert!(lights.iter().all(|l| l.light.first.end > 0.0 && l.light.first.color.iter().any(|c| c.abs() > 0.0)));
    }

    /// With the Halo 4 kit: ca_warhouse's grav lift effect (a
    /// `structure_meta` flag's) adds its `gldf` cheap light at the flag
    /// (`EffectsSubmitCheapAttachment` at the event's age), lit and carrying
    /// its tag's camera fades; the flag's frame moves it with the flag. The
    /// controls: the valhalla launch pad effect (particles only) adds none,
    /// and no flag and no object adds none.
    #[test]
    fn warhouse_grav_lift_effect_adds_its_cheap_light() {
        use blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag;
        use blam_tags_definitions::runtime::TagReference;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo4) else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let objects = Halo3LevelObjects::default();
        let flag = |path: &str, position: [f32; 3]| Halo4AttachedAtFlag { bsp: 0, position, facing: [0.0; 3], tag: TagReference { group: Some(u32::from_be_bytes(*b"effe")), path: path.to_owned() } };
        let lift = flag("levels\\multi\\ca_warhouse\\fx\\ca_gravlift_warhouse_01a", [10.0, 20.0, 3.0]);
        let lights = h4_effect_cheap_lights(&objects, &[&lift], &TagReader::new(&source), &definitions);
        println!("grav lift cheap lights: {lights:?}");
        assert!(!lights.is_empty(), "the grav lift's cheap light is not added");
        for (object, light, _) in &lights {
            assert_eq!(*object, None, "a flag's light is no object's");
            let light = &light.first;
            assert!(light.color.iter().any(|c| *c > 0.0) && light.end > 0.0, "{light:?}");
            assert!((0..3).map(|k| (light.position[k] - lift.position[k]).powi(2)).sum::<f32>().sqrt() < 10.0, "far from its flag: {:?}", light.position);
        }
        let moved = flag(&lift.tag.path, [110.0, 20.0, 3.0]);
        let there = h4_effect_cheap_lights(&objects, &[&moved], &TagReader::new(&source), &definitions);
        assert_eq!(there.len(), lights.len());
        assert!((there[0].1.first.position[0] - lights[0].1.first.position[0] - 100.0).abs() < 1e-3, "the light follows its flag");
        let pad = flag("levels\\firefight\\ff92_valhalla\\fx\\energy\\valhalla_launchpad_energy_rt", [0.0; 3]);
        assert!(h4_effect_cheap_lights(&objects, &[&pad], &TagReader::new(&source), &definitions).is_empty(), "the control: a particles-only effect adds none");
        assert!(h4_effect_cheap_lights(&objects, &[], &TagReader::new(&source), &definitions).is_empty(), "the control: nothing started, nothing lit");
    }

    /// With the Halo 4 kit: ca_warhouse's burner effect (a `structure_meta`
    /// flag's) adds its `ligh` marker light at the flag
    /// (`EffectsSubmitCheapAttachment`'s `ligh` case, MCC 0x14036B960), lit;
    /// moving the flag moves the light, and turning the flag a quarter turn
    /// about up turns the light's forward with it. The controls: the grav
    /// lift effect (a cheap light, no `ligh`) adds no marker light, and no
    /// flag adds none.
    #[test]
    fn warhouse_burner_effect_adds_its_marker_light() {
        use blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag;
        use blam_tags_definitions::runtime::TagReference;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo4) else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let objects = Halo3LevelObjects::default();
        let flag = |path: &str, position: [f32; 3], facing: [f32; 3]| Halo4AttachedAtFlag { bsp: 0, position, facing, tag: TagReference { group: Some(u32::from_be_bytes(*b"effe")), path: path.to_owned() } };
        let burner = flag("levels\\multi\\ca_warhouse\\fx\\ca_burner_01a", [10.0, 20.0, 3.0], [0.0; 3]);
        let lights = h4_effect_marker_lights(&objects, &[&burner], &TagReader::new(&source), &definitions);
        println!("burner marker lights: {lights:?}");
        assert!(!lights.is_empty(), "the burner's marker light is not added");
        for (_, light) in &lights {
            let light = &light.first;
            assert!(light.color.iter().any(|c| *c > 0.0) && light.end > 0.0, "{light:?}");
            assert!((0..3).map(|k| (light.position[k] - burner.position[k]).powi(2)).sum::<f32>().sqrt() < 10.0, "far from its flag: {:?}", light.position);
        }
        let moved = flag(&burner.tag.path, [110.0, 20.0, 3.0], [0.0; 3]);
        let there = h4_effect_marker_lights(&objects, &[&moved], &TagReader::new(&source), &definitions);
        assert_eq!(there.len(), lights.len());
        assert!((there[0].1.first.position[0] - lights[0].1.first.position[0] - 100.0).abs() < 1e-3, "the light follows its flag");
        let turned = flag(&burner.tag.path, burner.position, [std::f32::consts::FRAC_PI_2, 0.0, 0.0]);
        let turned = h4_effect_marker_lights(&objects, &[&turned], &TagReader::new(&source), &definitions);
        let (turned, rest) = (&turned[0].1.first, &lights[0].1.first);
        // The part's own forward: the unturned flag's columns undone.
        let unturned = blam_sim::scenario::structure_meta_halo4::flag_transform(burner.position, [0.0; 3]);
        let local: [f32; 3] = std::array::from_fn(|c| (0..3).map(|i| unturned[3 * c + i] * rest.forward[i]).sum());
        let to_world = blam_sim::scenario::structure_meta_halo4::flag_transform(burner.position, [std::f32::consts::FRAC_PI_2, 0.0, 0.0]);
        let expected = blam_tags::math::matrix_math::transform_vector(&to_world, local);
        assert!((0..3).any(|k| (expected[k] - rest.forward[k]).abs() > 1e-2), "the control: the quarter turn moves this forward");
        assert!((0..3).all(|k| (turned.forward[k] - expected[k]).abs() < 1e-3), "the light turns with its flag: {:?} vs {expected:?}", turned.forward);
        let lift = flag("levels\\multi\\ca_warhouse\\fx\\ca_gravlift_warhouse_01a", [0.0; 3], [0.0; 3]);
        assert!(h4_effect_marker_lights(&objects, &[&lift], &TagReader::new(&source), &definitions).is_empty(), "the control: a cheap light is not a marker light");
        assert!(h4_effect_marker_lights(&objects, &[], &TagReader::new(&source), &definitions).is_empty(), "the control: nothing started, nothing lit");
    }
}

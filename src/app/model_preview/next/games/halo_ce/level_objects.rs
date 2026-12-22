//! Kit tests of `blam_render::render::render_objects_halo1`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    use blam_render::render::render_instance::Instance;
    use blam_render::render::render_instance::DrawableTags;
    use blam_render::render::render_instance::PickId;
    use blam_render::render::render_lightmap_shadows_halo1::CeShadowMapMaterial;
    use blam_render::render::render_lightmap_shadows_halo1::shadow_map_source;
    use blam_render::render::render_mesh::MeshId;
    use blam_render::render::render_mesh::MeshPart;
    use blam_render::render::render_mesh::PartKind;
    use blam_render::render::render_scene::Scene;
    use blam_render::render_methods::render_method_submit::MaterialId;
    use blam_render::render_methods::render_method_submit_halo1::materials::CeLighting;
    use blam_tags::math::real_math::Aabb;
    use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
    use blam_sim::objects::lights_halo1::dynamic_light::CeDynamicLight;
    use blam_sim::objects::lights_halo1::dynamic_light::ce_object_point_lights;
    use blam_sim::objects::object_placement::CreatedObject;
    use blam_sim::render::render_objects_static_lighting_halo1::CeObjectLighting;
    use blam_sim::render::render_objects_static_lighting_halo1::Halo1ObjectLight;
    use blam_sim::scenario::scenario_zone_state::Level;
    use std::collections::HashMap;
    use std::sync::Arc;
    use blam_render::render::render_objects_halo1::*;
    use blam_render::render_methods::render_method_submit_halo1::materials::sky_transform;
    use blam_tags::math::matrix_math::transform_point;
    use blam_render::render::views::render_player_view::LevelSource;
    use blam_sim::scenario::scenario::Placement;

    /// The sky's placement: a point 1024 units out lands one unit from the
    /// eye, and the eye stays where it is (`p' = eye + (p − eye) / 1024`).
    #[test]
    fn the_sky_sits_at_the_camera_scaled_down() {
        let eye = [100.0, -50.0, 20.0];
        let t = sky_transform(eye);
        let far = transform_point(&t, [eye[0] + 1024.0, eye[1], eye[2]]);
        assert!((far[0] - (eye[0] + 1.0)).abs() < 1e-3 && (far[1] - eye[1]).abs() < 1e-3, "{far:?}");
        let at = transform_point(&t, eye);
        assert!((0..3).all(|k| (at[k] - eye[k]).abs() < 1e-3));
        // Must disagree: the instance's identity would leave it 1024 out.
        assert!((transform_point(&IDENTITY_TRANSFORM, [eye[0] + 1024.0, eye[1], eye[2]])[0] - far[0]).abs() > 1000.0);
    }

    /// The engine's lighting lands in rows 4–7 and the direct light; a
    /// light past the count is black.
    #[test]
    fn render_lighting_fills_the_model_rows() {
        use blam_sim::render::render_objects_static_lighting_halo1::{DEFAULT_OBJECT_LIGHTING, RenderLighting};
        let light = CeLighting::of(&DEFAULT_OBJECT_LIGHTING);
        let mut rows = [[9.0; 4]; 9];
        light.apply(&mut rows);
        assert_eq!(rows[4], [0.2, 0.2, 0.2, 0.0]);
        assert_eq!(rows[5], [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(rows[6], [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(rows[7], [0.4, 0.4, 0.5, 0.0]);
        assert_eq!(rows[3], [9.0; 4], "other rows are the pass's");
        assert_eq!(light.first_direction, [-0.577, -0.577, -0.577]);
        let one = CeLighting::of(&RenderLighting { distant_light_count: 1, ..DEFAULT_OBJECT_LIGHTING });
        assert_eq!(one.second_color, [0.0; 3]);
        assert_eq!(one.first_color, [1.0; 3]);
    }

    /// An instance as a comparable string, its mesh id and pick left out
    /// (a fresh builder appends its own mesh), with its mesh's content:
    /// layout, vertex and index bytes, bounds, each part's range, kind and
    /// sort (the material ids are the builder's own).
    fn instance_key(scene: &Scene, instance: &Instance) -> String {
        let desc = &scene.meshes[instance.mesh.0 as usize].desc;
        let parts: Vec<String> = desc.parts.iter().map(|p| format!("{:?}", MeshPart { material: MaterialId(0), ..p.clone() })).collect();
        let plain = Instance { mesh: MeshId(0), pick: PickId::object(0), ..instance.clone() };
        format!("{plain:?} | {:?} | {:?} | {:?} | {:?} | {parts:?}", desc.layout, desc.vertices, desc.indices, desc.bounds)
    }

    /// a10 from the CE kit, composed as the app composes it; `None` (and a
    /// skip line) without the kit.
    fn a10() -> Option<(Level, LevelSource, blam_render::render::render_structure::LevelScene)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let scenario = "levels\\a10\\a10";
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::HaloCe);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HCEEK", &file);
            return None;
        }
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: blam_tags::game::GameId::HaloCe, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
        let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("a10 loads");
        let assembly = halo1_level_assembly(&level, &provider);
        let scene = blam_render::render::views::render_player_view_halo1::build_halo1_level_scene(&level, &source, assembly);
        Some((level, source, scene))
    }

    /// a10's alert lights (`alert_light` machines, each attaching a dynamic
    /// `light` and a lens-flare light): `cryo_explosion_light_2` is flagged
    /// `not placed / automatically` (a script creates it when the cryo bay
    /// blows), so built at rest it has no lights or flares, though its model
    /// draws. Control: `cryo_explosion_light_1`, the same definition placed
    /// at load, has both.
    #[test]
    fn script_created_objects_have_no_lights_at_rest() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let scenario = "levels\\a10\\a10";
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::HaloCe);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HCEEK", &file);
            return;
        }
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: blam_tags::game::GameId::HaloCe, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
        let mut provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("a10 loads");
        let assembly = halo1_level_assembly(&level, &provider);
        let tag_source = source.tag_source();
        let mut builder = CeObjectBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &tag_source);
        let mut caches = CeObjectCaches::default();
        let mut scene = Scene::default();
        let mut notes = Vec::new();
        let mut build = |name: &str| {
            let placement = level.scenario.object_names.iter().find(|n| n.name == name).and_then(|n| n.placement).expect("a10 names it");
            let index = level.objects.iter().position(|o| o.placement == placement).expect("Sapien creates every placement");
            let p = &level.scenario.placements[placement as usize];
            let built = ce_build_level_object(&level, &assembly, index, Some(p), &level.objects[index], assembly.object_lights.get(index), &mut builder, &mut provider, &mut caches, &mut scene, &mut notes);
            (p.flags.not_automatically, p.definition.as_ref().map(|d| d.path.clone()), built)
        };
        let (waits, waiting_definition, waiting) = build("cryo_explosion_light_2");
        let (placed_waits, placed_definition, placed) = build("cryo_explosion_light_1");
        assert!(waits && !placed_waits, "light_2 waits for its script, light_1 is placed at load");
        assert_eq!(waiting_definition, placed_definition, "the same alert light");
        assert!(waiting.instance.is_some(), "its model still draws (Sapien creates it)");
        assert!(waiting.lights.is_empty() && waiting.light_flares.is_empty(), "no light at rest: {} lights, {} flares", waiting.lights.len(), waiting.light_flares.len());
        assert!(!placed.lights.is_empty() && !placed.light_flares.is_empty(), "control: placed at load, it is lit ({} lights, {} flares)", placed.lights.len(), placed.light_flares.len());
    }

    /// P3-F1: every a10 object built alone (a fresh builder and caches, a
    /// scratch scene) gives the instance and values the level build gave
    /// it; the control, another placement's build, differs.
    #[test]
    fn one_object_built_alone_matches_the_level_build() {
        let Some((level, source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let assembly = &ce.view.assembly;
        let full = &built.scene;
        // The level build's object instances, by object index.
        let mut placed: HashMap<usize, &Instance> = HashMap::new();
        for instance in &full.instances[ce.objects.instances.start as usize..ce.objects.instances.end as usize] {
            if let blam_render::render::render_picking::Picked::Object(i) = instance.pick.decode() {
                placed.insert(i as usize, instance);
            }
        }
        // The objects' own: an effect's lights join after the objects are lit.
        let full_lights: Vec<CeDynamicLight> = ce.objects.lights.iter().filter(|l| l.live.is_none()).map(|l| (**l).clone()).collect();
        let tag_source = source.tag_source();
        let mut provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let mut builder = CeObjectBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &tag_source);
        builder.fog = Some(Arc::clone(&ce.view));
        let mut caches = CeObjectCaches::default();
        let mut scratch = Scene::default();
        let mut notes = Vec::new();
        let (mut drawn, mut lit) = (0usize, 0usize);
        let mut keys: Vec<(usize, String)> = Vec::new();
        for index in 0..level.objects.len() {
            let object = &level.objects[index];
            let placement = level.scenario.placements.get(object.placement as usize);
            let alone = ce_build_level_object(&level, assembly, index, placement, object, assembly.object_lights.get(index), &mut builder, &mut provider, &mut caches, &mut scratch, &mut notes);
            assert_eq!(alone.index, index);
            match (&alone.instance, placed.get(&index)) {
                (Some(a), Some(f)) => {
                    drawn += 1;
                    assert_eq!(a.pick, PickId::object(index as u32), "object {index}: its pick");
                    let key = instance_key(&scratch, a);
                    assert_eq!(key, instance_key(full, f), "object {index}: built alone differs from the level build");
                    keys.push((index, key));
                }
                (None, None) => {}
                (a, f) => panic!("object {index}: alone drew {}, the level build drew {}", a.is_some(), f.is_some()),
            }
            let mut value = alone.value.clone();
            value.level_points = Some(ce_object_point_lights(&full_lights, index, alone.sphere.0, alone.sphere.1, 0.0, &ce.objects.hidden));
            assert_eq!(format!("{value:?}"), format!("{:?}", ce.objects.values[index]), "object {index}: its values");
            assert_eq!(alone.sphere, ce.objects.spheres[index], "object {index}: its sphere");
            let full_own: Vec<String> = ce.objects.lights.iter().filter(|l| l.object == index).map(|l| format!("{:?} {:?} {:?}", l.position, l.forward, l.definition.tag)).collect();
            let own: Vec<String> = alone.lights.iter().map(|l| format!("{:?} {:?} {:?}", l.position, l.forward, l.definition.tag)).collect();
            assert_eq!(own, full_own, "object {index}: its dynamic lights");
            lit += usize::from(!own.is_empty());
        }
        let casters = ce.shadows.casters.len();
        println!("a10: {} objects, {drawn} drawn and matched, {lit} with dynamic lights, {casters} shadow casters in the level", level.objects.len());
        assert!(drawn > 20, "a10 draws its objects: {drawn}");
        // The control: another placement's build is not this one's.
        let distinct = keys.windows(2).filter(|w| level.objects[w[0].0].placement != level.objects[w[1].0].placement).find(|w| {
            let (a, b) = (&level.scenario.placements[level.objects[w[0].0].placement as usize], &level.scenario.placements[level.objects[w[1].0].placement as usize]);
            a.position != b.position
        });
        let pair = distinct.expect("two objects at different positions");
        assert_ne!(pair[0].1, pair[1].1, "objects {} and {}: different placements build differently", pair[0].0, pair[1].0);
    }

    /// CRYO (f16): a10's two cryotubes side by side (`vehicles[0]` and
    /// `[1]`, the same `cryotube.vehicle`) are lit alike. The game puts an
    /// object's bounding centre at node 0's matrix × `bounding offset`
    /// (`halo1_root_node_point`); the cryotube's root node turns −90° about
    /// x, so its offset (−0.1, 0.45, 0) lands 0.45 up, inside the pod, and
    /// both samples hit the lit ramp under their pods. Control: the offset
    /// through the placement alone lands 0.45 sideways at the pod's foot, 14
    /// mm under the floor, where one pod's ray finds nothing (BSP default,
    /// grey) and the other's a black lightmap 0.4 below: they differ.
    #[test]
    fn side_by_side_cryotubes_are_lit_alike() {
        use blam_sim::render::render_objects_static_lighting::bounding_sphere;
        use blam_sim::render::render_objects_static_lighting_halo1::{Halo1LightingSource, Halo1LightingSubject, lights_prepare_for_object_static};
        let Some((level, _source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let assembly = &ce.view.assembly;
        let pods: Vec<usize> = (0..level.objects.len())
            .filter(|&i| {
                let p = &level.scenario.placements[level.objects[i].placement as usize];
                p.definition.as_ref().is_some_and(|d| d.path == "levels\\a10\\devices\\cryotube\\cryotube" && d.group == Some(u32::from_be_bytes(*b"vehi")))
                    && (p.position.x + 56.32).abs() < 0.1
            })
            .collect();
        assert_eq!(pods.len(), 2, "the two cryotube vehicles by the cryo bay's console");
        let (a, b) = (&assembly.object_lights[pods[0]], &assembly.object_lights[pods[1]]);
        for (i, light) in [(pods[0], a), (pods[1], b)] {
            let p = &level.scenario.placements[level.objects[i].placement as usize];
            let c = light.sphere.0;
            assert!((c[0] - (p.position.x - 0.1)).abs() < 1e-3 && (c[1] - p.position.y).abs() < 1e-3, "object {i}: centre {c:?}");
            assert!((c[2] - (p.position.z + 0.45)).abs() < 1e-3, "object {i}: 0.45 up, inside the pod: {c:?}");
        }
        // Each samples the lit ramp under its own pod (texels a few apart),
        // so they agree closely, not exactly.
        for light in [a, b] {
            assert!(matches!(light.source, Halo1LightingSource::Sampled(1)), "a lightmap sample: {light:?}");
            assert!(light.lighting.distant[0].color.iter().all(|&c| c > 0.4), "lit like the room: {light:?}");
        }
        let near = |x: [f32; 3], y: [f32; 3]| x.iter().zip(y).all(|(p, q)| (p - q).abs() < 0.15);
        assert!(near(a.lighting.ambient, b.lighting.ambient) && near(a.lighting.distant[0].color, b.lighting.distant[0].color), "alike: {a:?} {b:?}");
        // The control: the offset through the placement alone.
        let bsp = assembly.bsps.iter().find(|x| level.objects[pods[0]].bsps.contains(x.lighting.bsp)).expect("a BSP");
        let collision = level.collision.bsp(bsp.lighting.bsp).expect("its collision");
        let old: Vec<_> = pods
            .iter()
            .map(|&i| {
                let p = &level.scenario.placements[level.objects[i].placement as usize];
                let offset = blam_tags::math::RealPoint3d { x: -0.1, y: 0.45, z: 0.0 };
                let (c, r) = bounding_sphere(p.position, p.rotation, 1.0, Some((offset, 0.9)));
                let subject = Halo1LightingSubject { center: [c.x, c.y, c.z], radius: r, centre_only: true, elevator: false, brighter: false, halo_closeup: false };
                lights_prepare_for_object_static(&bsp.lighting, collision, &subject)
            })
            .collect();
        let (l0, l1) = (old[0].0.distant[1].color, old[1].0.distant[1].color);
        assert!(!near(old[0].0.ambient, old[1].0.ambient) || !near(l0, l1), "through the placement alone the two pods differ: {old:?}");
    }

    /// a10's `tubewire` scenery (its graph's animation 0, `whip`, 75 frames)
    /// loops on the level clock as `scenery_new` starts it: its bones move
    /// between 0 s and 1 s, come back one loop (2.5 s) on, and two
    /// tubewires sit at different frames (their clock offsets). Control:
    /// scenery whose definition names no animation graph
    /// (`h_barricade_large`) draws no animation.
    #[test]
    fn animated_scenery_loops_on_the_level_clock() {
        let Some((level, _source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let of = |path: &str| -> Vec<usize> {
            (0..level.objects.len())
                .filter(|&i| level.scenario.placements[level.objects[i].placement as usize].definition.as_ref().is_some_and(|d| d.path == path))
                .collect()
        };
        let wires = of("scenery\\tubewire\\tubewire");
        assert!(wires.len() >= 2, "a10 places tubewires: {wires:?}");
        let animation = |i: usize| ce.objects.values[i].animation.clone().unwrap_or_else(|| panic!("tubewire {i} animates"));
        let first = animation(wires[0]);
        let largest = |x: &[[f32; 4]], y: &[[f32; 4]]| x.iter().zip(y).flat_map(|(p, q)| p.iter().zip(q).map(|(u, v)| (u - v).abs())).fold(0.0f32, f32::max);
        let (a, b, again) = (first.bones_at(0.0), first.bones_at(1.0), first.bones_at(2.5));
        assert!(largest(&a, &b) > 1e-3, "a second on, the wire has moved");
        assert!(largest(&a, &again) < 1e-5, "one loop of 75 ticks on is the same frame");
        assert!(largest(&a, &animation(wires[1]).bones_at(0.0)) > 1e-3, "another tubewire is at another frame");
        let barricades = of("scenery\\h_barricade_large\\h_barricade_large");
        assert!(!barricades.is_empty(), "a10 places large barricades");
        assert!(barricades.iter().all(|&i| ce.objects.values[i].animation.is_none()), "no graph: no animation");
        // A transparent part of a looping scenery sorts where its node is, and
        // nothing else's sort point moves.
        let scene = &built.scene;
        for at in ce.objects.instances.clone() {
            let instance = &scene.instances[at as usize];
            let sorts = scene.meshes[instance.mesh.0 as usize].desc.parts.iter().any(|part| part.kind == PartKind::Transparent && part.sort.is_some());
            let animates = (0..level.objects.len()).any(|i| instance.pick == PickId::object(i as u32) && ce.objects.values[i].animation.is_some());
            assert_eq!(scene.moving.contains_key(&at), animates && sorts, "instance {at}");
            assert_eq!(scene.placed(at), Some(instance.transform), "instance {at} stays put");
        }
    }

    /// What reads an animated scenery's shape follows its pose, not the
    /// bind pose (`object_update` recomputes the nodes each tick, and the
    /// render, the shadow and the picking all read them): a10's tubewires'
    /// meshes are bounded over every frame of the loop (the partition and the
    /// cull read that sphere), their materials hand picking the bones of now,
    /// a pick at a posed triangle hits the wire there, and a caster's mirror
    /// pass carries the pose. Controls: some posed vertex lies outside the
    /// bind-pose bounds (the old sphere missed it), the pick's triangle in
    /// the bind pose lies elsewhere, a barricade has no pose, and the still
    /// mirror pass carries none. Tubewires themselves cast no shadow
    /// (`scenery_new` MCC `0x80A790` sets object flag `0x40000`; the tag sets
    /// no `cast shadow by default`).
    #[test]
    fn animated_scenery_is_bounded_picked_and_shadowed_posed() {
        use blam_render::render::render_picking::pick;
        use blam_render::render::render_picking::skinned_vertex_position;
        use blam_render::render::render_structure::mesh_vertex_position;
        use blam_tags::math::matrix_math::transform_point;
        let Some((level, _source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let scene = &built.scene;
        let instance_of = |object: usize| scene.instances.iter().position(|i| i.pick == PickId::object(object as u32) && i.tags.intersects(DrawableTags::OBJECT)).map(|i| i as u32);
        let of = |path: &str| -> Vec<usize> {
            (0..level.objects.len())
                .filter(|&i| level.scenario.placements[level.objects[i].placement as usize].definition.as_ref().is_some_and(|d| d.path == path))
                .collect()
        };
        let wire = of("scenery\\tubewire\\tubewire")[0];
        let at = instance_of(wire).expect("the wire's instance");
        let instance = &scene.instances[at as usize];
        let desc = &scene.meshes[instance.mesh.0 as usize].desc;
        let animation = ce.objects.values[wire].animation.clone().expect("the wire animates");
        // Bounds over the loop.
        let used: Vec<usize> = desc.indices.iter().map(|&i| i as usize).collect();
        let bind = Aabb::from_points(used.iter().map(|&i| mesh_vertex_position(desc, i)));
        let inside = |b: &Aabb, p: [f32; 3]| (0..3).all(|k| p[k] >= b.min[k] - 1e-4 && p[k] <= b.max[k] + 1e-4);
        let frames = animation.every_frame_bones();
        let posed: Vec<[f32; 3]> = frames.iter().flat_map(|bones| used.iter().map(|&i| skinned_vertex_position(desc, i, bones))).collect();
        assert!(posed.iter().all(|&p| inside(&desc.bounds, p)), "the mesh's bounds hold every frame");
        assert!(posed.iter().any(|&p| !inside(&bind, p)), "the control: the bind pose's bounds miss some frame");
        // The pose picking reads.
        let material = |i: u32| &scene.materials[scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.parts[0].material.0 as usize].passes;
        let bones = material(at).pose(scene, at).expect("the wire's material hands out its pose");
        let largest = |x: &[[f32; 4]], y: &[[f32; 4]]| x.iter().zip(y).flat_map(|(p, q)| p.iter().zip(q).map(|(u, v)| (u - v).abs())).fold(0.0f32, f32::max);
        assert!(largest(&bones, &animation.bones_at(scene.constants.view.time)) < 1e-6, "the pose is the draw's");
        let barricade = instance_of(of("scenery\\h_barricade_large\\h_barricade_large")[0]).expect("a barricade instance");
        assert!(material(barricade).pose(scene, barricade).is_none(), "the control: a still object has no pose");
        // A pick at the posed centre of the triangle that moved the most.
        let placed = instance.transform;
        let tri = desc.indices.as_chunks::<3>().0.iter().max_by(|a, b| {
            let moved = |t: &[u32; 3]| (0..3).map(|k| {
                let (p, q) = (skinned_vertex_position(desc, t[k] as usize, &bones), mesh_vertex_position(desc, t[k] as usize));
                (0..3).map(|n| (p[n] - q[n]).powi(2)).sum::<f32>()
            }).sum::<f32>();
            moved(a).total_cmp(&moved(b))
        }).expect("a triangle");
        let centre = |f: &dyn Fn(usize) -> [f32; 3]| {
            let c: Vec<[f32; 3]> = tri.iter().map(|&i| transform_point(&placed, f(i as usize))).collect();
            std::array::from_fn::<f32, 3, _>(|k| (c[0][k] + c[1][k] + c[2][k]) / 3.0)
        };
        let now = centre(&|i| skinned_vertex_position(desc, i, &bones));
        let rest = centre(&|i| mesh_vertex_position(desc, i));
        let gap = (0..3).map(|k| (now[k] - rest[k]).powi(2)).sum::<f32>().sqrt();
        assert!(gap > 0.01, "the control: the triangle's bind-pose centre is elsewhere ({gap})");
        // Along the posed triangle's normal, from 2 units off.
        let corners: Vec<[f32; 3]> = tri.iter().map(|&i| transform_point(&placed, skinned_vertex_position(desc, i as usize, &bones))).collect();
        let (e1, e2) = (std::array::from_fn::<f32, 3, _>(|k| corners[1][k] - corners[0][k]), std::array::from_fn::<f32, 3, _>(|k| corners[2][k] - corners[0][k]));
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let n = n.map(|v| v / length);
        let origin = std::array::from_fn(|k| now[k] + 2.0 * n[k]);
        let hit = pick(&built, &[at], origin, n.map(|v| -v)).expect("a pick at the posed triangle hits the wire");
        assert_eq!(hit.instance, at);
        assert!(hit.distance <= 2.0 + 1e-3, "it hits at (or before) the posed triangle: {}", hit.distance);
        // A caster's mirror pass carries the pose; a still one does not.
        let still = CeShadowMapMaterial::new(&Arc::from(shadow_map_source()), None, [1.0, 1.0], false, false);
        let posed_pass = still.posed(Arc::clone(&animation));
        let flag = |block: &[u8]| f32::from_le_bytes(block[16..20].try_into().expect("4 bytes"));
        let (a, b) = (posed_pass.block_at(0.0), posed_pass.block_at(1.0));
        assert_eq!(flag(&a), 1.0);
        assert_ne!(a, b, "a second on, the mirror's pose has moved");
        assert_eq!(flag(&still.block_at(0.0)), 0.0, "the control: a still mirror is the bind pose");
        assert_eq!(still.block_at(0.0), still.block_at(1.0));
    }

    /// P3-F1: the lighting context's sample is the assembly's record for
    /// every a10 object; the controls: two objects' records differ, and a
    /// placement moved 2 units samples (and builds) differently, its
    /// instance moved by exactly that.
    #[test]
    fn one_object_lighting_sample_matches_the_assembly() {
        let Some((level, source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let assembly = Arc::clone(&ce.view.assembly);
        let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let mut lighting = CeObjectLighting::new(&level, &provider);
        assert_eq!(assembly.object_lights.len(), level.objects.len());
        for index in 0..level.objects.len() {
            let sample = lighting.sample_level_object(&level, &assembly, &provider, index).expect("an object");
            assert_eq!(sample, assembly.object_lights[index], "object {index}: its sample");
        }
        let differ = (1..level.objects.len()).any(|j| assembly.object_lights[j].lighting != assembly.object_lights[0].lighting);
        assert!(differ, "a10's objects are not all lit alike");
        println!("a10: {} samples equal the assembly's", level.objects.len());
        // The document's placement of the first drawn object, moved 2 units
        // along x (the level itself is left as loaded).
        let tag_source = source.tag_source();
        let mut builder = CeObjectBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &tag_source);
        let mut caches = CeObjectCaches::default();
        let mut scratch = Scene::default();
        let mut notes = Vec::new();
        let mut build_provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let mut build = |placement: &Placement, object: &CreatedObject, index: usize, light: &Halo1ObjectLight| {
            ce_build_level_object(&level, &assembly, index, Some(placement), object, Some(light), &mut builder, &mut build_provider, &mut caches, &mut scratch, &mut notes).instance
        };
        let own = |i: usize| (&level.scenario.placements[level.objects[i].placement as usize], &level.objects[i]);
        let index = (0..level.objects.len()).find(|&i| build(own(i).0, own(i).1, i, &assembly.object_lights[i]).is_some()).expect("a drawn object");
        let (placement, object) = own(index);
        let before = build(placement, object, index, &assembly.object_lights[index]).expect("drawn");
        let mut moved = placement.clone();
        moved.position.x += 2.0;
        let moved_light = lighting.sample(&level, &assembly, &provider, &moved, object);
        assert_ne!(moved_light.sphere, assembly.object_lights[index].sphere, "the moved object's sphere moved");
        let after = build(&moved, object, index, &moved_light).expect("drawn");
        assert!((after.transform[9] - before.transform[9] - 2.0).abs() < 1e-4, "moved 2 along x: {} → {}", before.transform[9], after.transform[9]);
        assert_eq!(after.transform[..9], before.transform[..9], "the axes stay");
        assert_eq!((after.transform[10], after.transform[11]), (before.transform[10], before.transform[11]));
        assert_eq!(after.mesh, before.mesh, "the same builder shares the model's mesh");
    }
}

//! Kit tests of `blam_render::render::render_structure_halo1`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo1::read_source;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::DrawableTags;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::DrawOrder;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo1::level_view::CeLevelView;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::SortLayer;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::skinned_layout;
    #[allow(unused_imports)]
    use blam_shade::translate::Target;
    #[allow(unused_imports)]
    use blam_shade::translate::translate_halo1::translate_fx_for;
    #[allow(unused_imports)]
    use blam_sim::geometry::geometry_definitions::LevelGeometry;
    #[allow(unused_imports)]
    use blam_tags::render_model::RenderVertex;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_level_assembly_halo1::Halo1ShaderFacts;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_lightmap::LightmapBsp;
    #[allow(unused_imports)]
    use blam_sim::structures::structures::StructureBspModel;
    #[allow(unused_imports)]
    use std::sync::Arc;
    use blam_render::render::render_structure_halo1::*;
    use blam_render::render_methods::render_method_submit_halo1::materials::TRANSPARENT;
    use blam_sim::scenario::scenario_level_assembly_halo1::Halo1ShaderType;
    use crate::core::source::TagSource;
    use crate::app::model_preview::load::TagReader;

    /// Under the y turn a Direct3D cull on the BSP's order is the other wgpu
    /// face; no cull stays none; the opaque passes' rule is the turned
    /// `D3DCULL_CCW` (control: the unturned rule, `BACK`, is not it).
    #[test]
    fn structure_culls_turn_with_the_y_flip() {
        assert_eq!(turned_cull(CullKey::BACK), CullKey::FRONT);
        assert_eq!(turned_cull(CullKey::FRONT), CullKey::BACK);
        assert_eq!(turned_cull(CullKey::NONE), CullKey::NONE);
        assert_eq!(STRUCTURE_CULL, turned_cull(CullKey::BACK));
        assert_ne!(STRUCTURE_CULL, CullKey::BACK);
        assert_eq!(mirror_pass_state().cull, STRUCTURE_CULL);
        assert_eq!(fog_pass_state().cull, STRUCTURE_CULL);
    }

    /// 76-byte records: the rendered vertex then the lightmap vertex; the
    /// layout feeds both streams' semantics at their fixed locations.
    #[test]
    fn structure_records_interleave_both_streams() {
        use blam_tags::math::{RealPoint2d, RealPoint3d, RealVector3d};
        let v = RenderVertex {
            position: RealPoint3d { x: 1.0, y: 0.0, z: 0.0 },
            texcoord: RealPoint2d { x: 0.0, y: 0.25 },
            vert_color: RealVector3d { i: 0.0, j: 0.0, k: 0.5 },
            lightmap_texcoord: RealPoint2d { x: 0.75, y: 0.0 },
            ..RenderVertex::default()
        };
        let bytes = structure_vertices(&[v]);
        assert_eq!(bytes.len(), STRUCTURE_STRIDE as usize);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(0), float(52), float(64), float(68)), (1.0, 0.25, 0.5, 0.75));
        let layout = structure_layout();
        assert_eq!(layout.attributes.len(), 7);
        let end: u32 = layout.attributes.iter().map(|a| a.offset + a.format.size()).max().unwrap();
        assert_eq!(end, layout.stride, "the layout is packed");
        assert_ne!(layout.id(), skinned_layout().id());
    }

    /// The level frame's own targets: the frame copy, then the 128² shadow
    /// map and its blur; a mirror's pair comes after them, where the mirror
    /// constants point (the control: the mirror's colour is not target 1).
    #[test]
    fn the_frame_keeps_its_shadow_targets_before_a_mirror() {
        let frame = ce_level_frame([0.0; 3]);
        let names: Vec<_> = frame.targets.iter().map(|t| t.name).collect();
        assert_eq!(names, ["frame copy", "ce shadow map", "ce shadow blur", "ce sun glow mask", "ce sun glow 6", "ce sun glow 7"]);
        assert_eq!(frame.targets[1].size, Some([128, 128]));
        assert_eq!((SHADOW_MAP, SHADOW_BLUR), (TargetRef::Frame(1), TargetRef::Frame(2)));
        use blam_render::render::render_sun_glow_halo1::SUN_GLOW_A;
        use blam_render::render::render_sun_glow_halo1::SUN_GLOW_B;
        use blam_render::render::render_sun_glow_halo1::SUN_GLOW_MASK;
        assert_eq!((SUN_GLOW_MASK, SUN_GLOW_A, SUN_GLOW_B), (TargetRef::Frame(3), TargetRef::Frame(4), TargetRef::Frame(5)));
        assert_eq!(frame.targets[4].size, Some([64, 64]));
        let mut with_mirror = frame.targets.clone();
        with_mirror.extend(mirror_targets());
        assert_eq!(with_mirror[6].name, "mirror");
        assert_eq!(with_mirror[7].format, blam_render::rasterizer::DEPTH_FORMAT);
        assert_eq!((MIRROR_COLOR, MIRROR_DEPTH), (TargetRef::Frame(6), TargetRef::Frame(7)));
        assert_ne!(MIRROR_COLOR, SHADOW_MAP);
    }

    /// The level frame's stages in `render_window`'s order: the decal
    /// layers around the diffuse multiply, the submitted transparents
    /// before the fog pass, the water groups and layer 4 before the rest.
    #[test]
    fn the_level_frame_follows_render_window() {
        let frame = ce_level_frame([0.0; 3]);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(
            names,
            [
                "clear",
                "objects",
                "object decals",
                "structure lightmaps",
                "decals light, alpha-tested",
                "structure diffuse texture",
                "decals primary, secondary",
                "reflection mask",
                "reflections",
                "transparent structure",
                "fog",
                "frame copy",
                "transparent water",
                "decals water",
                "transparents"
            ]
        );
        let entry = |name: &str| frame.stages.iter().find(|stage| stage.name == name).map(|stage| stage.entry);
        assert_eq!(entry("structure lightmaps"), Some(LIGHTMAP));
        assert_eq!(entry("structure diffuse texture"), Some(DIFFUSE));
        assert_eq!(entry("fog"), Some(FOG));
        assert_eq!(entry("transparent structure"), Some(IMMEDIATE));
        let order = |name: &str| frame.stages.iter().position(|stage| stage.name == name).unwrap();
        assert!(order("decals light, alpha-tested") < order("structure diffuse texture"));
        assert!(order("structure diffuse texture") < order("decals primary, secondary"));
        assert!(order("transparent structure") < order("fog") && order("fog") < order("transparent water"));
        assert_eq!(frame.stages[order("transparents")].order, DrawOrder::BackToFront);
        // The fog pass blends over what is drawn, on the depth the lightmap
        // pass laid, and leaves alpha alone.
        let fog = fog_pass_state();
        assert_eq!(fog.depth_compare.function(), wgpu::CompareFunction::Equal);
        assert!(!fog.depth_write);
        assert_eq!(fog.write_mask[0] & wgpu::ColorWrites::ALPHA.bits() as u8, 0);
    }

    /// The sky stage draws only the instances it is given, from its own
    /// view, before nothing culls it.
    #[test]
    fn the_sky_stage_draws_its_own_instances() {
        let view = View { position: [1.0, 2.0, 3.0], ..View::default() };
        let stage = ce_sky_stage(view, &[4, 9]);
        let own = stage.view.as_ref().expect("its own view");
        assert_eq!(own.view.position, [1.0, 2.0, 3.0]);
        assert_eq!(own.visible.as_ref().unwrap().instances, vec![(4, 1.0), (9, 1.0)]);
        assert_eq!(stage.select.tags, DrawableTags::SKY);
    }

    /// The transparent slots follow the comparator: decal-flagged shaders
    /// and water drawn before fog at submission, then `draw before water`,
    /// then water, then the rest; without facts everything sorts last.
    #[test]
    fn transparent_slots_follow_the_comparator() {
        let facts = |shader_type, decal, before_water, before_fog| Halo1ShaderFacts {
            shader_type,
            decal,
            draw_before_water: before_water,
            water_draw_before_fog: before_fog,
            ..Halo1ShaderFacts::default()
        };
        use Halo1ShaderType::{TransparentGeneric as Generic, TransparentWater as Water};
        assert_eq!(transparent_slot(Some(&facts(Generic, true, true, false))), (IMMEDIATE, SortLayer::NORMAL));
        assert_eq!(transparent_slot(Some(&facts(Water, false, false, true))), (IMMEDIATE, SortLayer::NORMAL));
        assert_eq!(transparent_slot(Some(&facts(Generic, false, true, false))), (TRANSPARENT_WATER, DRAW_BEFORE_WATER_LAYER));
        assert_eq!(transparent_slot(Some(&facts(Water, false, false, false))), (TRANSPARENT_WATER, WATER_LAYER));
        assert_eq!(transparent_slot(Some(&facts(Generic, false, false, false))), (TRANSPARENT, SortLayer::NORMAL));
        assert_eq!(transparent_slot(None), (TRANSPARENT, SortLayer::NORMAL));
        assert!(DRAW_BEFORE_WATER_LAYER < WATER_LAYER && WATER_LAYER < SortLayer::NORMAL);
    }

    #[test]
    fn detail_functions_name_their_files() {
        assert_eq!(function_name(Some("double/biased multiply")), "bias_mul");
        assert_eq!(function_name(Some("multiply")), "mul");
        assert_eq!(function_name(Some("double/biased add")), "bias_add");
        assert_eq!(neutral("mul"), [255; 4]);
        assert_ne!(neutral("bias_mul"), [255; 4]);
    }

    fn a10a() -> Option<(TagSource, StructureBspModel, LevelGeometry, LightmapBsp)> {
        let source = crate::app::model_preview::harness::kit::kit_source(blam_tags::game::GameId::HaloCe)?;
        let reader = TagReader::new(&source);
        let tag = reader.load("levels\\a10\\a10a", "scenario_structure_bsp", *b"sbsp").ok()?;
        let (structure, geometry, lightmap) = blam_sim::structures::structures_halo1::structure_bsp_read_halo1(&tag).ok()?;
        Some((source, structure, geometry, lightmap))
    }

    /// With the CE kit: every material of a10a's first BSP builds; every
    /// distinct stage of every pass validates in naga, each pair's inputs
    /// written by its vertex stage; the translated vertex stages' register
    /// array is the block's `c` (the per-draw writes land there). The
    /// control: the OpenGL text of the same lightmap pixel stage is what
    /// naga refuses.
    #[test]
    fn a10a_structure_passes_validate_in_naga() {
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some((source, structure, geometry, lightmap)) = a10a() else {
            eprintln!("a10a_structure_passes_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        // With a fog source every environment also gets the fog pass, whose
        // stages are checked with the rest.
        let fog = Arc::new(CeLevelView::new(Arc::new(blam_sim::scenario::scenario_level_assembly_halo1::Halo1LevelAssembly::default())));
        let mut builder = CeStructureBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &source).expect("a loose kit").with_fog(fog);
        let mut part = CeLevelPart::new();
        ce_bsp_structure(&mut builder, 0, &structure, &geometry, Some(&lightmap), None, &mut part);
        let environments = structure.materials.iter().filter(|m| m.group == Some(u32::from_be_bytes(*b"senv"))).count();
        let fogged = part.structure.iter().filter(|material| material.pass_links().any(|(entry, _)| entry == FOG)).count();
        eprintln!("NOTE a10a: {fogged} of {} built environments carry the fog pass", part.structure.len());
        assert_eq!(fogged, part.structure.len(), "every environment gets the fog pass when the builder has a fog source");
        eprintln!(
            "NOTE a10a: {} materials ({environments} environment): {} built opaque, {} transparent passes, {} meshes, {} instances",
            structure.materials.len(),
            part.structure.len(),
            part.transparent.len(),
            part.scene.meshes.len(),
            part.scene.instances.len()
        );
        for note in &builder.notes {
            eprintln!("NOTE a10a: {note}");
        }
        let mut failures: Vec<String> = builder.notes.clone();
        let mut seen = std::collections::HashSet::new();
        let mut checked = 0;
        for material in &part.structure {
            for (_, linked) in material.pass_links() {
                let c = linked.block.members.iter().find(|member| member.name == "c");
                if !c.is_some_and(|c| c.count > TEXSCALE + 2) {
                    failures.push(format!("{}: no register array `c` past c12 in the block", material.shader));
                }
                for (stage, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
                    if !seen.insert(stage.id()) {
                        continue;
                    }
                    let StageSource::Glsl { source, .. } = &stage.source else { continue };
                    checked += 1;
                    if let Err(why) = naga_check(&source[..], kind) {
                        failures.push(format!("{}: {why}\n{source}", material.shader));
                    }
                }
            }
        }
        eprintln!("NOTE a10a: {checked} distinct structure stages checked in naga");
        assert!(part.structure.len() * 10 >= environments * 9, "at least 90% of the environment materials build");
        let fx = TagReader::new(&source).kit_root().unwrap().join("shaders").join("fx");
        let gl = translate_fx_for(Target::Gl330, "env_lm_normal.psh", "#version 330\n", &[], |name| read_source(&fx, name)).unwrap();
        assert!(naga_check(&gl.entry("pixel_main(i)"), Stage::Pixel).is_err(), "the OpenGL text must be what naga refuses");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// With the CE kit and a GPU: a10a drawn from outside its bounds lays
    /// structure, and the diffuse pass (depth EQUAL against the lightmap
    /// pass's depth, a different vertex stage) changes most of what was
    /// drawn: were the two positions to differ, EQUAL would reject it and
    /// the picture would be the lightmap pass's alone (the control frame,
    /// which leaves the diffuse stage out).
    #[test]
    fn a10a_diffuse_lands_on_the_lightmap_depth() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render::render::run_frame;
        let Some((source, structure, geometry, lightmap)) = a10a() else {
            eprintln!("a10a_diffuse_lands_on_the_lightmap_depth: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("a10a_diffuse_lands_on_the_lightmap_depth") else {
            return;
        };
        let mut builder = CeStructureBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &source).expect("a loose kit");
        let mut part = CeLevelPart::new();
        ce_bsp_structure(&mut builder, 0, &structure, &geometry, Some(&lightmap), None, &mut part);
        let size = [640, 480];
        let view = blam_render::render::render_structure::aim_at_bounds(&part.scene.bounds).view(size);
        let visible = VisibleSet { instances: (0..part.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        part.register(&mut caches.shaders);
        let targets = SceneTargets::new(gpu, size);
        let mut draw = |frame: &FrameDesc| {
            let mut last = None;
            for _ in 0..8 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, &part.scene, &visible, &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some((shot.ldr, shot.stats));
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last.expect("a round")
        };
        let (full, stats) = draw(&part.frame);
        let mut lightmaps_only = part.frame.clone();
        lightmaps_only.stages.retain(|stage| stage.name != "structure diffuse texture");
        let (control, _) = draw(&lightmaps_only);
        eprintln!(
            "NOTE a10a: {} draws, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
            stats.draws, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
        );
        let drawn = control.as_chunks::<4>().0.iter().filter(|pixel| pixel[..3].iter().any(|&c| c > 2)).count();
        let changed = full.as_chunks::<4>().0.iter().zip(control.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 2)).count();
        eprintln!("NOTE a10a: {drawn} pixels drawn by the lightmap pass, {changed} changed by the diffuse pass");
        assert!(stats.pipelines_failed == 0 && stats.errors.is_empty(), "{:?}", stats.errors);
        assert!(drawn > 10_000, "the lightmap pass drew {drawn} pixels");
        assert!(changed * 2 > drawn, "the diffuse pass changed only {changed} of {drawn} drawn pixels: EQUAL depth missed");
    }
}


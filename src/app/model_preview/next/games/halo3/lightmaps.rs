//! Moved to `blam_sim::render::lighting_interface`; its kit tests stay here.

mod tests {
    #[allow(unused_imports)]
    use blam_sim::geometry::geometry_sampling::Sh9Light;
    #[allow(unused_imports)]
    use blam_sim::render::render_objects_static_lighting::ravi_constants;
    #[allow(unused_imports)]
    use blam_tags::math::floating_point_tools::half_to_f32;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_lightmap::{LightmapBsp, LightmapKind, LightmapRecordKind, PerVertexBlock, PerVertexEncoding};

    use blam_sim::render::lighting_interface::*;

    /// Riverworld's per-vertex blocks (its pine trees, roots and rocks are
    /// per-vertex instances: `?tree_pine_*` take blocks 31–46, F8-FOLIAGE).
    /// Term 0 is the probe's constant term, irradiance's mean, which no
    /// channel takes below zero: through the unpack every vertex's term-0
    /// input is non-negative in all three channels. The control: the old
    /// layout's term-0 input (words 3, 4, 5: red terms 0–2, two of them
    /// directional) goes negative on many vertices.
    #[test]
    fn riverworld_per_vertex_term_zero_is_never_negative() {
        let path = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo3).join("levels/multi/riverworld/riverworld.scenario_lightmap_bsp_data");
        if !path.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3_mcc", &path);
            return;
        }
        let tag = blam_tags::TagFile::read(&path).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        let lightmap = blam_sim::scenario::scenario_lightmap::lightmap_bsp_read(&tag, blam_tags::game::GameId::Halo3)
            .unwrap_or_else(|e| panic!("riverworld's Lbsp: {e:?}"));
        let (mut vertices, mut negative, mut old_negative) = (0usize, 0usize, 0usize);
        for block in &lightmap.per_vertex {
            let stride = usize::from(block.stride);
            if block.encoding != PerVertexEncoding::Halo3Halves || stride < 15 {
                continue;
            }
            for v in 0..block.halves.len() / stride {
                let Some(inputs) = per_vertex_attributes(block, v) else { continue };
                vertices += 1;
                negative += usize::from(unpack_per_vertex(inputs[1]).iter().any(|c| *c < -1e-3));
                let word = |k: usize| half_to_f32(block.halves[v * stride + k]);
                old_negative += usize::from([word(3), word(4), word(5)].iter().any(|c| *c < -1e-3));
            }
        }
        println!(
            "riverworld: {} per-vertex blocks, {vertices} vertices; term 0 negative: {negative} (old layout {old_negative})",
            lightmap.per_vertex.len()
        );
        assert!(vertices > 1000, "riverworld's per-vertex instances hold thousands of vertices");
        // A residual after the bake may dip a hair below zero: at most 1%.
        assert!(negative * 100 <= vertices, "term 0 below zero on {negative} of {vertices} vertices");
        assert!(old_negative * 20 > vertices, "the old layout's term 0 must go negative (control): {old_negative} of {vertices}");
    }

    /// Riverworld's waterfall (`vahalla_waterfall.shader`, alpha blend) is
    /// not structure-cluster geometry: it is three instances
    /// (`?vahalla_waterfall`, `?water_falls_river`, `?water_falls_upper`,
    /// instances 68–70, definitions → meshes 31–33) whose `Lbsp` records
    /// name per-vertex blocks 4–6 and no atlas. `select_instance_entry_point`
    /// draws them `static_per_vertex`, so the lightprobe atlas (and its
    /// alpha-0 texels) is never sampled for them.
    ///
    /// The game's bytes: MCC's compiled `riverworld.map` (Oct 30 2014
    /// build) keeps the blocks' lighting as vertex buffers 339–341 and 345
    /// of the lightmap geometry resource (5 × unorm8×4 per vertex). Below
    /// are vertex 0 of buffer 339 (block 4, the waterfall) and of buffer 345
    /// (block 10, an opaque `?wallpiece` instance, the control), read from
    /// that map. Through the PC unpack they agree with what the loose tag's
    /// halves give here, within the tool's 8-bit exponent rounding (the
    /// game's values run ~8% under the halves on both).
    #[test]
    fn riverworld_waterfall_is_lit_per_vertex_as_the_game_is() {
        use blam_sim::scenario::scenario_lightmap::{instance_lighting, lightmap_bsp_read};
        use blam_sim::structures::structures::structure_bsp_read;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo3);
        let lbsp_path = tags.join("levels/multi/riverworld/riverworld.scenario_lightmap_bsp_data");
        let sbsp_path = tags.join("levels/multi/riverworld/riverworld.scenario_structure_bsp");
        if !lbsp_path.is_file() || !sbsp_path.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3_mcc", &lbsp_path);
            return;
        }
        let game = blam_tags::game::GameId::Halo3;
        let read = |p: &std::path::Path| blam_tags::TagFile::read(p).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
        let (sbsp_tag, lbsp_tag) = (read(&sbsp_path), read(&lbsp_path));
        let sbsp = structure_bsp_read(&sbsp_tag, game).expect("riverworld's sbsp");
        let lightmap = lightmap_bsp_read(&lbsp_tag, game).expect("riverworld's Lbsp");
        let geometry = blam_sim::geometry::geometry_definitions::level_geometry_read_with(&sbsp_tag, &sbsp, Some(&lbsp_tag)).expect("riverworld's geometry");

        // The instances whose mesh draws the waterfall material.
        let waterfall = sbsp.materials.iter().position(|m| m.path.ends_with("\\vahalla_waterfall")).expect("the waterfall material") as u16;
        let instances: Vec<usize> = (0..sbsp.instances.len())
            .filter(|&i| {
                let mesh = sbsp.instances[i].definition.and_then(|d| sbsp.definitions.get(d as usize)).and_then(|d| d.mesh);
                mesh.and_then(|m| geometry.meshes.get(m as usize)).is_some_and(|m| m.parts.iter().any(|p| p.material_index == waterfall))
            })
            .collect();
        assert_eq!(instances, vec![68, 69, 70], "the waterfall is these three instances");
        // No cluster mesh draws it.
        for c in &sbsp.clusters {
            let mesh = c.mesh.and_then(|m| geometry.meshes.get(m as usize));
            assert!(!mesh.is_some_and(|m| m.parts.iter().any(|p| p.material_index == waterfall)), "a cluster draws the waterfall");
        }
        for (&i, block) in instances.iter().zip([4u16, 5, 6]) {
            let record = &lightmap.instances[i];
            assert_eq!(record.lightprobe_texture_array_index, -1, "instance {i} has no atlas chart");
            assert_eq!(record.pervertex_block, Some(block), "instance {i}'s per-vertex block");
            assert_eq!(instance_lighting(&sbsp, Some(&lightmap), i), LightmapRecordKind::PerVertex, "instance {i}");
            let mesh = sbsp.instances[i].definition.and_then(|d| sbsp.definitions[d as usize].mesh).unwrap();
            let pv = &lightmap.per_vertex[usize::from(block)];
            assert_eq!(pv.vertex_count(), geometry.meshes[mesh as usize].vertices.len(), "block {block} sized to its mesh");
            // Non-zero light: term 0 (irradiance's mean) positive on average.
            let mut sum = [0.0f32; 3];
            for v in 0..pv.vertex_count() {
                let t0 = unpack_per_vertex(per_vertex_attributes(pv, v).expect("vertex")[1]);
                for (s, t) in sum.iter_mut().zip(t0) {
                    *s += t;
                }
            }
            let mean = sum.map(|s| s / pv.vertex_count() as f32);
            println!("waterfall instance {i}: block {block}, term 0 mean {mean:?}");
            assert!(mean.iter().all(|c| *c > 0.05), "instance {i}'s per-vertex light is not dark: {mean:?}");
        }

        // The game's vertex 0 inputs (intensity, c0_3, c1_1, c1_2, c1_3).
        let game_bytes: [(u16, [[u8; 4]; 5]); 2] = [
            (4, [[0xac, 0xbf, 0xef, 0x78], [0xb5, 0xc6, 0xf8, 0x73], [0x52, 0x3f, 0x10, 0x70], [0xaa, 0xbc, 0xed, 0x74], [0xc3, 0xd1, 0xfa, 0x6f]]),
            (10, [[0xcd, 0xd8, 0xf6, 0x7a], [0xd8, 0xdf, 0xf9, 0x76], [0x9f, 0xbc, 0xeb, 0x62], [0xe6, 0xe9, 0xfd, 0x72], [0xcc, 0xd7, 0xf3, 0x77]]),
        ];
        for (block, inputs) in game_bytes {
            let ours = per_vertex_attributes(&lightmap.per_vertex[usize::from(block)], 0).expect("vertex 0");
            for (k, bytes) in inputs.iter().enumerate() {
                let theirs = unpack_per_vertex(bytes.map(|b| f32::from(b) / 255.0));
                let mine = unpack_per_vertex(ours[k]);
                for (c, (t, m)) in theirs.iter().zip(mine).enumerate() {
                    let tolerance = 0.15 * m.abs() + 2e-3;
                    assert!((t - m).abs() <= tolerance, "block {block} input {k} channel {c}: game {theirs:?}, loose {mine:?}");
                }
            }
        }
    }
}

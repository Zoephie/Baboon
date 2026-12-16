//! Kit tests of `blam_render::render_methods::render_method_submit_halo1::resolve`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::ResolveCaches;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
    #[allow(unused_imports)]
    use blam_sim::render::pass_animation_halo1::CeNumeric;
    #[allow(unused_imports)]
    use blam_sim::render::render_method_resolve_halo1::ModelShaderScales;
    #[allow(unused_imports)]
    use std::sync::Arc;
    use blam_sim::render_methods::render_state_dx9::Dx9Compare;
    use blam_sim::render_methods::render_state_dx9::Dx9Depth;
    use blam_render::rasterizer::dx9::compile_vertex_shaders::Dx9VertexStage;
    use blam_render::render_methods::render_method_submit_halo1::resolve::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use blam_tags::game::GameId;
    use blam_tags::bitmap::SamplerKind;
    use crate::app::model_preview::load::TagReader;

    /// A `shader_model`'s map scales as `shader_model_postprocess` (MCC
    /// 0x5A6250) leaves them: a 0 `map u-scale` takes `map v-scale` (and the
    /// other way round), both 0 are 1; the detail scales are 1 each when 0.
    /// Control: both map scales set are kept as they are.
    #[test]
    fn a_model_shader_s_zero_map_scale_takes_the_other_axis() {
        use blam_tags::{TagFieldData, TagFile};
        let schema = crate::core::bundled::locate_definitions_root().join("haloce_mcc/shader_model.json");
        let scales = |u: f32, v: f32| {
            let mut tag = TagFile::new(&schema).expect("a new shader_model");
            let mut root = tag.root_mut();
            root.field_mut("map u-scale").expect("map u-scale").set(TagFieldData::Real(u)).unwrap();
            root.field_mut("map v-scale").expect("map v-scale").set(TagFieldData::Real(v)).unwrap();
            let read = ModelShaderScales::of(tag.root());
            (read.map, read.detail, read.detail_v)
        };
        assert_eq!(scales(0.0, 6.0), ([6.0, 6.0], 1.0, 1.0));
        assert_eq!(scales(3.0, 0.0), ([3.0, 3.0], 1.0, 1.0));
        assert_eq!(scales(0.0, 0.0).0, [1.0, 1.0]);
        assert_eq!(scales(2.0, 5.0).0, [2.0, 5.0], "control: both set");
    }

    /// With `BLAM_TEST_HCEEK`: a numeric pass splits into a pass per image
    /// of its bitmap, and keeps the bitmap's count, so the next resolve of
    /// a numeric shader reads no tag for it. It used to load the bitmap
    /// again on every resolve.
    #[test]
    fn a_numeric_pass_keeps_its_bitmaps_count() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            return;
        };
        let reader = TagReader::new(&source);
        let map = "weapons\\assault rifle\\fp\\bitmaps\\numbers_plate".to_owned();
        let mut pass = Dx9DrawPass::new(
            Dx9VertexStage::CeTransparent,
            String::new(),
            Dx9Depth {
                compare: Some(Dx9Compare::LessOrEqual),
                write: false,
            },
        );
        pass.numeric = Some(Arc::new(CeNumeric {
            map: map.clone(),
            count: 0,
            limit: 0,
            digit: 0,
            place: 0,
            timer: false,
        }));
        let mut caches = ResolveCaches::default();
        let expanded = expand_ce_digits(&reader, vec![pass], 0, &mut caches);
        let count = caches.ce.image_counts.get(&map).copied();
        assert!(count.is_some_and(|count| count > 1), "{count:?}");
        assert_eq!(Some(expanded.len()), count, "a pass per digit");
        assert!(
            (0..expanded.len())
                .all(|digit| caches.dx9_images.contains_key(&(map.clone(), SamplerKind::Texture2D, digit))),
            "each digit's image is kept"
        );
    }
}


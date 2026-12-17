//! Tests of blam-sim's `render::render_active_camo_halo4` that read through the preview (its kits and
//! reader); they move beside it with the load.

#[cfg(test)]
mod tests {
    use blam_sim::render::render_active_camo_halo4::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;

    /// The kit's curves at full camo (`shadow-camo-shields.md` §2.2): fully
    /// transparent, distortion 0.8914, texture strength 0.2971, the texture on
    /// and scrolling at 0.01 a second; half camo still has its lit base.
    #[test]
    fn the_kits_full_camo_reads_its_curves_straight() {
        let Some(source) = kit_source(GameId::Halo4) else {
            return;
        };
        let camo = H4Camo::read(&crate::app::model_preview::load::TagReader::new(&source))
            .expect("globals' active camo");
        let full = camo.draw(1.0, 100.0);
        assert_eq!(full.factor[0], 1.0);
        assert!((full.factor[1] - 0.8914).abs() < 1e-3, "{full:?}");
        assert_eq!(full.factor[2], -full.factor[1], "Y turned over");
        assert!((full.factor[3] - 0.2971).abs() < 1e-3, "{full:?}");
        assert!(full.textured && !full.has_base);
        assert!((full.transform[2] - 1.0).abs() < 1e-5, "{full:?}");
        // No remap: a tenth reads the curve at a tenth, not at zero.
        let tenth = camo.draw(0.1, 0.0);
        assert!(tenth.factor[0] > 0.3 && tenth.has_base, "{tenth:?}");
        assert_eq!(camo.draw(0.0, 0.0).factor[0], 0.0);
    }
}

//! Tests of blam-sim's `render::render_active_camo_reach` that read through the preview (its kits and
//! reader); they move beside it with the load.

#[cfg(test)]
mod tests {
    use blam_sim::render::render_active_camo_reach::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;

    /// With `BLAM_TEST_HREK`: the kit's curves read, and full camo draws.
    #[test]
    fn the_kits_camo_curves_read() {
        let Some(source) = kit_source(GameId::HaloReach) else {
            return;
        };
        let camo = ReachCamo::read(&crate::app::model_preview::load::TagReader::new(&source))
            .expect("globals' active camo");
        let full = camo.draw(1.0);
        eprintln!("NOTE full camo {full:?}, half {:?}", camo.draw(0.5));
        assert!(full.factor[1] > 0.0, "it distorts");
    }
}

//! Halo 2's object materials on the wgpu renderer are blam-render's
//! (`render_methods::render_method_submit_halo2`); the kit test reads
//! through the preview's kit harness.

#[cfg(test)]
mod kit_tests {
    use blam_render::render_methods::render_method_submit_halo2::stored_texels;

    /// With the Halo 2 kit: a signed bump map's texels read signed, as MCC
    /// creates them; a colour map stays linear.
    #[test]
    fn kit_signed_bumps_read_signed() {
        use blam_sim::bitmaps::bitmap_images::ImageTexels;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_signed_bumps_read_signed: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let image = |path: &str| blam_sim::bitmaps::bitmap_images::decode_game_image(&reader, path, blam_tags::bitmap::SamplerKind::Texture2D, 0).unwrap_or_else(|| panic!("{path} decodes"));
        // `park_pond`'s bump (`water_mip`, v8u8): signed, as MCC creates it.
        assert_eq!(stored_texels(&image("scenarios\\bitmaps\\water\\water_mip")), ImageTexels::Signed);
        // The control: a colour map stays linear.
        assert_eq!(stored_texels(&image("scenarios\\bitmaps\\multi\\cyclotron\\water_reflection")), ImageTexels::Linear);
    }
}

//! Reach's analytical light gel: a sky light's cloud shadow, its textures
//! for the GPU; which sky a light reads and `p_analytical_gel_xform` are the
//! engine's (`blam_sim::render::lighting_interface_reach::{gel_sky, gel_xform}`).

use std::sync::Arc;

use crate::app::model_preview::next::scene::material::MaterialTexture;

/// A level's gel: each scenario sky's cloud texture and `skies[0]`'s
/// cloud scale, speed and direction (degrees).
#[derive(Clone, Default)]
pub struct ReachGel {
    pub textures: Vec<Option<MaterialTexture>>,
    pub scale: f32,
    pub speed: f32,
    pub direction: f32,
}

impl std::fmt::Debug for ReachGel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReachGel")
            .field("textures", &self.textures.iter().map(Option::is_some).collect::<Vec<_>>())
            .field("scale", &self.scale)
            .field("speed", &self.speed)
            .field("direction", &self.direction)
            .finish()
    }
}

impl ReachGel {
    /// The gel texture a light of sky `sky` binds, if that sky has one.
    pub fn texture(&self, sky: u8) -> Option<&MaterialTexture> {
        self.textures.get(usize::from(sky)).and_then(Option::as_ref)
    }
}

/// The level's gel from its scenario's `skies`: each sky's `cloud texture`
/// (image 0, wrapped, trilinear), `skies[0]`'s scale, speed, direction
/// (scale 1, speed 0, direction 0 without skies).
pub fn reach_gel_load(source: &crate::core::source::TagSource, scenario: &blam_tags::TagFile, warnings: &mut Vec<String>) -> Arc<ReachGel> {
    use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
    use blam_tags::bitmap::SamplerKind;
    let root = scenario.root();
    let mut out = ReachGel { scale: 1.0, ..ReachGel::default() };
    let Some(skies) = root.field("skies").and_then(|f| f.as_block()) else { return Arc::new(out) };
    let reader = crate::app::model_preview::load::TagReader::new(source);
    for (k, sky) in skies.iter().enumerate() {
        if k == 0 {
            out.scale = sky.read_real("cloud scale").unwrap_or(0.0);
            out.speed = sky.read_real("cloud speed").unwrap_or(0.0);
            out.direction = sky.read_real("cloud direction").unwrap_or(0.0);
        }
        let texture = sky.read_tag_ref_with_group("cloud texture").map(|(_, path)| path).filter(|p| !p.is_empty()).and_then(|path| {
            let path = path.strip_suffix(".bitmap").unwrap_or(&path).to_owned();
            match read_gen3_bitmap(&reader, &path, 0, SamplerKind::Texture2D) {
                Some((image, _, _)) => Some(crate::app::model_preview::next::games::halo2::materials::image_texture(
                    &image,
                    blam_shade::interface::TextureKind::D2,
                    crate::app::model_preview::next::gpu::SamplerState::wrap(),
                )),
                None => {
                    warnings.push(format!("sky {k}: cloud texture {path} did not decode"));
                    None
                }
            }
        });
        out.textures.push(texture);
    }
    Arc::new(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the Reach kit: m50's sky names a cloud texture, which decodes
    /// (the gel its sky lights bind); forge_halo's names none, so its
    /// draws keep the white default (the control).
    #[test]
    fn m50_has_a_cloud_gel_and_forge_halo_none() {
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = crate::core::source::TagSource::LooseFolder { root: tags.clone(), game: Some(GameId::HaloReach), definitions_root: definitions.clone() };
        let provider = crate::core::source::store::loose_tags(&tags, GameId::HaloReach, &definitions);
        let load = |scenario: &str| -> Option<Arc<ReachGel>> {
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
                return None;
            }
            let tag = provider.read_tag("scenario", scenario).expect(scenario);
            let mut warnings = Vec::new();
            let gel = reach_gel_load(&source, &tag, &mut warnings);
            println!("{scenario}: {gel:?} {warnings:?}");
            assert!(warnings.is_empty(), "{scenario}: {warnings:?}");
            Some(gel)
        };
        let Some(m50) = load("levels\\solo\\m50\\m50") else { return };
        assert!(m50.textures.iter().any(Option::is_some), "m50's sky has a cloud texture");
        let Some(forge) = load("levels\\multi\\forge_halo\\forge_halo") else { return };
        assert!(forge.textures.iter().all(Option::is_none), "control: forge_halo's skies name no cloud texture");
    }
}

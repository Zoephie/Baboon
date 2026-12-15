//! Reach's analytical light gel: a sky light's cloud shadow
//! (todo/scenario-preview/briefs/notes-f15-chmt.md, "p_analytical_gel_xform").
//!
//! MCC haloreach.dll `set_lightmap_analytical_light_constants`
//! (`sub_1802924BC`, read as disassembly; X360 names): for a sky light
//! (`id & 0xFFBEEF00 == 0xFFBEEF00`) whose gel is bound
//! (`update_current_gel_texture`, `sub_1802923F4`: scenario
//! `skies[(u8)id % count].cloud texture` on sampler 9, wrapped), the
//! constant `p_analytical_gel_xform` (`0x560007`, three rows) projects a
//! world point along the light onto the ground plane and scrolls it:
//! row0 `(s, 0, −s·dx/dz, s·t·cos θ)`, row1 `(0, s, −s·dy/dz, s·t·sin θ)`,
//! row2 `(0, 0, 0, 1)` with `s = 1/max(1, cloud scale)`, `t = time × cloud
//! speed`, `θ` the cloud direction in degrees, all three from `skies[0]`
//! whichever sky the texture is. The shader samples the gel at `l.xy /
//! l.z`; with no gel the game binds white (no clouds).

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

/// The sky whose gel an analytical light id reads: `(u8)id % count` for a
/// sky id, `None` for an `stli` light, none at all, or no skies.
pub fn gel_sky(id: i32, sky_count: usize) -> Option<u8> {
    let id = id as u32;
    (sky_count > 0 && id & 0xFFBE_EF00 == 0xFFBE_EF00).then(|| ((id & 0xFF) as usize % sky_count) as u8)
}

/// `p_analytical_gel_xform` for a light of direction `d` at `time`
/// seconds (module doc).
pub fn gel_xform(scale: f32, speed: f32, direction_degrees: f32, d: [f32; 3], time: f32) -> [[f32; 4]; 3] {
    let s = 1.0 / scale.max(1.0);
    let t = time * speed;
    let theta = direction_degrees * 0.017_453_292;
    let iz = if d[2].abs() > 0.000_1 {
        1.0 / d[2]
    } else if d[2] == 0.0 {
        0.0
    } else {
        d[2].signum() * 10_000.0
    };
    [[s, 0.0, -s * d[0] * iz, s * t * theta.cos()], [0.0, s, -s * d[1] * iz, s * t * theta.sin()], [0.0, 0.0, 0.0, 1.0]]
}

/// The level's gel from its scenario's `skies`: each sky's `cloud texture`
/// (image 0, wrapped, trilinear), `skies[0]`'s scale, speed, direction
/// (scale 1, speed 0, direction 0 without skies).
pub fn reach_gel_load(source: &crate::core::source::TagSource, scenario: &blam_tags::TagFile, warnings: &mut Vec<String>) -> Arc<ReachGel> {
    use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
    use crate::core::shader_translate::SamplerKind;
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
                    crate::core::shader_interface::TextureKind::D2,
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

    #[test]
    fn only_sky_lights_read_a_gel() {
        assert_eq!(gel_sky(0xFFBE_EF00u32 as i32, 2), Some(0));
        assert_eq!(gel_sky(0xFFBE_EF03u32 as i32, 2), Some(1), "the byte modulo the sky count");
        assert_eq!(gel_sky(0xFFBE_EFFFu32 as i32, 2), Some(1), "no default sky: 255 % count");
        assert_eq!(gel_sky(0x1234, 2), None, "control: an stli light");
        assert_eq!(gel_sky(0, 2), None);
        assert_eq!(gel_sky(0xFFBE_EF00u32 as i32, 0), None);
    }

    /// A point on the ground directly under the light's ray maps to its own
    /// `x, y` scaled; a point up the ray maps to the same spot; the scroll
    /// moves along the cloud direction.
    #[test]
    fn the_gel_projects_along_the_light() {
        let d = [0.6, 0.0, 0.8];
        let m = gel_xform(4.0, 0.0, 0.0, d, 0.0);
        let at = |p: [f32; 3]| [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]);
        let ground = at([8.0, 4.0, 0.0]);
        assert_eq!(ground, [2.0, 1.0, 1.0]);
        let up = at([8.0 + 0.6 * 5.0, 4.0, 0.8 * 5.0]);
        assert!((up[0] - 2.0).abs() < 1e-5 && (up[1] - 1.0).abs() < 1e-5, "{up:?}");
        let moving = gel_xform(1.0, 2.0, 90.0, d, 3.0);
        assert!(moving[0][3].abs() < 1e-5 && (moving[1][3] - 6.0).abs() < 1e-4, "{moving:?}");
        assert_eq!(gel_xform(0.5, 0.0, 0.0, d, 0.0)[0][0], 1.0, "scale is floored at 1");
    }

    /// With the Reach kit: m50's sky names a cloud texture, which decodes
    /// (the gel its sky lights bind); forge_halo's names none, so its
    /// draws keep the white default (the control).
    #[test]
    fn m50_has_a_cloud_gel_and_forge_halo_none() {
        use blam_sim::tag_files::TagProvider;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = crate::core::source::TagSource::LooseFolder { root: tags.clone(), game: Some(GameId::HaloReach), definitions_root: definitions.clone() };
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::HaloReach, &definitions);
        let mut load = |scenario: &str| -> Option<Arc<ReachGel>> {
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

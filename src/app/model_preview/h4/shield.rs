//! Halo 4's shield impact: the `shield_impact` an object's damage sections
//! give it, drawn through `rasterizer_globals`' explicit shader 61 (`c_render_shield::render_object_internal`,
//! X360 0x83AE5FD8, MCC 0x1408EE840). The tag reads as Reach's does by name,
//! and the section is chosen as Reach chooses it; what differs is the shader,
//! which applies its own exposure, and `shield_vitality`, which the game takes
//! from the shield's damage section. See
//! `docs/h4-preview-research/shadow-camo-shields.md` §3.

use crate::app::model_preview::load::TagReader;
use std::sync::Arc;

use blam_tags::TagFile;

use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::render_methods::render_method_types::Gen3Texture;
use crate::app::model_preview::gen3::shield::{OSCILLATION, PLASMA, ShieldSettings, ShieldValues, shield_impact_path};

/// The shield's settings and its textures under Halo 4's names (the wgpu
/// draw translates explicit shader 61 itself, `next::games::halo4::object_shield`).
#[derive(Debug)]
pub(crate) struct H4Shield {
    pub(crate) settings: ShieldSettings,
    pub(crate) textures: Vec<Gen3Texture>,
}

impl H4Shield {
    /// The constants `render_object_callback` submits at shield damage
    /// `damage`, with no hit landed: `shield_vitality` is the shield
    /// section's own, full at rest.
    pub(crate) fn values(
        &self,
        damage: f32,
        time: f32,
        values: Option<&FunctionValues>,
        center: [f32; 3],
    ) -> ShieldValues {
        let state = self
            .settings
            .state(damage, time, values)
            .with_vitality(1.0);
        self.settings.values(&state, center)
    }
}

/// The model's shield, if it has one.
pub(crate) fn read_h4_shield(reader: &TagReader, model: &TagFile) -> Option<Arc<H4Shield>> {
    read_h4_shield_at(reader, &shield_impact_path(model)?)
}

/// The `shield_impact` at `path`, as [`read_h4_shield`] reads
/// a model's (a level effect's `shit` part names its own).
pub(crate) fn read_h4_shield_at(reader: &TagReader, path: &str) -> Option<Arc<H4Shield>> {
    let settings = ShieldSettings::read(reader, path)?;
    let rename = |name: &str| {
        match name {
            name if name == PLASMA[0] => "shield_impact_noise_texture1_texture",
            name if name == PLASMA[1] => "shield_impact_noise_texture2_texture",
            name if name == OSCILLATION[0] => "vs_shield_impact_noise_texture1_texture",
            name if name == OSCILLATION[1] => "vs_shield_impact_noise_texture2_texture",
            other => other,
        }
        .to_owned()
    };
    let textures = settings
        .textures
        .iter()
        .map(|texture| Gen3Texture {
            uniform: rename(&texture.uniform),
            image: Arc::clone(&texture.image),
            texels: texture.texels,
            mips: texture.mips.clone(),
            sampler: texture.sampler,
            frames: Vec::new(),
            lod_bias: texture.lod_bias,
        })
        .collect();
    Some(Arc::new(H4Shield {
        settings,
        textures,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::export::load_referenced_tag_from_source;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use crate::core::source::TagSource;

    fn model(source: &TagSource, path: &str) -> TagFile {
        load_referenced_tag_from_source(source, path, "model", *b"hlmt").unwrap()
    }

    /// The Chief and the Elite take their live `shield` sections' impacts,
    /// past the Elite's armour lock and engineer sections that start
    /// inactive; neither shows at rest, and both show once hit. A Grunt has
    /// no shield.
    #[test]
    fn the_kits_bipeds_take_their_live_shield() {
        let Some(source) = kit_source(GameId::Halo4) else {
            return;
        };
        let chief = model(
            &source,
            "objects\\characters\\storm_masterchief\\storm_masterchief",
        );
        assert_eq!(
            shield_impact_path(&chief).as_deref(),
            Some("fx\\reach\\shield_impacts\\spartan_3p")
        );
        let elite = model(
            &source,
            "objects\\characters\\storm_elite_ai\\storm_elite_ai",
        );
        assert_eq!(
            shield_impact_path(&elite).as_deref(),
            Some("fx\\reach\\shield_impacts\\elite_3p")
        );
        let grunt = model(&source, "objects\\characters\\storm_grunt\\storm_grunt");
        assert_eq!(shield_impact_path(&grunt), None);
        let shield = read_h4_shield(
            &crate::app::model_preview::load::TagReader::new(&source),
            &chief,
        )
        .expect("the Chief's shield");
        assert!(!shield.settings.showing(0.0));
        assert!(shield.settings.showing(0.5));
        assert_eq!(shield.textures.len(), 4);
        assert!(
            shield
                .textures
                .iter()
                .any(|texture| texture.uniform == "vs_shield_impact_noise_texture1_texture")
        );
        // `shield_vitality` reads full: the edge glow's intensity is on it.
        let values = shield.values(1.0, 0.5, None, [0.0; 3]);
        let (_, edge_glow) = values
            .iter()
            .find(|(name, _)| *name == "edge_glow")
            .expect("the edge glow");
        assert!(
            edge_glow[..3].iter().any(|channel| *channel > 0.0),
            "{edge_glow:?}"
        );
    }
}

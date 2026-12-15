//! Halo 4's light volumes, which it draws through their material from each
//! profile's packed state: `light_volume_update.fx`'s outputs worked out
//! over the shared layout a frame at a time.

use blam_sim::render::render_view::ViewFrame;
use blam_sim::objects::object_functions::FunctionValues;
use crate::app::model_preview::gen3::effects::light_volumes::{
    Gen3LightVolumeAt, Gen3VolumeInput, VolumeLayout, percentile,
};
use crate::app::model_preview::gen3::effects::light_volumes::{
    Gen3VolumeDefinition, read_material_definition,
};
use crate::app::model_preview::h4::materials::{H4EffectMaterial, resolve_h4_effect_material};
use crate::app::model_preview::load::TagReader;
use super::particles::{f32_to_f16, pack_argb8};
use blam_tags::TagStruct;

/// `c_light_volume_definition::postprocess_block_proc` (MCC 0x1403ABF50):
/// Reach's, through the `actual material`, and never precompiled, which MCC
/// clears every time and could not draw ("not implemented for D3D11").
pub(in crate::app::model_preview) fn read_h4_definition(
    loader: &blam_sim::tag_files::tag_loader::TagLoader,
    element: TagStruct<'_>,
) -> Option<Gen3VolumeDefinition> {
    // The material resolves through the preview's own reader (its resolve
    // caches); the simulation hands it back as the loader it holds.
    let reader = TagReader::of(loader);
    let material =
        blam_tags::material::Material::from_struct(&element.descend("actual material?")?);
    let resolved = resolve_h4_effect_material(reader, &material, "light_volume")
        .map_err(|error| reader.note(format!("Halo 4 light volume material not drawn: {error}")))
        .ok()?;
    let appearance = element.read_int_any("appearance flags").unwrap_or(0) as u32;
    let sort_layer = blam_sim::render::render_quads::held_sort_layer(material.sort_layer);
    read_material_definition(element, sort_layer, (Box::new(resolved), appearance))
}

/// What a light volume is to Halo 4's drawing: its material, and its frame's
/// packed profile states.
pub(crate) trait H4LightVolume {
    /// Halo 4's material, when it is Halo 4's.
    fn h4_material(&self) -> Option<&H4EffectMaterial>;

    /// Halo 4's draw this frame: `SetMaterialState`'s overall state and,
    /// for each profile, the state `light_volume_update.fx` writes, packed.
    fn h4_draw(
        &self,
        values: Option<&FunctionValues>,
        bones: Option<&[[f32; 4]]>,
        view: &ViewFrame,
        time: f32,
        onset: f32,
    ) -> Option<H4VolumeDraw>;

    /// [`Self::h4_draw`] with `appearance flags` of `appearance`.
    fn h4_frame(
        &self,
        appearance: u32,
        values: Option<&FunctionValues>,
        bones: Option<&[[f32; 4]]>,
        view: &ViewFrame,
        time: f32,
        onset: f32,
    ) -> Option<H4VolumeDraw>;
}

/// `light_volume_state_input_enum`'s order, the order of
/// `LightVolumeOverallState.inputs`; `allocate_random_seed` leaves nothing
/// reading `random`.
pub(in crate::app::model_preview) const H4_STATE_ORDER: [Gen3VolumeInput; 10] = [
    Gen3VolumeInput::Percentile,
    Gen3VolumeInput::GameTime,
    Gen3VolumeInput::Age,
    Gen3VolumeInput::Random,
    Gen3VolumeInput::Seed(0),
    Gen3VolumeInput::Seed(1),
    Gen3VolumeInput::Lod,
    Gen3VolumeInput::EffectA,
    Gen3VolumeInput::EffectB,
    Gen3VolumeInput::Invalid,
];

/// `ProfileMemexportedState`, as `light_volume_main` writes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct H4ProfileState {
    pub(in crate::app::model_preview) position: [f32; 3],
    pub(in crate::app::model_preview) percentile: f32,
    /// Unclamped; the packing saturates it.
    pub(in crate::app::model_preview) color: [f32; 4],
    pub(in crate::app::model_preview) thickness: f32,
    pub(in crate::app::model_preview) intensity: f32,
}

/// `WriteProfileMemexportedState`: `RawProfileState`'s eight words, the
/// thickness and intensity as halves, the colour as ARGB8, the pad 0.
pub(in crate::app::model_preview) fn pack_profile_state(state: &H4ProfileState) -> [u32; 8] {
    let [x, y, z] = state.position.map(f32::to_bits);
    let misc = f32_to_f16(state.thickness) | (f32_to_f16(state.intensity) << 16);
    [
        x,
        y,
        z,
        state.percentile.to_bits(),
        misc,
        pack_argb8(state.color),
        0,
        0,
    ]
}

/// One Halo 4 volume's frame: `LightVolumeOverallState` and its profiles'
/// packed states, in row order.
#[derive(Debug, Clone)]
pub(crate) struct H4VolumeDraw {
    pub(crate) appearance: f32,
    pub(crate) brightness_ratio: f32,
    pub(crate) offset: f32,
    /// `numProfiles`: `length × density`, whole or not.
    pub(crate) profiles: f32,
    /// `profileDistance`.
    pub(crate) distance: f32,
    /// `profileLength`.
    pub(crate) side_length: f32,
    pub(crate) origin: [f32; 3],
    pub(crate) direction: [f32; 3],
    pub(crate) inputs: [f32; 10],
    pub(crate) states: Vec<[u32; 8]>,
}

impl H4LightVolume for Gen3LightVolumeAt {
    fn h4_material(&self) -> Option<&H4EffectMaterial> {
        self.effect_material()
    }

    fn h4_draw(
        &self,
        values: Option<&FunctionValues>,
        bones: Option<&[[f32; 4]]>,
        view: &ViewFrame,
        time: f32,
        onset: f32,
    ) -> Option<H4VolumeDraw> {
        let (_, appearance) = self.definition.effect_material.as_ref()?;
        self.h4_frame(*appearance, values, bones, view, time, onset)
    }

    fn h4_frame(
        &self,
        appearance: u32,
        values: Option<&FunctionValues>,
        bones: Option<&[[f32; 4]]>,
        view: &ViewFrame,
        time: f32,
        onset: f32,
    ) -> Option<H4VolumeDraw> {
        let volume = &*self.definition;
        let VolumeLayout {
            mut state,
            origin,
            direction,
            count,
            profiles,
            distance,
            offset,
            side_length,
        } = self.layout(values, bones, view, time, onset)?;
        if count <= 0 {
            return None;
        }
        // `inputs[]`: every state but the profile's own place, which the
        // update reads from the profile.
        let inputs = H4_STATE_ORDER.map(|input| match input {
            Gen3VolumeInput::Percentile => 0.0,
            other => other.of(&state),
        });
        let states = (0..count)
            .map(|index| {
                state.percentile = percentile(index, profiles);
                let along = offset + distance * index as f32;
                let position: [f32; 3] =
                    std::array::from_fn(|axis| origin[axis] + direction[axis] * along);
                let [red, green, blue] = volume.color.color(&state);
                pack_profile_state(&H4ProfileState {
                    position,
                    percentile: state.percentile,
                    color: [red, green, blue, volume.alpha.scalar(&state)],
                    thickness: volume.thickness.scalar(&state),
                    intensity: volume.intensity.scalar(&state),
                })
            })
            .collect();
        Some(H4VolumeDraw {
            appearance: appearance as f32,
            brightness_ratio: volume.brightness_ratio,
            offset,
            profiles,
            distance,
            side_length,
            origin,
            direction,
            inputs,
            states,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::tag_files::tag_fields::elements;
    use crate::app::model_preview::gen3::effects::light_volumes::read_definition;
    use crate::app::model_preview::gen3::effects::light_volumes::tests::{
        at, definition, fixed, has_no_reach_parts, own_row, reading, view,
    };
    use crate::app::model_preview::harness::kit::{kit_source, tags_under};
    use crate::app::export::load_referenced_tag_from_source;
    use crate::core::game::GameId;

    /// Halo 4's frame: profiles placed along the direction from the offset a
    /// spacing apart, each with its own place, and the overall state the
    /// whole product of length and density, the LOD amount in state 6.
    #[test]
    fn a_halo_4_frame_places_its_profiles_and_fills_its_inputs() {
        let color = reading(Gen3VolumeInput::Percentile, 0.0, 1.0);
        let base = own_row(fixed(3.5), fixed(0.5), fixed(2.0), color);
        assert!(
            at(definition(true, fixed(1.0)))
                .h4_draw(None, None, &view(10.0), 0.5, 0.0)
                .is_none(),
            "not Halo 4's"
        );
        let volume = at(base);
        let draw = volume
            .h4_frame(3, None, None, &view(10.0), 0.5, 0.0)
            .expect("a frame");
        // 3.5 × 2 = 7 profiles, 0.5 apart.
        assert_eq!(draw.profiles, 7.0);
        assert_eq!(draw.distance, 0.5);
        assert_eq!(draw.states.len(), 7);
        assert_eq!(draw.appearance, 3.0);
        let x = |words: &[u32; 8]| f32::from_bits(words[0]);
        assert_eq!(x(&draw.states[0]), 0.5);
        assert_eq!(x(&draw.states[6]), 0.5 + 0.5 * 6.0);
        let place = |words: &[u32; 8]| f32::from_bits(words[3]);
        assert_eq!(place(&draw.states[0]), 0.0);
        assert_eq!(place(&draw.states[6]), 1.0);
        // The colour reads the place: red rises along the row.
        let red = |words: &[u32; 8]| (words[5] >> 16) & 0xFF;
        assert!(red(&draw.states[6]) > red(&draw.states[0]));
        assert_eq!(draw.inputs[0], 0.0, "the place is the profile's");
        assert_eq!(draw.inputs[6], 1.0, "no lod enabled: the full amount");
        assert_eq!(draw.inputs[7], 1.0, "no scale named: effect a is 1");
    }

    /// With `BLAM_TEST_H4EK`: Halo 4's volumes draw through their
    /// material's `light_volume` pass and sort by its layer, with none of
    /// Reach's map, disc or baked rows.
    #[test]
    fn kit_halo_4_volumes_draw_through_their_material() {
        let Some(source) = kit_source(GameId::Halo4) else {
            return;
        };
        let crate::core::source::TagSource::LooseFolder { root, .. } = &source else {
            unreachable!("a kit is a loose folder")
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let path = "objects\\vehicles\\covenant\\turrets\\plasma_turret\\fx\\tripod_light_volume";
        let tag =
            load_referenced_tag_from_source(&source, path, "light_volume_system", *b"ltvl").expect(path);
        let volume = read_definition(&reader, elements(tag.root(), "light_volumes")[0]).expect(path);
        let (material, _) = volume.effect_material.as_ref().expect("a material");
        let material = (**material)
            .of::<H4EffectMaterial>()
            .expect("Halo 4's material");
        // Its pass reflects the state buffer the wgpu volume draw fills
        // (`next::games::halo4::object_strips`, `StripKind::buffer`) and the
        // overall state it writes member by member. The control: a tracer's
        // buffer, which a volume's pass does not read, is not there.
        use blam_shade::hlsl::parse::TextureKind;
        let reads_buffer = |name: &str| material.pass.textures.iter().any(|(texture, kind)| texture == name && *kind == TextureKind::Bytes);
        assert!(reads_buffer("vs_light_volume_state_buffer"), "{:?}", material.pass.textures);
        assert!(!reads_buffer("vs_tracer_profile_state_buffer"), "control: {:?}", material.pass.textures);
        assert!(material.pass.uniforms.iter().any(|(uniform, _)| uniform == "vs_lightVolumeOverallState"), "{:?}", material.pass.uniforms);
        assert!(has_no_reach_parts(&volume));
        let draw = at(volume)
            .h4_draw(None, None, &view(2.0), 0.5, 0.0)
            .expect("it draws at rest");
        assert!(!draw.states.is_empty());
        // Every volume in the kit reads onto its material.
        let mut failures = Vec::new();
        let mut read = 0;
        for relative in tags_under(root, root, "light_volume_system") {
            let tag =
                load_referenced_tag_from_source(&source, &relative, "light_volume_system", *b"ltvl")
                    .unwrap();
            for element in elements(tag.root(), "light_volumes") {
                match read_definition(&reader, element) {
                    Some(volume) if volume.effect_material.is_some() => read += 1,
                    _ => failures.push(relative.clone()),
                }
            }
        }
        eprintln!(
            "NOTE KIT {read} Halo 4 volumes read, {} failed: {failures:?}",
            failures.len()
        );
        assert!(failures.is_empty());
        assert!(read > 150, "volumes read: {read}");
    }

    /// `WriteProfileMemexportedState`: the position and percentile as they
    /// are, thickness and intensity as halves, the colour saturated into
    /// ARGB8 (`PackARGB8`), which an intensity over 1 survives.
    #[test]
    fn a_profile_packs_as_the_update_writes_it() {
        let state = H4ProfileState {
            position: [1.0, -2.0, 3.5],
            percentile: 0.25,
            color: [2.0, 0.5, -1.0, 1.0],
            thickness: 0.5,
            intensity: 3.0,
        };
        let words = pack_profile_state(&state);
        assert_eq!(words[..4], [1.0f32, -2.0, 3.5, 0.25].map(f32::to_bits));
        // Half 0.5 is 0x3800, half 3 is 0x4200.
        assert_eq!(words[4], 0x3800 | (0x4200 << 16));
        // Red saturates to 255, blue to 0; green truncates 127.5 to 127.
        assert_eq!(words[5], (255 << 24) | (255 << 16) | (127 << 8));
        assert_eq!(words[6..], [0, 0]);
        let dimmer = pack_profile_state(&H4ProfileState {
            intensity: 1.0,
            ..state
        });
        assert_ne!(
            dimmer[4], words[4],
            "intensity rides in the halves, not the colour"
        );
        assert_eq!(dimmer[5], words[5]);
    }
}

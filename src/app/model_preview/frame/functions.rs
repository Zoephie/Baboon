//! The function inputs and values a frame reads: the sliders, the attached objects' values and whether anything moves.

#[cfg(test)]
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::model_features::paths;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use crate::app::model_preview::load::{own_shield_gates, own_state_moves};
use blam_render::render_methods::render_method_submit::ResolvedMaterial;
use crate::app::model_preview::data::ModelPreviewData;

/// Where the names the panel's sliders offer come from, after the Halo 2
/// passes' own and before the shield's gate, in the order the panel lists them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app::model_preview) enum SliderSource {
    /// The preview feature at this path.
    Feature(&'static str),
    /// The gen3 and Halo 4 materials' animated parameters and submit inputs,
    /// a hologram's screen materials' with them.
    Gen3Materials,
}

pub(in crate::app::model_preview) const SLIDER_SOURCES: [SliderSource; 20] = [
    SliderSource::Feature(paths::H2_FLARES),
    SliderSource::Gen3Materials,
    SliderSource::Feature(paths::H3_LIGHTS),
    SliderSource::Feature(paths::REACH_LIGHTS),
    SliderSource::Feature(paths::REACH_CHEAP_LIGHTS),
    SliderSource::Feature(paths::H4_LIGHTS),
    SliderSource::Feature(paths::H4_CHEAP_LIGHTS),
    SliderSource::Feature(paths::H4_FLARES),
    SliderSource::Feature(paths::GEN3_FLARES),
    SliderSource::Feature(paths::GEN3_LIGHT_VOLUMES),
    SliderSource::Feature(paths::H4_TRACERS),
    SliderSource::Feature(paths::PARTICLES),
    SliderSource::Feature(paths::GEN3_STRIPS),
    SliderSource::Feature(paths::GEN3_CHEAP_EMITTERS),
    SliderSource::Feature(paths::GEN3_SCREEN_EFFECTS),
    SliderSource::Feature(paths::H2_POINT_LIGHTS),
    SliderSource::Feature(paths::H2_GEL_LIGHTS),
    SliderSource::Feature(paths::H2_LIGHT_VOLUMES),
    SliderSource::Feature(paths::H2_CONTRAILS),
    SliderSource::Feature(paths::H2_LIQUIDS),
];

/// The names the shaders, lights and effects of `object` read, besides what
/// its functions import: 0 for the opened object, or an attached one's owner.
/// Found once for the preview and its textures, which they depend on alone:
/// every paint asks for them, and finding them walks every feature.
pub(in crate::app::model_preview) fn shader_input_names(
    data: &ModelPreviewData,
    object: u8,
) -> std::sync::Arc<[String]> {
    data.shader_inputs
        .get_or_find(data, object, || find_shader_input_names(data, object).into())
}

/// [`shader_input_names`], found afresh.
fn find_shader_input_names(data: &ModelPreviewData, object: u8) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let textures = data.textures.iter().flat_map(|textures| textures.iter());
    let owned: Vec<&ResolvedMaterial> = data
        .model
        .materials
        .iter()
        .zip(textures)
        .filter(|(material, _)| material.object == object)
        .map(|(_, texture)| texture)
        .collect();
    let passes = owned
        .iter()
        .flat_map(|texture| texture.dx9_layers.iter().flatten());
    let gen3 = owned
        .iter()
        .filter_map(|texture| texture.gen3.as_ref())
        .flat_map(|material| &material.animations);
    let gen3 = gen3.flat_map(|animation| [animation.input.as_str(), animation.range.as_str()]);
    let extensions = owned
        .iter()
        .filter_map(|texture| texture.gen3.as_ref())
        .filter_map(|material| material.extension());
    // What draws after a material reads its object's functions too, as a
    // hologram's screen materials do.
    let after: Vec<&str> = extensions
        .clone()
        .flat_map(|extension| extension.after_inputs())
        .collect();
    let materials: Vec<&str> = gen3
        .chain(extensions.flat_map(|extension| extension.inputs()))
        .chain(after)
        .filter(|name| !name.is_empty())
        .collect();
    let mut sourced: Vec<String> = Vec::new();
    for source in SLIDER_SOURCES {
        match source {
            SliderSource::Feature(path) => {
                sourced.extend(data.model.feature_inputs(path, object))
            }
            SliderSource::Gen3Materials => {
                sourced.extend(materials.iter().map(|name| (*name).to_owned()))
            }
        }
    }
    // Halo 2 Sapien gates the shield overlay on this itself (MCC `0x81D150`:
    // `0x81D54E` shield damaged, `0x81D5B3` overshield).
    let gen3_shield = owned
        .iter()
        .filter_map(|texture| texture.gen3.as_ref())
        .any(|gen3| gen3.shield.is_some());
    let shield = data
        .model
        .materials
        .iter()
        .any(|m| m.object == object && m.shield_layer() == Some(Dx9Layer::ShieldDamaged));
    let own_shield = object == 0 && own_shield_gates(data);
    let gate = (shield || gen3_shield || own_shield).then_some("current_shield_damage");
    // Halo 2 draws its overshield layer only while this is above 0, and no
    // Halo 2 object's functions name it, so it is offered here or never.
    let overshield = data
        .model
        .materials
        .iter()
        .any(|m| m.object == object && m.shield_layer() == Some(Dx9Layer::Overshield));
    let gate = gate
        .into_iter()
        .chain((gen3_shield || overshield).then_some(blam_sim::objects::damage_reach::OVERSHIELD));
    let sourced = sourced.iter().map(String::as_str);
    let mut seen = std::collections::HashSet::new();
    for name in passes
        .flat_map(|pass| pass.function_inputs())
        .chain(sourced)
        .chain(gate)
    {
        if seen.insert(name) {
            names.push(name.to_owned());
        }
    }
    names
}

/// Every name an opened object answers to.
/// The panel's inputs with the shield's state `time` into the object's last
/// play of its shield effects written over them, where it has one
/// (`functions::shield`); none where nothing runs its shield.
pub(in crate::app::model_preview) fn shield_inputs(
    data: &ModelPreviewData,
    state: &crate::app::model_preview::state::ModelPreviewState,
    time: f32,
) -> Option<blam_sim::objects::object_functions::FunctionInputs> {
    let rules = data.shield.as_ref()?;
    let play = state.shield_plays.get(&data.geometry_id)?;
    Some(blam_sim::objects::object_functions::with_shield(&state.function_inputs, data.geometry_id, rules, play, time))
}

pub(in crate::app::model_preview) fn object_function_values(
    data: &ModelPreviewData,
    set: &blam_sim::objects::object_functions::FunctionInputs,
    time: f32,
) -> blam_sim::objects::object_functions::FunctionValues {
    let inputs = shader_input_names(data, 0);
    data.object_functions
        .as_ref()
        .map_or_else(Default::default, |functions| {
            functions.values(set, data.geometry_id, &inputs, time, 0)
        })
}

/// Weapons in hand run on their own functions, at rest: the sliders are the
/// opened object's.
pub(in crate::app::model_preview) fn attached_values(
    data: &ModelPreviewData,
    time: f32,
) -> Vec<(u8, blam_sim::objects::object_functions::FunctionValues)> {
    if data.attached.is_empty() {
        return Vec::new();
    }
    let rest = blam_sim::objects::object_functions::FunctionInputs::default();
    let values = data.attached.iter().map(|attached| {
        let inputs = shader_input_names(data, attached.owner);
        (
            attached.owner,
            attached
                .functions
                .values(&rest, data.geometry_id, &inputs, time, attached.owner),
        )
    });
    values.collect()
}

pub(in crate::app::model_preview) fn attached_colors(
    data: &ModelPreviewData,
) -> Vec<(u8, [[f32; 3]; 4])> {
    data.attached
        .iter()
        .map(|attached| (attached.owner, attached.change_colors))
        .collect()
}

pub(in crate::app::model_preview) fn function_values_for(
    data: &ModelPreviewData,
    set: &blam_sim::objects::object_functions::FunctionInputs,
    time: f32,
) -> Option<blam_sim::objects::object_functions::FunctionValues> {
    let features = data.model.any_feature(|list| list.needs_values());
    let gen3 = data
        .textures
        .iter()
        .flat_map(|textures| textures.iter())
        .any(|texture| texture.gen3.is_some());
    (data.object_functions.is_some() || features || gen3)
        .then(|| object_function_values(data, set, time))
}

/// Whether anything on the object changes with time alone. `functions_move`
/// is [`object_functions_move`]'s answer, found before any forced value went
/// into `function_values`.
pub(in crate::app::model_preview) fn object_moves(
    data: &ModelPreviewData,
    functions_move: bool,
    function_values: Option<&blam_sim::objects::object_functions::FunctionValues>,
) -> bool {
    own_state_moves(data, function_values)
        || functions_move
        || data.model.any_feature(|list| list.moves())
        || data
            .textures
            .iter()
            .flat_map(|textures| textures.iter())
            .any(|texture| {
                texture.gen3.as_ref().is_some_and(|material| {
                    material
                        .animations
                        .iter()
                        .any(|animation| animation.moves())
                        || material
                            .extension()
                            .is_some_and(|extension| extension.moves())
                        || (material.shield.is_some()
                            && blam_sim::objects::damage_reach::gen3_shield_showing(
                                function_values,
                                // The opened object's own rule, where its game
                                // gates per object (Halo 3's and ODST's).
                                (!data.model.h3.object_shields.is_empty()).then(|| {
                                    blam_sim::objects::damage_reach::object_shield_of(
                                        &data.model.h3.object_shields,
                                        0,
                                    )
                                }),
                            ))
                        || (material.decorator
                            && data.model.decorators.as_ref().is_some_and(|set| set.moves()))
                })
            })
}

/// Whether anything draws, lights or simulates outside the materials' passes:
/// any of the preview's features.
#[cfg(test)]
pub(in crate::app::model_preview) fn has_effects(preview: &LoadedRenderModel) -> bool {
    preview.any_feature(|list| !list.is_empty())
}

/// Whether the opened object's functions or a held weapon's run on by
/// themselves, read from the values the frame already made: `values` from
/// [`function_values_for`] (always made where the object has functions) and
/// `held` from [`attached_values`].
pub(in crate::app::model_preview) fn object_functions_move(
    data: &ModelPreviewData,
    values: Option<&blam_sim::objects::object_functions::FunctionValues>,
    held: &[(u8, blam_sim::objects::object_functions::FunctionValues)],
) -> bool {
    let held_move = data
        .attached
        .iter()
        .zip(held)
        .any(|(attached, (_, values))| attached.functions.move_at_rest(values));
    held_move
        || data.object_functions.as_ref().is_some_and(|functions| {
            values.is_some_and(|values| functions.move_at_rest(values))
        })
}

//! What a frame holds of Halo CE's: each object's state, its point lights and
//! the panel's plays of its event effects.

use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::frame::ModelGpuFrame;

/// What a frame holds of Halo CE's.
#[derive(Clone, Default)]
pub(in crate::app::model_preview) struct CeFrame {
    /// Each object's `A out` to `D out` and change colors this frame, the
    /// opened one first. Empty with none.
    pub(in crate::app::model_preview) objects: Vec<CeObjectState>,
    /// Each object's point lights this frame, in step with `objects`.
    pub(in crate::app::model_preview) points: Vec<[[f32; 4]; blam_sim::objects::lights_halo1::CE_POINT_LIGHT_ROWS]>,
    /// The panel's plays of the event effects.
    pub(in crate::app::model_preview) plays: blam_sim::effects::effects_halo1::CeEventPlays,
}

impl CeFrame {
    /// What `panel` shows of `data` at `time`, without the point lights,
    /// which [`prepare`] lights once the rest of the frame is set.
    pub(in crate::app::model_preview) fn of(
        data: &ModelPreviewData,
        panel: &super::panel::CePanelState,
        time: f32,
    ) -> Self {
        Self {
            objects: object_states(data, &panel.function_inputs, &panel.shots, time),
            points: Vec::new(),
            plays: event_plays(data, &panel.event_counts, panel.event_scales),
        }
    }

    /// `object`'s `A out` to `D out` this frame; none for one it has not.
    pub(in crate::app::model_preview) fn outputs_of(&self, object: u8) -> Option<[f32; 4]> {
        self.objects.get(object as usize).map(|state| state.outputs)
    }

    /// `object`'s outputs and change colors this frame; for one it has not,
    /// zero outputs and white change colors.
    pub(in crate::app::model_preview) fn state_of(&self, object: u8) -> ([f32; 4], [[f32; 3]; 4]) {
        let state = self.objects.get(usize::from(object));
        (
            state.map_or([0.0; 4], |state| state.outputs),
            state.map_or([[1.0; 3]; 4], |state| state.change_colors),
        )
    }

    /// `object`'s change colors this frame; none for one it has not.
    pub(in crate::app::model_preview) fn change_colors_of(
        &self,
        object: u8,
    ) -> Option<[[f32; 3]; 4]> {
        self.objects
            .get(object as usize)
            .map(|state| state.change_colors)
    }
}

/// The frame's point lights, once the rest of it is set.
pub(in crate::app::model_preview) fn prepare(frame: &mut ModelGpuFrame) {
    frame.ce.points = frame.ce_point_lights();
}

/// What the parts an object owns draw with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct CeObjectState {
    pub(in crate::app::model_preview) outputs: [f32; 4],
    /// Which outputs are on, as `object_get_function_value` answers.
    pub(in crate::app::model_preview) active: [bool; 4],
    pub(in crate::app::model_preview) change_colors: [[f32; 3]; 4],
}

/// The opened object's functions, then those of what is attached to it.
pub(in crate::app::model_preview) fn object_functions(
    data: &ModelPreviewData,
) -> impl Iterator<Item = &blam_sim::objects::object_functions::object_functions_halo1::CeObjectFunctions> {
    data.ce.functions.iter().chain(
        data.ce
            .attached
            .iter()
            .filter_map(|object| object.functions.as_ref()),
    )
}

pub(in crate::app::model_preview) fn object_states(
    data: &ModelPreviewData,
    set: &blam_sim::objects::object_functions::object_functions_halo1::CeFunctionInputs,
    shots: &blam_sim::items::weapons_halo1::CeShots,
    time: f32,
) -> Vec<CeObjectState> {
    let state = |functions: Option<&blam_sim::objects::object_functions::object_functions_halo1::CeObjectFunctions>, object, colors| {
        let (outputs, active) = functions.map_or(([0.0; 4], [false; 4]), |functions| {
            let fired = blam_sim::items::weapons_halo1::fired_input(
                &data.preview.ce.firing,
                shots,
                data.geometry_id,
                object,
                time,
            );
            let inputs =
                functions.with_fired(functions.inputs_for(set, (data.geometry_id, object)), fired);
            functions.outputs_active(&inputs, blam_sim::objects::object_functions::object_functions_halo1::object_time(time, object))
        });
        CeObjectState {
            outputs,
            active,
            change_colors: blam_sim::objects::object_functions::object_functions_halo1::ce_change_colors(colors),
        }
    };
    let mut states = vec![state(data.ce.functions.as_ref(), 0, &data.change_colors)];
    for (index, object) in data.ce.attached.iter().enumerate() {
        states.push(state(
            object.functions.as_ref(),
            index as u8 + 1,
            &object.change_colors,
        ));
    }
    states
}

impl ModelGpuFrame {
    /// `lights_prepare_for_object_dynamic`, for the opened object and what it
    /// holds, as one sphere around the model.
    pub(in crate::app::model_preview) fn ce_point_lights(
        &self,
    ) -> Vec<[[f32; 4]; blam_sim::objects::lights_halo1::CE_POINT_LIGHT_ROWS]> {
        self.ce_point_lights_with(&[])
    }

    /// The same, with lights the object's effects have made besides.
    pub(in crate::app::model_preview) fn ce_point_lights_with(
        &self,
        made: &[blam_sim::objects::lights_halo1::CeLight],
    ) -> Vec<[[f32; 4]; blam_sim::objects::lights_halo1::CE_POINT_LIGHT_ROWS]> {
        if self.preview.ce.lights.is_empty() && made.is_empty() {
            return Vec::new();
        }
        let lights: std::borrow::Cow<'_, [blam_sim::objects::lights_halo1::CeLight]> = if made.is_empty() {
            std::borrow::Cow::Borrowed(&self.preview.ce.lights)
        } else {
            std::borrow::Cow::Owned(self.preview.ce.lights.iter().chain(made).cloned().collect())
        };
        let (low, high) = (self.preview.bounds_min, self.preview.bounds_max);
        let center: [f32; 3] = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        let reach = (0..3)
            .map(|axis| (high[axis] - center[axis]).powi(2))
            .sum::<f32>()
            .sqrt();
        let bones = self.bones.as_ref().map(|bones| bones.as_slice());
        let state = |object: u8| self.ce.state_of(object);
        (0..self.ce.objects.len().max(1) as u8)
            .map(|object| {
                blam_sim::objects::lights_halo1::point_light_rows(&lights, object, center, reach, state, bones)
            })
            .collect()
    }
}

/// The panel's plays of `data`'s event effects, by index among its effects.
pub(in crate::app::model_preview) fn event_plays(
    data: &ModelPreviewData,
    counts: &blam_sim::objects::object_functions::object_functions_halo1::CeEventCounts,
    scales: [f32; 2],
) -> blam_sim::effects::effects_halo1::CeEventPlays {
    let effects = &data.preview.ce.effects;
    let count = |index| counts.get(&(data.geometry_id, index)).copied().unwrap_or(0);
    blam_sim::effects::effects_halo1::CeEventPlays {
        counts: (0..effects.len()).map(count).collect(),
        scales,
    }
}

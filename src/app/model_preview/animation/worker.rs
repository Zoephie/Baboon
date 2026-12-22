//! The clip picked on an object's page, read and decoded on a thread.

use std::sync::Arc;

use blam_render::main::preview_load::LoadError;
use blam_sim::animations::clip_poses::{ClipPlay, PlaybackClock};
use blam_sim::models::models::LoadedObject;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use blam_sim::models::render_models::SKINNING_NODE_LIMIT;
use blam_sim::objects::object_placement::ObjectIndex;
use blam_sim::units::units::Equippable;
use eframe::egui;

use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::app::model_preview::state::ModelPreviewState;

/// Take the clip that was decoded, and start on the one that is picked. Only
/// that one is read; the object keeps the clips it has decoded
/// (`ObjectClips`), so going back to one costs next to nothing. Called at the
/// app frame boundary and after a player changes its selection.
pub(in crate::app::model_preview) fn decode_picked_clip(state: &mut ModelPreviewState, visible: bool, ctx: &egui::Context) {
    let finished = state.animation.decoding.as_mut().and_then(|(index, job)| Some((*index, job.poll()?)));
    if let Some((index, result)) = finished {
        state.animation.decoding = None;
        if state.animation.selected == Some(index) {
            match result {
                Ok(clip) => {
                    let name = state.loaded_object().and_then(|object| object.entries.get(index)).map(|entry| entry.name.clone());
                    state.pose.fed.clip_name = name.unwrap_or_default();
                    let starts_clip = !state.animation.resume_on_decode;
                    state.animation.decoded(Ok(clip));
                    state.pose.fed.clip_changed(starts_clip);
                }
                // The pick stands and is asked for again below.
                Err(LoadError::Cancelled) => {}
                Err(LoadError::Failed(error)) => state.animation.decoded(Err(error)),
            }
            // One frame to give the object its clip, even while paused.
            ctx.request_repaint();
        }
    }
    let Some(picked) = state.animation.awaiting_decode() else {
        return;
    };
    let Some(object) = state.loaded_object().cloned() else {
        return;
    };
    let Some(entry) = object.entries.get(picked).filter(|entry| entry.playable) else {
        state.animation.decoded(Err("The selected animation has no playable data.".to_owned()));
        return;
    };
    let name = entry.name.clone();
    let (primary, secondary) = (state.weapon.clone(), state.secondary_weapon.clone());
    let job = LoadJob::start(ctx, JobKind::Small, visible, move |job| {
        job.cancel.check()?;
        let clip = decode(&object, &name, primary.as_deref(), secondary.as_deref()).map_err(LoadError::Failed)?;
        job.cancel.check()?;
        Ok(clip)
    });
    state.animation.decoding = Some((picked, job));
}

/// The clip called `name` as `object` plays it, holding what is in its hands.
/// By name: a number may be another clip's in a graph read since.
fn decode(object: &LoadedObject, name: &str, primary: Option<&str>, secondary: Option<&str>) -> Result<ClipPlay, String> {
    let chain = object.chain.as_ref().ok_or("The object has no animation graph.")?;
    let clip = chain.find(name).ok_or_else(|| format!("The animation graph has no clip named {name}."))?;
    let nodes = posed_nodes(object);
    if nodes.is_empty() {
        return Err("The model has no nodes to pose.".to_owned());
    }
    if nodes.len() > SKINNING_NODE_LIMIT {
        return Err(format!("The model has {} nodes; at most {SKINNING_NODE_LIMIT} can be posed.", nodes.len()));
    }
    if let Some(holds) = &object.holds {
        let first = held(holds.primaries(), primary);
        let second = first.and_then(|first| held(holds.secondaries(first), secondary));
        return holds.play(&object.clips, chain, clip, first, second);
    }
    Ok(ClipPlay {
        clip: object.clips.load(chain, clip)?,
        nodes: chain.node_map(clip.graph, nodes),
        clock: PlaybackClock::Loop,
        time: 0.0,
        overlays: Vec::new(),
        muted: Arc::from([]),
        root_movement: false,
        weapon_ik: Vec::new(),
        hand_pose: None,
    })
}

/// The one of `offered` that the page names `path`.
fn held<'a>(offered: Vec<&'a Equippable>, path: Option<&str>) -> Option<&'a Equippable> {
    let path = path?;
    offered.into_iter().find(|offered| offered.option.path.eq_ignore_ascii_case(path))
}

/// The nodes an opened object is posed by: its model's, or those of the mesh
/// it draws without one.
fn posed_nodes(object: &LoadedObject) -> &[RenderModelPreviewNode] {
    match object.objects.model_of(ObjectIndex(0)) {
        Some(model) => &model.nodes,
        None => object.mesh.as_deref().map_or(&[], |mesh| &mesh.nodes),
    }
}

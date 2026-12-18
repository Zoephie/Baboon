//! The background animation worker that decodes a preview's animations.

use blam_sim::models::render_models::SKINNING_NODE_LIMIT;
use crate::app::Baboon;
use crate::app::{
    kits::KitStamp, model_preview::state::ModelPreviewState,
    shell::{WorkerMessage, spawn_worker}, editor::is_object_family_group,
};
use crate::app::model_preview::load::OwnClip;
use super::decode::decode_held_animation;
use super::graph::list_model_animations;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use blam_sim::animations::animation_playback::PreviewAnimationPlayback;
use blam_sim::animations::animation_pose::DecodedAnimationPose;
use blam_sim::animations::animation_pose::PreviewAnimationPose;
use blam_sim::animations::animation_pose::PreviewNodeTransform;
use super::skinning::held_layers;
use eframe::egui;
use std::collections::HashMap;

/// Whether the preview loaded now is the geometry `geometry_id`.
fn is_current_geometry(state: &ModelPreviewState, geometry_id: u64) -> bool {
    matches!(&state.data, Some(Ok(data)) if data.geometry_id == geometry_id)
}

impl Baboon {
    /// Start listing the animations in a loaded `.model` preview's linked
    /// graph, once per load, on a worker. Rides the same per-frame hook as
    /// the texture and overlay requests.
    pub(in crate::app) fn maybe_request_model_animations(
        &mut self,
        kit_index: usize,
        key: &str,
        ctx: &egui::Context,
    ) -> bool {
        let kit = &self.model.kits[kit_index];
        let view = &self.views[kit.id];
        let Some(state) = view.caches.model_previews.get(key) else {
            return false;
        };
        if state.animation.requested_list {
            return false;
        }
        let Some(Ok(data)) = state.data.as_ref() else {
            return false;
        };
        // No skeleton (or one past the GPU bone budget) means nothing could
        // play; don't spend a worker discovering that.
        if data.model.nodes.is_empty() || data.model.nodes.len() > SKINNING_NODE_LIMIT {
            return false;
        }
        let Some(entry) = kit.entry_for_key(key).cloned() else {
            return false;
        };
        let Some(source) = kit.source.as_ref().map(|source| source.source.clone()) else {
            return false;
        };
        // A `.model` names its graph; a Halo CE object has no `.model` and
        // names its `model_animations` itself, the way it names its gbxmodel.
        // Any other object reaches a graph through its `.model`.
        let names_a_graph = entry.group_tag == u32::from_be_bytes(*b"hlmt")
            || is_object_family_group(entry.group_tag, source.game());
        if !names_a_graph {
            return false;
        }
        let stamp = KitStamp {
            kit: kit.id,
            generation: kit.generation,
        };
        let geometry_id = data.geometry_id;
        if let Some(state) = self.views[self.model.kits[kit_index].id]
            .caches
            .model_previews
            .get_mut(key)
        {
            state.animation.requested_list = true;
        }

        let reads = self.model_preview_reads(kit_index, key);
        let (key, panic_key) = (key.to_owned(), key.to_owned());
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let _recording = crate::core::source::reads::record_reads(&reads);
                WorkerMessage::ModelAnimationsListed {
                    stamp,
                    key,
                    geometry_id,
                    result: list_model_animations(&source, &entry),
                }
            },
            move |panic| WorkerMessage::ModelAnimationsListed {
                stamp,
                key: panic_key,
                geometry_id,
                result: Err(format!("the animation graph crashed the reader: {panic}")),
            },
        );
        true
    }

    /// Start decoding the animation the panel selected, if it is not the one
    /// already decoded or being decoded. Returns whether it started.
    pub(in crate::app) fn maybe_request_model_animation_decode(
        &mut self,
        kit_index: usize,
        key: &str,
        ctx: &egui::Context,
    ) -> bool {
        let kit = &self.model.kits[kit_index];
        let view = &self.views[kit.id];
        let Some(state) = view.caches.model_previews.get(key) else {
            return false;
        };
        let Some(selected) = clip_awaiting_decode(&state.animation) else {
            return false;
        };
        let Some(Ok(data)) = state.data.as_ref() else {
            return false;
        };
        if !data
            .animations
            .as_ref()
            .and_then(|animations| animations.get(selected))
            .is_some_and(|entry| entry.playable)
        {
            return false;
        }
        let Some(entry) = kit.entry_for_key(key).cloned() else {
            return false;
        };
        let Some(source) = kit.source.as_ref().map(|source| source.source.clone()) else {
            return false;
        };
        let stamp = KitStamp {
            kit: kit.id,
            generation: kit.generation,
        };
        let geometry_id = data.geometry_id;
        let mut layers = Vec::new();
        if let Some(state) = self.views[self.model.kits[kit_index].id]
            .caches
            .model_previews
            .get_mut(key)
        {
            state.animation.decoding = Some(selected);
            if let Some(Ok(data)) = &state.data
                && let Some(clips) = data.animations.as_deref()
            {
                layers = held_layers(clips, selected, data, state);
            }
            state.animation.error = None;
        }

        let reads = self.model_preview_reads(kit_index, key);
        let (key, panic_key) = (key.to_owned(), key.to_owned());
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let _recording = crate::core::source::reads::record_reads(&reads);
                WorkerMessage::ModelAnimationDecoded {
                    stamp,
                    key,
                    geometry_id,
                    animation_index: selected,
                    result: decode_held_animation(&source, &entry, selected, &layers),
                }
            },
            move |panic| WorkerMessage::ModelAnimationDecoded {
                stamp,
                key: panic_key,
                geometry_id,
                animation_index: selected,
                result: Err(format!("this animation crashed the decoder: {panic}")),
            },
        );
        true
    }

    pub(in crate::app) fn handle_model_animations_listed(
        &mut self,
        stamp: KitStamp,
        key: &str,
        geometry_id: u64,
        result: Result<Vec<PreviewAnimationEntry>, String>,
    ) {
        let Some(kit_index) = self.model.resolve_kit(stamp.kit) else {
            return;
        };
        let stale = self.model.resolve_stamp(stamp).is_none();
        let Some(state) = self.views[self.model.kits[kit_index].id]
            .caches
            .model_previews
            .get_mut(key)
        else {
            return;
        };
        // Listed for geometry a reload has since replaced, which lists its own.
        if !is_current_geometry(state, geometry_id) {
            return;
        }
        if stale {
            // Asked for once per preview, so a list dropped as stale has to be
            // asked for again, or it never arrives.
            state.animation.requested_list = false;
            return;
        }
        match result {
            Ok(entries) => {
                if let Some(Ok(data)) = state.data.as_mut() {
                    // Taken only by the game it is for: the rest read it below.
                    match crate::app::model_preview::load::own_clip_after_listing(
                        data,
                        &mut state.clip_after_load,
                        state.weapon.as_ref(),
                        &entries,
                    ) {
                        OwnClip::NotOwn => {}
                        OwnClip::NoClip => state.animation.selected = None,
                        OwnClip::Clip(index) => state.animation.selected = Some(index),
                    }
                    if let Some(weapons) = data.weapons.as_mut() {
                        let (class, kinds) = weapons
                            .held(state.weapon.as_deref(), state.secondary_weapon.as_deref());
                        let names: Vec<_> =
                            entries.iter().map(|entry| entry.name.as_str()).collect();
                        weapons.hidden_clips = weapons.hidden(&names, &class, &kinds);
                        if let Some(clip) = state.clip_after_load.take() {
                            let hidden = &weapons.hidden_clips;
                            let shown = |name: &str| {
                                (0..entries.len()).find(|index| {
                                    entries[*index].name.split('%').next() == Some(name)
                                        && !hidden.contains(index)
                                })
                            };
                            let mode = clip.split(':').next().unwrap_or_default();
                            state.animation.selected =
                                shown(clip.split('%').next().unwrap_or_default())
                                    .or_else(|| shown(&format!("{mode}:{class}:idle")));
                        }
                    }
                    // Any other reload: the same clip, if the geometry still has it.
                    if let Some(clip) = state.clip_after_load.take() {
                        state.animation.selected =
                            entries.iter().position(|entry| entry.name == clip);
                    }
                    data.animations = Some(std::sync::Arc::new(entries));
                }
            }
            Err(error) => state.animation.error = Some(error),
        }
        // A clip the new geometry lacks has nothing to resume: the next one
        // picked plays from the top.
        if state.animation.selected.is_none() {
            state.animation.resume_on_decode = false;
        }
    }

    pub(in crate::app) fn handle_model_animation_decoded(
        &mut self,
        stamp: KitStamp,
        key: &str,
        geometry_id: u64,
        animation_index: usize,
        result: Result<DecodedAnimationPose, String>,
    ) {
        let Some(kit_index) = self.model.resolve_kit(stamp.kit) else {
            return;
        };
        let stale = self.model.resolve_stamp(stamp).is_none();
        let Some(state) = self.views[self.model.kits[kit_index].id]
            .caches
            .model_previews
            .get_mut(key)
        else {
            return;
        };
        // Decoded for geometry a reload has since replaced: what it holds,
        // and its index, belong to the old clip list, and the reload's own
        // decode may be running for the same index.
        if !is_current_geometry(state, geometry_id) {
            return;
        }
        // Cleared before the staleness check, so a decode dropped for a
        // generation bump does not leave the clip "decoding" for good.
        if state.animation.decoding == Some(animation_index) {
            state.animation.decoding = None;
        }
        if stale {
            return;
        }
        // The selection moved on while this decoded; the per-frame hook will
        // have started (or will start) the right one.
        if state.animation.selected != Some(animation_index) {
            return;
        }
        let Some(Ok(data)) = state.data.as_ref() else {
            return;
        };
        match result {
            Ok(decoded) => {
                // Skeleton order → preview node order, matched by name — the
                // only mapping the engine itself uses.
                let skeleton_index: HashMap<&str, usize> = decoded
                    .skeleton_names
                    .iter()
                    .enumerate()
                    .map(|(index, name)| (name.as_str(), index))
                    .collect();
                let node_sources: Vec<Option<usize>> = data
                    .model
                    .nodes
                    .iter()
                    .map(|node| skeleton_index.get(node.name.as_str()).copied())
                    .collect();
                let frames = decoded
                    .frames
                    .iter()
                    .map(|frame| {
                        data.model
                            .nodes
                            .iter()
                            .zip(&node_sources)
                            .map(|(node, source)| {
                                source
                                    .and_then(|index| frame.get(index).copied())
                                    .unwrap_or(PreviewNodeTransform {
                                        rotation: node.bind_rotation,
                                        translation: node.bind_translation,
                                        scale: 1.0,
                                    })
                            })
                            .collect()
                    })
                    .collect();
                state.animation.pose = Some(std::sync::Arc::new(PreviewAnimationPose {
                    loop_frame: decoded.loop_frame,
                    solvers: decoded.solvers,
                    // The clip's root travel: the footstep gait's speed.
                    movement: decoded.movement,
                    ..PreviewAnimationPose::new(animation_index, frames, &data.model.nodes)
                }));
                resume_or_start(&mut state.animation);
            }
            Err(error) => {
                state.animation.error = Some(error);
                state.animation.playing = false;
                state.animation.resume_on_decode = false;
            }
        }
    }
}

/// The picked clip, when it still wants a decode: none is running, none has
/// landed for it, and its last decode did not fail. A failed clip waits for a
/// new pick (which clears the error) or a reload (which resets playback);
/// retrying it on the next frame would decode it again every frame, forever.
pub(super) fn clip_awaiting_decode(playback: &PreviewAnimationPlayback) -> Option<usize> {
    let selected = playback.selected?;
    let decoded = playback
        .pose
        .as_ref()
        .is_some_and(|pose| pose.animation_index == selected);
    (playback.decoding.is_none() && !decoded && playback.error.is_none()).then_some(selected)
}

/// A decoded clip's playback: a clip carried through a reload resumes as it
/// was, paused, stopped or playing, at its time; a newly picked one plays
/// from the top.
pub(in crate::app::model_preview) fn resume_or_start(playback: &mut PreviewAnimationPlayback) {
    if std::mem::take(&mut playback.resume_on_decode) {
        return;
    }
    playback.time = 0.0;
    playback.playing = true;
    playback.stopped = false;
}

//! The view of an object that is shown alone ([`ObjectView`]): its picture,
//! what is painted over it, and the footer under it. An opened tag's page and
//! a mesh that is no tag are drawn by the same view.

use std::collections::HashSet;
use std::sync::{Arc, Weak};
use std::time::Duration;

use blam_render::main::preview_load::{LoadProgress, LoadedPreview};
use blam_render::render::render_debug::{OverlayInput, OverlayMesh, OverlaySource};
use blam_render::render::render_instance::{DrawableTags, PartChoice};
use blam_render::render::render_layer_filter::LevelLayers;
use blam_render::render::render_mesh::{MeshDesc, MeshPart};
use blam_render::render::render_studio::{
    Backdrop, DecoratorPage, ShownModel, StudioExposure, StudioInput, StudioLight, StudioSwitches,
};
use blam_render::render::render_visibility::VisibleLevel;
use blam_render::render::render_world::{LevelAssets, RenderWorld, WorldId, WorldRef};
use blam_render::render::views::render_view_frame::{ViewFrame, ViewId, ViewInput, ViewProblem};
use blam_sim::camera::orbiting_camera::{OrbitingCamera, unrotate_view_vector};
use blam_sim::game::game_rules::GameRules;
use blam_sim::game::world_clock::Discontinuity;
use blam_sim::models::models::LoadedObject;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use blam_sim::objects::object_definitions::ObjectRole;
use blam_sim::objects::object_placement::ObjectIndex;
use blam_sim::sound::sound_commands::ListenerState;
use blam_sim::tag_files::TagKit;
use blam_tags::math::real_math::{length, minus};
use eframe::egui;
use eframe::egui::{Rect, RichText, Sense, Stroke, Ui, Vec2};

use super::games::{StudioRules, draws_textures};
use super::layout::HeaderWidths;
use super::notes::{Note, NoteLevel, NoteSource, Notes, draw_note_line};
use super::view_menu::{OPENED, draw_pose_tools, opened_definition};
use crate::app::GameId;
use crate::app::audio::publisher::SoundView;
use crate::app::audio::scene::{ClipMotion, PlaybackKey};
use crate::app::model_preview::decorators::Layout;
use crate::app::model_preview::frame::object_feed::{ClipSpan, feed, until_next_frame};
use crate::app::model_preview::material_editor::{MaterialKey, editor_materials_of, highlighted_parts};
use crate::app::model_preview::next::camera::{Focus, ViewCamera};
use crate::app::model_preview::next::host::clock::{PreviewClock, SLOW_CAP, WorldMoments};
use crate::app::model_preview::next::host::input::{InputTable, ViewInputCx, ViewportState, view_input};
use crate::app::model_preview::next::host::present::{draw_failure, draw_loading_card, draw_reload_ring, problem_text};
use crate::app::model_preview::next::host::state::host;
use crate::app::model_preview::next::host::view::{Eye, Pane, PanePicture, ViewContent, ViewHost, WorldView};
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::model_preview::snapshot::SnapshotPhase;
use crate::app::model_preview::state::{ModelPreviewState, OBJECT_PANE, backdrop};
use crate::app::model_preview::viewport::helpers::{HelperText, ObjectHelpers};
use crate::app::model_preview::viewport::inspect;
use crate::app::model_preview::viewport::{deepest_chain, draw_pose_handles, pose_input};
use crate::app::ui_kit::autoscroll::reserve_middle_drag;
use crate::app::ui_kit::button_icons::{ButtonIcon, icon_button};
use crate::app::ui_kit::pace::{Pace, interval, pace};
use crate::app::ui_kit::style::{
    foundation_group_bg, foundation_group_edge, foundation_input_edge, foundation_section_bar,
    model_helper_label_bg, subtle_dark, text_dark,
};
use crate::core::document::ContentStamp;

const LOADING_TITLE: &str = "Loading the model…";
/// Loaded; its shaders and textures are still on their way to the renderer.
const BUILDING_TITLE: &str = "Building the view…";

/// The height of a failure's card over a picture that still stands.
const FAILURE_BAND: f32 = 120.0;

/// What an object's page keeps between two drawings, beside what the user
/// chose.
#[derive(Default)]
pub(in crate::app) struct ObjectPageState {
    pub(in crate::app::model_preview) input: ViewportState,
    /// What the clip did in the last step or by the user's hand, for the
    /// sound: whoever moves the clip writes it, and it is heard once.
    pub(in crate::app::model_preview) clip: ClipMotion,
    helpers: ObjectHelpers,
    /// What each pane was last drawn with.
    asked: Vec<Asked>,
    /// The app frame the object was last moved on in: the first pane of a
    /// frame does it for all.
    fed: Option<u64>,
    published: Option<u64>,
    ticked_at: Option<f64>,
    /// The world the clock runs for.
    pub(super) world: Option<WorldId>,
    /// The load there is no picture of yet: its steps, and when it began.
    waits: Option<(Arc<LoadProgress>, f64)>,
    counts: Option<Counts>,
    highlight: Option<Highlight>,
    overlay_revision: u64,
    labels: Vec<(ViewId, Arc<[HelperText]>)>,
    pub(super) header: HeaderWidths,
    pub(super) bounds_from: Option<(ContentStamp, Option<GameId>)>,
}

/// What a pane was last drawn with. Anything else is drawn at once, whatever
/// the pace.
#[derive(Clone, PartialEq)]
struct Asked {
    pane: ViewId,
    studio: Arc<StudioInput>,
    /// `OverlayInput::revision`.
    overlay: u64,
    /// Highlight revisions are independent of the underlying helper cache.
    overlay_revision: u64,
    /// The object itself is left out, its helpers stay.
    without_object: bool,
}

struct Highlight {
    key: MaterialKey,
    assets: Weak<LevelAssets>,
    visible: Arc<VisibleLevel>,
    helpers: Arc<OverlayInput>,
    tint: egui::Color32,
    parts: Vec<(u32, PartChoice)>,
    overlay: Arc<OverlayInput>,
}

/// The sound of the object in a view.
pub(super) struct SoundOwner<'a> {
    pub(super) kit: &'a TagKit,
    pub(super) key: PlaybackKey,
    pub(super) title: &'a str,
    pub(super) focused: bool,
}

/// One drawing of an object's view: the parts of its tab, side by side.
pub(super) struct ObjectView<'a> {
    pub(super) views: &'a mut ViewHost,
    pub(super) clock: &'a mut PreviewClock,
    pub(super) notes: &'a mut Notes,
    pub(super) snapshot: &'a mut SnapshotPhase,
    /// Without the object in it: that is what is drawn.
    pub(super) state: &'a mut ModelPreviewState,
    pub(super) prefs: &'a mut ViewportPrefs,
    pub(super) game: Option<GameId>,
    pub(super) rows_ready: bool,
    /// A replacement that has yet to show in every visible pane.
    pub(super) adopting: bool,
    /// `None`: nothing that is shown can be heard.
    pub(super) sound: Option<SoundOwner<'a>>,
}

/// What stands in the pane after a drawing.
pub(super) struct Drawn {
    pub(super) rect: Rect,
    picture: PanePicture,
    problem: Option<ViewProblem>,
}

impl ObjectView<'_> {
    /// Draw `shown` in `rect` with its helpers and their names; without one,
    /// what the pane showed last.
    pub(super) fn draw(&mut self, ui: &mut Ui, rect: Rect, shown: Option<&mut LoadedPreview>) -> Drawn {
        let ctx = ui.ctx().clone();
        let number = host(&ctx).map_or_else(|| ctx.cumulative_frame_nr(), |host| host.app_frame());
        let Some(shown) = shown else {
            let pane = self.views.pane(ui, rect, OBJECT_PANE);
            return Drawn { rect: pane.rect, picture: self.views.hold(ui, &pane), problem: None };
        };
        let world = shown.world.id;
        if !self.adopting {
            self.run_clock_for(world);
        }
        let now = ui.input(|input| input.time);
        let base = interval(&ctx, Pace::Moving);
        let deadline = self.clip_deadline(&shown.world);
        let moments = self.clock.tick(now, number, object_interval(base, deadline));
        if !moments.early {
            self.state.page.ticked_at = Some(now);
        }
        let first = !self.adopting && self.state.page.fed.replace(number) != Some(number);
        if first {
            let can_fire = moments.iter().any(|moment| moment.step.ticks() > 0);
            let trigger = self.state.ce.take_trigger(world, can_fire).map(|(key, rate)| {
                (key, self.state.inputs.firing.insert(key, rate))
            });
            let objects = Arc::make_mut(&mut shown.world.objects);
            // Halo CE's triggers ask who holds the weapon.
            objects.set_player_controlled(crate::app::audio::scene::prefs(&ctx).player_controlled);
            feed(objects, self.state, &moments);
            if let Some((key, before)) = trigger {
                match before {
                    Some(rate) => self.state.inputs.firing.insert(key, rate),
                    None => self.state.inputs.firing.remove(&key),
                };
                // The next feed releases the pulse even if the shot moved
                // nothing the renderer was watching.
                pace(&ctx, Pace::Moving);
            } else if self.state.ce.fire_pending(world) && !self.clock.is_paused() {
                pace(&ctx, Pace::Moving);
            }
        }

        let pane = self.views.pane(ui, rect, OBJECT_PANE);
        let response = ui.interact(pane.rect, ui.scope_id().with("object_view"), Sense::click_and_drag());
        reserve_middle_drag(ui, &response);
        self.take_input(ui, &response, &pane, shown);
        let view = self.state.camera.view(pane.size, GameRules::of(self.game), self.prefs);
        let eye = Eye { view: &view, pane };
        let last = self.views.frame(pane.id).map(Arc::as_ref);
        if !self.adopting {
            self.state.inspect.observe(ui, &response, &eye, self.state.pose.on || !self.rows_ready);
            self.state.inspect.update(shown, &eye, last);
        }

        let mut helpers = std::mem::take(&mut self.state.page.helpers);
        helpers.set_backdrop(backdrop(self.prefs.background, ui.visuals()));
        let (overlay, texts) = helpers.build(self.state, shown, &eye);
        let inspecting_helper = helpers.inspecting_helper();
        self.state.page.helpers = helpers;
        let material = self.state.show_render.then(|| self.state.material_editor.as_ref()?.hovered.as_ref()).flatten();
        let frame = self.views.frame(pane.id).filter(|frame| frame.world == world);
        let page = &mut self.state.page;
        let previous = page.highlight.as_ref().map(|highlight| Arc::clone(&highlight.overlay));
        let overlay = match (material, frame) {
            (Some(key), Some(frame)) => material_overlay(
                &mut page.highlight, shown, key, frame, overlay, ui.visuals().selection.stroke.color,
                page.overlay_revision.wrapping_add(1),
            ),
            _ => {
                page.highlight = None;
                overlay
            }
        };
        let current = page.highlight.as_ref().map(|highlight| &highlight.overlay);
        if match (previous.as_ref(), current) {
            (Some(previous), Some(current)) => !Arc::ptr_eq(previous, current),
            (None, None) => false,
            _ => true,
        } {
            page.overlay_revision = page.overlay_revision.wrapping_add(1);
        }
        let overlay_revision = page.overlay_revision;

        let asked = Asked {
            pane: pane.id,
            studio: self.studio(ui.visuals(), pane.id),
            overlay: overlay.revision,
            overlay_revision,
            without_object: !self.state.show_render && !self.state.show_imposter,
        };
        let changed = !self.state.page.asked.contains(&asked);
        let content = ViewContent::World(WorldView {
            world: &mut shown.world,
            moments,
            input: ViewInput {
                view,
                layers: LevelLayers::ALL_ON,
                color: None,
                all_clusters: false,
                app_frame: number,
                overlay,
                labels: None,
                hidden: Arc::default(),
                // None is on the list, so none is drawn: to hide an object by
                // its type would hide what hangs on it for every view.
                only: asked.without_object.then(Arc::default),
                studio: Some(Arc::clone(&asked.studio)),
            },
            pace: Pace::Moving,
            changed,
            sound: self.sound.is_some().then_some(&mut self.state.sound),
        });
        let picture = self.views.show(ui, &pane, content);
        if base != Some(Duration::MAX)
            && let Some(deadline) = self.clip_deadline(&shown.world)
            && let Some(every) = object_interval(base, Some(deadline))
        {
            let elapsed = self.state.page.ticked_at.map_or(0.0, |last| (now - last).max(0.0));
            ctx.request_repaint_after(every.saturating_sub(Duration::from_secs_f64(elapsed)));
        }
        self.state.page.asked.retain(|before| before.pane != asked.pane && self.views.frame(before.pane).is_some());
        self.state.page.asked.push(asked);

        if self.sound.is_some() && self.views.world_shown() && self.state.page.published != Some(number) {
            self.state.page.published = Some(number);
            self.publish_sound(&ctx, &shown.world, &moments);
        }
        if !self.adopting {
            self.count(&shown.world, pane.id);
        }

        ui.painter().rect_stroke(pane.rect, 0.0, Stroke::new(1.0_f32, foundation_input_edge()), egui::StrokeKind::Middle);
        if picture == PanePicture::Current {
            paint_texts(ui, &eye, &texts);
            if self.rows_ready {
                if !inspecting_helper {
                    inspect::draw_details(ui, shown, self.state, &eye);
                }
                draw_pose_handles(ui, &response, &eye, shown, self.state);
            }
        }
        if self.snapshot.draws_pane(pane.id) {
            let previous = self.state.page.labels.iter().find(|(id, _)| *id == pane.id).map_or(&texts, |(_, texts)| texts);
            self.snapshot.write_texts(&ctx, previous.iter().map(|text| (text.at, &*text.text, text.color)));
        }
        if picture == PanePicture::Current {
            self.state.page.labels.retain(|(id, _)| *id != pane.id && self.views.frame(*id).is_some());
            self.state.page.labels.push((pane.id, texts));
        }
        let problem = if self.adopting { None } else { self.note_problem(pane.id, world) };
        Drawn { rect: pane.rect, picture, problem }
    }

    /// A non-interpolated clip can wait for its next authored frame unless
    /// something else in the world still needs its normal draw rate.
    fn clip_deadline(&self, world: &RenderWorld) -> Option<f64> {
        let animation = &self.state.animation;
        if animation.interpolate || self.clock.is_paused() || world.objects.moves() || world.sim.effects.moves()
            || self.state.sound.auditioned(OPENED).is_some() || self.state.ce.fire_pending(world.id)
        {
            return None;
        }
        let clip = &animation.clip.as_ref()?.clip;
        until_next_frame(animation, ClipSpan::of(clip))
    }

    /// The object's time counts in its game's ticks from its first picture,
    /// and goes on over a reload.
    fn run_clock_for(&mut self, world: WorldId) {
        match self.state.page.world.replace(world) {
            Some(before) if before == world => {}
            Some(_) => {
                self.clock.note(Discontinuity::Reload);
                if self.game == Some(GameId::HaloCe) {
                    let names = crate::app::model_preview::ce::panel::event_scale_names();
                    self.state.inputs.functions.retain(|_, inputs| {
                        for name in names {
                            inputs.set(name, None);
                        }
                        inputs.iter().next().is_some()
                    });
                }
            }
            None => {
                let paused = self.clock.is_paused();
                *self.clock = PreviewClock::for_game(self.game);
                self.clock.set_paused(paused);
            }
        }
    }

    /// The pointer over the view: a joint or its handle first, then what
    /// turns, moves and zooms the camera.
    fn take_input(&mut self, ui: &Ui, response: &egui::Response, pane: &Pane, shown: &LoadedPreview) {
        let extent = posed_extent(&shown.world);
        let view = self.state.camera.view(pane.size, GameRules::of(self.game), self.prefs);
        let eye = Eye { view: &view, pane: *pane };
        let state = &mut *self.state;
        if self.rows_ready && pose_input(ui, response, &eye, shown, state) {
            // The depth of the picture still has to hold a joint that is
            // carried away.
            if let (ViewCamera::Orbit(camera), Some(extent)) = (&mut state.camera, extent) {
                camera.depth_radius = camera.depth_radius.max(extent.radius + length(minus(camera.center, extent.center)));
            }
            return;
        }
        let frame = self.rows_ready.then(|| self.views.frame(pane.id).map(Arc::as_ref)).flatten();
        view_input(
            ui,
            response,
            &eye,
            InputTable::Object,
            &mut state.camera,
            &mut state.page.input,
            self.prefs,
            &mut ViewInputCx {
                game: self.game,
                space_claim: None,
                focus: extent,
                probe: &mut |origin, direction| inspect::probe(shown, frame, origin, direction),
                menu_items: None,
            },
        );
    }

    /// How the object is shown, as one value for as long as it stays the same.
    fn studio(&self, visuals: &egui::Visuals, pane: ViewId) -> Arc<StudioInput> {
        let studio = studio_input(self.state, self.prefs, self.game, visuals);
        let before = self.state.page.asked.iter().find(|asked| asked.pane == pane).map(|asked| &asked.studio);
        match before {
            Some(before) if **before == studio => Arc::clone(before),
            _ => Arc::new(studio),
        }
    }

    /// Give the sound this app frame's step: what moved, and where it is
    /// heard from.
    fn publish_sound(&mut self, ctx: &egui::Context, world: &RenderWorld, moments: &WorldMoments) {
        let motion = std::mem::take(&mut self.state.page.clip);
        let ModelPreviewState { sound, camera, loaded_with, .. } = &mut *self.state;
        let (Some(owner), ViewCamera::Orbit(orbit)) = (&self.sound, &*camera) else { return };
        let position = camera.position();
        sound.publish(
            ctx,
            &SoundView {
                kit: owner.kit,
                key: owner.key.clone(),
                title: owner.title,
                world: world.id,
                level: None,
                states: &world.objects,
                // Only the game's own passes run the object's effects.
                effects: loaded_with.as_ref().is_some_and(|choices| choices.options.game_shaders).then_some(&world.sim.effects.started),
                moments,
                paused: self.clock.is_paused(),
                listener: listener_at(orbit, position),
                reach: length(minus(position, orbit.center)),
                focused: owner.focused,
                clips: &[(OPENED, motion)],
            },
        );
        self.notes.set(NoteSource::Sound, sound.notes());
    }

    /// Put what the renderer says of the object among the notes.
    fn note_problem(&mut self, pane: ViewId, world: WorldId) -> Option<ViewProblem> {
        let problem = self.views.report(pane, |report| report.problem.clone().filter(|_| report.world == Some(world))).flatten();
        self.notes.set(
            NoteSource::Frame,
            problem.as_ref().map(|problem| {
                let level = match problem {
                    ViewProblem::Partial(_) => NoteLevel::Partial,
                    ViewProblem::Fatal(_) | ViewProblem::OutOfMemory(_) => NoteLevel::NotDrawn,
                };
                Note { level, text: problem_text(problem).into() }
            }),
        );
        problem
    }

    /// Count what the pane draws of the object, once for each set of parts.
    fn count(&mut self, world: &RenderWorld, pane: ViewId) {
        let Some(frame) = self.views.frame(pane).filter(|frame| frame.world == world.id && frame.revision == world.revision()) else { return };
        let counts = &mut self.state.page.counts;
        if counts.as_ref().is_some_and(|counts| counts.frame == (pane, frame.app_frame)) {
            return;
        }
        let world = WorldRef { assets: &world.assets, instances: &world.instances, objects: &world.objects };
        let of = counted_parts(world, frame);
        let known = counts.as_ref().filter(|counts| counts.world == frame.world && counts.of == of).map(|counts| counts.whole);
        let whole = known.unwrap_or_else(|| count_drawn(world, &of));
        *counts = Some(Counts { frame: (pane, frame.app_frame), world: frame.world, of, whole });
    }
}

fn object_interval(base: Option<Duration>, deadline: Option<f64>) -> Option<Duration> {
    match deadline.filter(|deadline| !deadline.is_nan()) {
        Some(deadline) => {
            // Slowly authored clips still advance in pieces bounded by the
            // world's existing stall cap.
            let every = Duration::from_secs_f64(deadline.clamp(0.0, SLOW_CAP));
            Some(every.max(base.unwrap_or_default()))
        }
        None => base,
    }
}

fn material_overlay(
    memo: &mut Option<Highlight>,
    shown: &LoadedPreview,
    key: &MaterialKey,
    frame: &ViewFrame,
    helpers: Arc<OverlayInput>,
    tint: egui::Color32,
    revision: u64,
) -> Arc<OverlayInput> {
    let assets = &shown.world.assets;
    let same_asset = |known: &Highlight| known.key == *key && known.assets.as_ptr() == Arc::as_ptr(assets);
    if let Some(known) = memo.as_ref().filter(|known| same_asset(known))
        && Arc::ptr_eq(&known.visible, &frame.visible)
        && Arc::ptr_eq(&known.helpers, &helpers)
        && known.tint == tint
    {
        return Arc::clone(&known.overlay);
    }

    let materials = editor_materials_of(shown);
    let Some(material) = materials.iter().find(|material| material.key == *key) else {
        *memo = None;
        return helpers;
    };
    let parts = highlighted_parts(&shown.world, material, frame);
    let overlay = match memo.as_ref() {
        Some(known) if Arc::ptr_eq(&known.helpers, &helpers) && known.tint == tint && known.parts == parts => Arc::clone(&known.overlay),
        _ if parts.is_empty() => Arc::clone(&helpers),
        _ => {
            let mut overlay = (*helpers).clone();
            // Distinguish the composite from revisions made by ObjectHelpers.
            overlay.revision = revision | (1 << 63);
            let mut fill = tint.to_srgba_unmultiplied();
            fill[3] = 88;
            overlay.highlight = Some(highlight_mesh(parts.clone(), fill));
            Arc::new(overlay)
        }
    };
    *memo = Some(Highlight {
        key: key.clone(),
        assets: Arc::downgrade(assets),
        visible: Arc::clone(&frame.visible),
        helpers,
        tint,
        parts,
        overlay: Arc::clone(&overlay),
    });
    overlay
}

/// The Material Editor highlight's edges.
const HIGHLIGHT_EDGE: [u8; 4] = [255, 255, 255, 255];

/// The overlay mesh that lights `parts` for the Material Editor: on a depth
/// of its own, with white edges, so that the material shows whole, parts that
/// others hide included (the tyre core inside the Reach Warthog's rubber).
fn highlight_mesh(parts: Vec<(u32, PartChoice)>, fill: [u8; 4]) -> OverlayMesh {
    OverlayMesh { what: OverlaySource::Instances(parts), fill, edge: Some(HIGHLIGHT_EDGE), depth_test: false }
}

/// What the footer says of the object's size.
struct Counts {
    /// The frame it was last looked at in.
    frame: (ViewId, u64),
    world: WorldId,
    of: Vec<(u32, PartChoice)>,
    /// Vertices and triangles.
    whole: [usize; 2],
}

/// The vertices and triangles on show, once there is a picture.
pub(super) fn counts_of(state: &ModelPreviewState) -> Option<[usize; 2]> {
    state.page.counts.as_ref().map(|counts| counts.whole)
}

/// The kinds of instances that are the object's own geometry. The rest are
/// effects, and what the renderer adds for shadows and lights.
const GEOMETRY: DrawableTags = DrawableTags::OBJECT
    .union(DrawableTags::PLAIN_MODEL)
    .union(DrawableTags::STRUCTURE)
    .union(DrawableTags::INSTANCE)
    .union(DrawableTags::DECORATOR)
    .union(DrawableTags::IMPOSTER);

/// Each instance of the object's geometry and the parts of it that are on
/// show: at this distance, or the far model while that stands in for the near
/// one. What lies outside the picture counts too, so that turning a structure
/// does not change its size.
fn counted_parts(world: WorldRef<'_>, frame: &ViewFrame) -> Vec<(u32, PartChoice)> {
    let own = world.instances.iter().filter(|(_, instance)| instance.tags.intersects(GEOMETRY));
    own.filter_map(|(slot, instance)| {
        let parts = frame.visible.set.parts_of(slot).map_or_else(|| instance.parts.clone(), |parts| PartChoice::Some(Arc::clone(parts)));
        (parts != PartChoice::None).then_some((slot, parts))
    })
    .collect()
}

fn count_drawn(world: WorldRef<'_>, shown: &[(u32, PartChoice)]) -> [usize; 2] {
    let mut whole = [0, 0];
    for (slot, parts) in shown {
        let desc = &world.mesh(world.instance(*slot).mesh).desc;
        let counts = match parts {
            PartChoice::All => count_parts(desc, desc.parts.iter()),
            PartChoice::Some(parts) => count_parts(desc, parts.iter().filter_map(|part| desc.parts.get(usize::from(*part)))),
            PartChoice::None => [0, 0],
        };
        whole = std::array::from_fn(|kind| whole[kind] + counts[kind]);
    }
    whole
}

/// The vertices that `parts` use and their triangles. Parts over the same
/// triangles count once: Halo 4 draws some a second time, for their depth.
fn count_parts<'a>(desc: &MeshDesc, parts: impl Iterator<Item = &'a MeshPart>) -> [usize; 2] {
    let mut shared: HashSet<u32> = HashSet::new();
    let mut counted = HashSet::new();
    let [mut vertices, mut triangles] = [0, 0];
    for part in parts {
        if !counted.insert((part.index_start, part.index_count, part.instances.clone())) {
            continue;
        }
        let corners = (part.index_start..part.index_start.saturating_add(part.index_count)).map_while(|at| desc.indices.get(at));
        let rows = match &part.instances {
            None => {
                shared.extend(corners);
                1
            }
            // One type of decorator, drawn once for each that stands.
            Some(rows) => {
                vertices += corners.collect::<HashSet<u32>>().len() * rows.len();
                rows.len()
            }
        };
        triangles += part.index_count as usize / 3 * rows;
    }
    [vertices + shared.len(), triangles]
}

/// The sphere that holds the object as it is posed now. A clip can carry it
/// well past the bounds it was made with.
fn posed_extent(world: &RenderWorld) -> Option<Focus> {
    let rest = Focus::of_boxes([world.assets.bounds])?;
    let reach = (0..world.objects.len() as u32).map(|object| {
        let object = ObjectIndex(object);
        let sphere = &world.objects.row(object).sphere;
        // The tag's own sphere can be smaller than the model.
        let radius = if object == OPENED { sphere.radius.max(rest.radius) } else { sphere.radius };
        length(minus(sphere.center, rest.center)) + radius
    });
    Some(Focus { center: rest.center, radius: reach.fold(rest.radius, f32::max) })
}

/// The camera as the ear.
fn listener_at(camera: &OrbitingCamera, position: [f32; 3]) -> ListenerState {
    let axis = |axis: [f32; 3]| unrotate_view_vector(camera.yaw, camera.pitch, axis);
    ListenerState { position, forward: axis([0.0, 1.0, 0.0]), up: axis([0.0, 0.0, 1.0]), velocity: [0.0; 3], scale: 1.0 }
}

/// The menus' choices as the renderer takes them. A switch that the game has
/// no use for stays as it starts.
fn studio_input(state: &ModelPreviewState, prefs: &ViewportPrefs, game: Option<GameId>, visuals: &egui::Visuals) -> StudioInput {
    let rules = StudioRules::of(game);
    let behind = backdrop(prefs.background, visuals);
    let default_lights = rules.default_lights && state.default_lights;
    let mode = if draws_textures(game) { state.render_mode } else { state.render_mode.without_textures() };
    let Layout { sway, fade, level, .. } = state.decorator_layout;
    StudioInput {
        backdrop: Backdrop::Theme([behind.r(), behind.g(), behind.b()].map(|value| f32::from(value) / 255.0)),
        exposure: StudioExposure::Default,
        light: if state.light_follows_camera && !default_lights { StudioLight::Camera } else { StudioLight::Default },
        switches: StudioSwitches {
            camo: rules.camo && state.active_camo,
            shield: true,
            prt: !rules.prt || state.prt,
            self_shadow: rules.self_shadow && state.self_shadow,
            bloom: !rules.bloom || state.bloom,
            visr: rules.visr && state.visr,
            back_faces: state.show_backfaces,
            lights: true,
            effects: true,
            default_lights,
        },
        mode: mode.into(),
        slots: false,
        shown: if state.show_imposter {
            ShownModel::Imposter
        } else if state.show_lod_model && state.show_render {
            ShownModel::FarModel
        } else if state.detail_level.is_some() {
            ShownModel::Model
        } else {
            ShownModel::ByDistance
        },
        decorators: DecoratorPage {
            fade: 1.0,
            sway: if sway { 1.0 } else { 0.0 },
            level: (!fade).then_some(level as u8),
        },
    }
}

/// The names of the markers, joints and errors the pointer is over.
fn paint_texts(ui: &Ui, eye: &Eye<'_>, texts: &[HelperText]) {
    let painter = ui.painter_at(eye.pane.rect);
    for text in texts {
        let Some(at) = eye.project(text.at) else { continue };
        // Sized from the laid-out text, so wide and non-ASCII names fit.
        let galley = painter.layout_no_wrap(text.text.to_string(), egui::FontId::proportional(10.0), text.color);
        let at = at + Vec2::new(7.0, -7.0);
        let label = Rect::from_min_size(at, Vec2::new(galley.size().x + 8.0, galley.size().y.max(14.0) + 2.0));
        painter.rect_filled(label, 2.0, model_helper_label_bg());
        painter.galley(at + Vec2::new(4.0, 1.0), galley, text.color);
    }
}

/// Say in the view why it has no picture, or an old one: a failure, the card
/// of a load, the ring over a picture that is being replaced. True: Retry was
/// clicked.
pub(super) fn draw_view_state(ui: &mut Ui, state: &mut ModelPreviewState, drawn: &Drawn) -> bool {
    if let Some(job) = &state.job {
        state.page.waits = Some((Arc::clone(job.progress()), job.since()));
    } else if drawn.picture != PanePicture::None {
        state.page.waits = None;
    }
    // Without a renderer there is nothing to wait for.
    if host(ui.ctx()).is_none() {
        return false;
    }
    if state.adoption.is_some() {
        pace(ui.ctx(), Pace::Waiting);
        match drawn.picture {
            PanePicture::None => draw_load_card(ui, state, drawn.rect),
            PanePicture::Held | PanePicture::Current => draw_reload_ring(ui, drawn.rect),
        }
        return false;
    }
    // A load on its way is the answer to a problem.
    let problem = drawn.problem.as_ref().filter(|_| state.job.is_none());
    let failed = match problem {
        Some(ViewProblem::Fatal(why)) if drawn.picture != PanePicture::Current => Some(why),
        // It is tried again by itself, and an old picture stands meanwhile.
        Some(ViewProblem::OutOfMemory(why)) if drawn.picture == PanePicture::None => Some(why),
        Some(ViewProblem::Partial(_) | ViewProblem::Fatal(_) | ViewProblem::OutOfMemory(_)) | None => None,
    };
    if let Some(why) = failed.map(String::as_str).or(state.adoption_failure.as_deref()) {
        let mut at = drawn.rect;
        if drawn.picture != PanePicture::None {
            at.max.y = at.max.y.min(at.min.y + FAILURE_BAND);
        }
        return draw_failure(ui, at, why);
    }
    match drawn.picture {
        PanePicture::None => draw_load_card(ui, state, drawn.rect),
        PanePicture::Held => draw_reload_ring(ui, drawn.rect),
        PanePicture::Current if state.job.is_some() => draw_reload_ring(ui, drawn.rect),
        PanePicture::Current => {}
    }
    false
}

/// The card of the load on its way, or of the first picture after it.
fn draw_load_card(ui: &mut Ui, state: &ModelPreviewState, rect: Rect) {
    let (progress, since) = match (&state.job, &state.page.waits) {
        (Some(job), _) => (Arc::clone(job.progress()), job.since()),
        (None, Some((progress, since))) => (Arc::clone(progress), *since),
        (None, None) => (Arc::default(), ui.input(|input| input.time)),
    };
    let loaded = state.job.is_none() && state.page.world.is_some();
    draw_loading_card(ui, rect, if loaded { BUILDING_TITLE } else { LOADING_TITLE }, &progress, since);
}

/// What was clicked in the footer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum FooterClick {
    About,
    Notes,
}

/// The row under the view: About, how large the object is, and the worst
/// note, all in one row so that the card keeps its height.
pub(super) fn draw_footer(ui: &mut Ui, rect: Rect, counts: Option<[usize; 2]>, notes: &Notes) -> Option<FooterClick> {
    ui.painter().rect_filled(rect, egui::CornerRadius { sw: 5, se: 5, ..Default::default() }, foundation_section_bar());
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, foundation_group_edge()));
    // Laid out as the Strings Editor's and the folder browser's footers are.
    let mut footer = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("model_preview_footer")
            .max_rect(rect.shrink(6.0))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    footer.spacing_mut().item_spacing.x = 8.0;
    let mut click = None;
    if icon_button(&mut footer, ButtonIcon::About, "About the Model Preview", true, text_dark()).clicked() {
        click = Some(FooterClick::About);
    }
    if let Some([vertices, triangles]) = counts {
        let counts = model_counts(&footer, vertices, triangles);
        footer.label(counts);
        footer.add_space(4.0);
    }
    let rest = footer.available_rect_before_wrap();
    if rest.width() > 0.0 && !notes.is_empty() && draw_note_line(&mut footer, rest, notes).clicked() {
        click = Some(FooterClick::Notes);
    }
    click
}

/// "N vertices · N triangles", the dot muted as the other footers' are.
fn model_counts(ui: &Ui, vertices: usize, triangles: usize) -> egui::text::LayoutJob {
    let count = |count: usize, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
    let mut counts = egui::text::LayoutJob::default();
    for (text, color) in [
        (count(vertices, "vertex", "vertices"), text_dark()),
        (" · ".to_owned(), subtle_dark()),
        (count(triangles, "triangle", "triangles"), text_dark()),
    ] {
        RichText::new(text).color(color).append_to(&mut counts, ui.style(), egui::FontSelection::Default, egui::Align::Center);
    }
    counts
}

/// Pose mode's tools, in a strip in the view's top-left corner while posing,
/// by the model they act on rather than in the crowded header. Drawn after
/// the view, so a click on a tool is the tool's, not the view's; cut off at
/// the view's edge in a very narrow card.
pub(super) fn draw_pose_strip(ui: &mut Ui, state: &mut ModelPreviewState, loaded: &LoadedObject, view: Rect) {
    let mut strip = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("pose_strip")
            .max_rect(view.shrink(8.0))
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
    );
    strip.set_clip_rect(view.intersect(ui.clip_rect()));
    egui::Frame::NONE
        .fill(foundation_group_bg())
        .stroke(Stroke::new(1.0_f32, foundation_group_edge()))
        .corner_radius(5)
        .inner_margin(4)
        .show(&mut strip, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                draw_pose_tools(ui, state, has_joint_limits(loaded), deepest_chain(nodes_of(loaded)));
            });
        });
}

/// The opened object's joints.
fn nodes_of(loaded: &LoadedObject) -> &[RenderModelPreviewNode] {
    match (loaded.objects.model_of(OPENED), &loaded.mesh) {
        (Some(model), _) if !model.nodes.is_empty() => &model.nodes,
        (_, Some(mesh)) => &mesh.nodes,
        (_, None) => &[],
    }
}

/// Whether the object's ragdoll says how far its joints turn.
fn has_joint_limits(loaded: &LoadedObject) -> bool {
    let unit = opened_definition(loaded).is_some_and(|definition| match &definition.role {
        ObjectRole::Unit(unit) => !unit.limits.is_empty(),
        ObjectRole::Plain
        | ObjectRole::Weapon(_)
        | ObjectRole::Equipment(_)
        | ObjectRole::Device(_)
        | ObjectRole::Projectile(_)
        | ObjectRole::Crate(_) => false,
    });
    unit || loaded.helpers.get().is_some_and(|helpers| !helpers.joint_limits.is_empty())
}

#[cfg(test)]
mod tests {
    use blam_render::rasterizer::rasterizer_vertex_definitions::VertexLayout;
    use blam_render::render_methods::render_method_submit::MaterialId;
    use blam_tags::math::real_math::Aabb;

    use super::*;

    /// The Material Editor's hover lights its material whole, through what
    /// hides it, and outlines it.
    #[test]
    fn the_highlight_has_a_depth_of_its_own_and_edges() {
        let mesh = highlight_mesh(vec![(0, PartChoice::All)], [255, 176, 32, 88]);
        assert!(!mesh.depth_test, "the highlight is not hidden by the picture's depth");
        assert_eq!(mesh.edge, Some([255, 255, 255, 255]));
        assert_eq!(mesh.fill, [255, 176, 32, 88]);
    }

    /// Hovering a material changes the picture where that material draws and
    /// nowhere else, in the tint with white edges, whatever stands before it:
    /// on the dark page and the light one, under Game Shaders, where the
    /// Materials card is: the plain look does not keep which shader a material
    /// came from. Where the material draws is taken from the model drawn with every other shader's parts left out.
    /// Each model skips without its game's kit or a GPU.
    #[test]
    fn the_highlight_lights_its_material_and_nothing_else() {
        use blam_render::harness::world_shot::WorldShot;
        use blam_render::main::preview_load::LoadOptions;

        use crate::app::model_preview::material_editor::EditorMaterial;
        use crate::app::model_preview::state::ModelShading;

        const SIZE: [u32; 2] = [640, 480];
        const TINT: egui::Color32 = egui::Color32::from_rgb(255, 176, 32);
        /// The edges are lines, which can fall a pixel or two past a part's
        /// silhouette.
        const EDGE: usize = 2;
        // The material lit, by the end of its path; empty for the largest of the opened object.
        // The Reach Warthog's tyre core sits inside its rubber.
        type Lit = (GameId, (&'static [u8; 4], &'static str), &'static str);
        let models: [Lit; 6] = [
            (GameId::HaloCe, (b"bipd", r"characters\cyborg\cyborg"), ""),
            (GameId::Halo2, (b"bipd", r"objects\characters\masterchief\masterchief"), ""),
            (GameId::Halo3, (b"bipd", r"objects\characters\masterchief\masterchief"), ""),
            (GameId::HaloReach, (b"bipd", r"objects\characters\spartans\spartans"), ""),
            (GameId::HaloReach, (b"vehi", r"objects\vehicles\human\warthog\warthog"), "warthog_tire"),
            (GameId::Halo4, (b"bipd", r"objects\characters\storm_masterchief\storm_masterchief"), ""),
        ];
        let differs = |a: &[u8], b: &[u8]| -> Vec<bool> {
            a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).map(|(a, b)| a[..3] != b[..3]).collect()
        };
        let grown = |mask: &[bool]| -> Vec<bool> {
            let [width, height] = SIZE.map(|edge| edge as usize);
            let near = |at: usize, end: usize| at.saturating_sub(EDGE)..=(at + EDGE).min(end - 1);
            (0..mask.len()).map(|at| near(at / width, height).any(|y| near(at % width, width).any(|x| mask[y * width + x]))).collect()
        };
        for (game, tag, material) in models {
            let mut state = ModelPreviewState::default();
            state.set_shading(ModelShading::GameShaders);
            let options = LoadOptions { game_shaders: state.game_shaders, ..LoadOptions::default() };
            let Some(mut shot) = WorldShot::object_with(game, tag, options) else { continue };
            let view = shot.opening_camera().view(GameRules::of(Some(game)).camera, SIZE);
            let studio = |state: &ModelPreviewState, visuals: &egui::Visuals| {
                Some(Arc::new(studio_input(state, &ViewportPrefs::default(), Some(game), visuals)))
            };
            let mut input = shot.input(view);
            input.studio = studio(&state, &egui::Visuals::dark());
            let frame = shot.frame(&input);
            let (key, footprint) = {
                let world = &shot.preview.world;
                let materials = editor_materials_of(&shot.preview);
                // How many corners of the opened object the highlight takes.
                let extent = |listed: &EditorMaterial| -> u32 {
                    let lit = highlighted_parts(world, listed, &frame);
                    lit.iter().filter(|(slot, _)| world.instances.get(*slot).object == Some(ObjectIndex(0))).map(|(slot, choice)| {
                        let parts = &world.assets.meshes[world.instances.get(*slot).mesh.0 as usize].desc.parts;
                        (0..=u16::MAX).zip(parts).filter(|(at, _)| match choice {
                            PartChoice::All => true,
                            PartChoice::Some(parts) => parts.contains(at),
                            PartChoice::None => false,
                        }).map(|(_, part)| part.index_count).sum::<u32>()
                    }).sum()
                };
                let named = materials.iter().filter(|listed| !listed.overlay && listed.path.to_ascii_lowercase().ends_with(material));
                let picked = named.max_by_key(|listed| extent(listed)).filter(|listed| extent(listed) > 0);
                let key = picked.unwrap_or_else(|| panic!("{game:?} {}: no material to light", tag.1)).key.clone();
                let of_key = |part: &MeshPart| {
                    let origin = world.assets.materials.get(part.material.0 as usize).and_then(|entry| entry.origin.as_ref());
                    origin.is_some_and(|origin| MaterialKey::new(origin.shader.group, origin.shader.name.as_str()) == key)
                };
                let set = &frame.visible.set;
                let mut own: Vec<(u32, Arc<[u16]>)> = Vec::new();
                for &(slot, _) in &set.instances {
                    let instance = world.instances.get(slot);
                    let shown = |at: u16| match (set.parts_of(slot), &instance.parts) {
                        (Some(parts), _) | (None, PartChoice::Some(parts)) => parts.contains(&at),
                        (None, PartChoice::All) => true,
                        (None, PartChoice::None) => false,
                    };
                    let parts = &world.assets.meshes[instance.mesh.0 as usize].desc.parts;
                    own.push((slot, (0..=u16::MAX).zip(parts).filter(|(at, part)| shown(*at) && of_key(part)).map(|(at, _)| at).collect()));
                }
                own.sort_by_key(|(slot, _)| *slot);
                // Solid colors every pixel it covers; the material's own
                // shading can match the page.
                let mut solid = ModelPreviewState::default();
                solid.set_shading(ModelShading::Solid);
                let mut alone = shot.input(view);
                alone.studio = studio(&solid, &egui::Visuals::dark());
                let only_own = shot.draw_changed(&alone, |frame| Arc::make_mut(&mut frame.visible).set.parts = own).ldr;
                let empty = shot.draw_changed(&alone, |frame| Arc::make_mut(&mut frame.visible).set.instances.clear()).ldr;
                (key, grown(&differs(&only_own, &empty)))
            };
            let lights = material_overlay(&mut None, &shot.preview, &key, &frame, Arc::default(), TINT, 1);
            for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
                let label = format!("{game:?} {} {} shaders {} dark {}", tag.1, key.path, state.game_shaders, visuals.dark_mode);
                let mut plain = shot.input(view);
                plain.studio = studio(&state, &visuals);
                let mut lit = shot.input(view);
                lit.studio = studio(&state, &visuals);
                lit.overlay = Arc::clone(&lights);
                let (plain, lit) = (shot.draw(&plain).ldr, shot.draw(&lit).ldr);

                let mask = differs(&plain, &lit);
                let changed = mask.iter().filter(|&&changed| changed).count();
                let outside = mask.iter().zip(&footprint).filter(|(changed, inside)| **changed && !**inside).count();
                let lit_pixels = || lit.as_chunks::<4>().0.iter().zip(&mask).filter(|(_, changed)| **changed).map(|(pixel, _)| pixel);
                let is_edge = |pixel: &[u8; 4]| pixel[..3].iter().all(|&channel| channel >= 240);
                let is_tinted = |pixel: &[u8; 4]| pixel[0] > pixel[2];
                let tinted = lit_pixels().filter(|pixel| is_tinted(pixel) || is_edge(pixel)).count();
                let fill = lit_pixels().filter(|pixel| is_tinted(pixel) && !is_edge(pixel)).count();
                eprintln!("{label}: {changed} lit, {outside} outside its material, {tinted} tinted, {fill} fill");
                assert!(changed > 200, "{label}: the highlight changed {changed} pixels");
                assert!(outside * 50 < changed, "{label}: {outside} of {changed} lit pixels are not its material's");
                assert!(tinted * 10 > changed * 9, "{label}: {tinted} of {changed} lit pixels are the tint or its edges");
                assert!(fill * 5 > changed, "{label}: only {fill} of {changed} lit pixels are fill");
            }
        }
    }

    #[test]
    fn a_deliberate_clip_deadline_is_paced_without_raising_the_stall_cap() {
        assert_eq!(object_interval(None, None), None);
        assert_eq!(object_interval(None, Some(0.125)), Some(Duration::from_millis(125)));
        assert_eq!(object_interval(None, Some(1.0)), Some(Duration::from_secs_f64(SLOW_CAP)));
        let background = Some(Duration::from_millis(33));
        assert_eq!(object_interval(background, Some(0.01)), background);
        assert_eq!(object_interval(Some(Duration::MAX), Some(0.125)), Some(Duration::MAX));
    }

    /// Five corners, of which the last belongs to no triangle.
    fn mesh(parts: Vec<MeshPart>) -> MeshDesc {
        let layout = VertexLayout { stride: 12, attributes: Vec::new() };
        MeshDesc::new(layout, vec![0_u8; 5 * 12], vec![0_u32, 1, 2, 2, 1, 3], parts, Aabb::default())
    }

    fn part(first: u32, count: u32) -> MeshPart {
        MeshPart::new(first, count, MaterialId(0))
    }

    /// The footer counts the corners its triangles use, each once, and a part
    /// that repeats another's triangles not at all.
    #[test]
    fn the_footer_counts_what_is_drawn() {
        let desc = mesh(vec![part(0, 3), part(3, 3), part(3, 3)]);
        assert_eq!(count_parts(&desc, desc.parts.iter()), [4, 2]);
        assert_eq!(count_parts(&desc, desc.parts[..1].iter()), [3, 1]);
        assert_eq!(count_parts(&desc, desc.parts[..0].iter()), [0, 0]);
        // Twenty decorators of one mesh.
        let desc = mesh(vec![MeshPart { instances: Some(3..23), ..part(0, 3) }]);
        assert_eq!(count_parts(&desc, desc.parts.iter()), [60, 20]);
    }

    /// Each menu switch reaches the renderer, but only where the game has it.
    #[test]
    fn a_switch_the_game_has_no_use_for_stays_as_it_starts() {
        let mut state = ModelPreviewState::default();
        let studio = |state: &ModelPreviewState, game| studio_input(state, &ViewportPrefs::default(), Some(game), &egui::Visuals::dark());
        let start = studio(&state, GameId::Halo2);
        assert_eq!((start.light, start.shown), (StudioLight::Camera, ShownModel::ByDistance));
        assert!(start.switches.prt && start.switches.bloom && !start.switches.self_shadow);

        (state.default_lights, state.visr, state.prt, state.active_camo) = (true, true, false, true);
        let halo2 = studio(&state, GameId::Halo2);
        assert_eq!(halo2.light, StudioLight::Default, "Default Lights wins over the camera's");
        assert!(halo2.switches.default_lights && halo2.switches.camo && !halo2.switches.prt && !halo2.switches.visr);
        let halo4 = studio(&state, GameId::Halo4);
        assert_eq!(halo4.light, StudioLight::Camera);
        assert!(halo4.switches.prt && !halo4.switches.default_lights);
        assert!(studio(&state, GameId::Halo3Odst).switches.visr);

        // The imposter over the far model over a level of detail.
        state.detail_level = Some(1);
        assert_eq!(studio(&state, GameId::Halo2).shown, ShownModel::Model);
        state.show_lod_model = true;
        assert_eq!(studio(&state, GameId::Halo3).shown, ShownModel::FarModel);
        state.show_imposter = true;
        assert_eq!(studio(&state, GameId::HaloReach).shown, ShownModel::Imposter);
    }

    /// Fade with distance on: the level of detail follows the distance. Off:
    /// the picked level is drawn whole.
    #[test]
    fn a_decorator_set_shows_its_level_while_it_does_not_fade() {
        let mut state = ModelPreviewState::default();
        state.decorator_layout.level = 2;
        let page = |state: &ModelPreviewState| studio_input(state, &ViewportPrefs::default(), Some(GameId::HaloReach), &egui::Visuals::dark()).decorators;
        assert_eq!(page(&state), DecoratorPage { fade: 1.0, sway: 1.0, level: Some(2) });
        (state.decorator_layout.fade, state.decorator_layout.sway) = (true, false);
        assert_eq!(page(&state), DecoratorPage { fade: 1.0, sway: 0.0, level: None });
    }

    /// One switch of the View and shading menus on a kit object of a game it applies to: what is set before either picture, and
    /// the flip.
    struct Toggle {
        toggle: &'static str,
        game: GameId,
        tag: (&'static [u8; 4], &'static str),
        setup: fn(&mut ModelPreviewState, &mut ViewportPrefs),
        flip: fn(&mut ModelPreviewState, &mut ViewportPrefs),
    }

    /// Each switch that reaches the renderer through the page's studio input changes the picture of an object it applies to, and
    /// the same input drawn twice does not. The object is loaded as the page's state after the case's setup asks: the shadings,
    /// the wireframe and back faces are the plain look's (Game Shaders off, the page's default), the rest the game's. Not here: the grid, which is a helper of the overlay
    /// (`viewport::tests::hiding_a_helper_changes_the_overlay_once_and_keeps_the_grid`); the projection and the layers, which the
    /// camera and the view input carry, not the studio. Each case skips without its game's kit or a GPU.
    #[test]
    fn every_view_toggle_changes_the_wgpu_picture() {
        use crate::app::model_preview::state::{ModelPreviewBackground, ModelShading};
        use blam_render::harness::world_shot::WorldShot;
        use blam_render::main::preview_load::LoadOptions;

        /// The fewest pixels a switch must change.
        const MIN_CHANGED: usize = 200;
        const SIZE: [u32; 2] = [320, 240];
        const CHIEF: &str = r"objects\characters\masterchief\masterchief";
        type Flip = fn(&mut ModelPreviewState, &mut ViewportPrefs);
        fn nothing(_: &mut ModelPreviewState, _: &mut ViewportPrefs) {}
        fn game_shaders(state: &mut ModelPreviewState, _: &mut ViewportPrefs) {
            state.set_shading(ModelShading::GameShaders);
        }
        // A switch of the plain look, which the page opens in.
        fn plain(toggle: &'static str, game: GameId, tag: (&'static [u8; 4], &'static str), flip: Flip) -> Toggle {
            Toggle { toggle, game, tag, setup: nothing, flip }
        }
        // A switch of the game's draw: Game Shaders on.
        fn toggle(toggle: &'static str, game: GameId, tag: (&'static [u8; 4], &'static str), flip: Flip) -> Toggle {
            Toggle { toggle, game, tag, setup: game_shaders, flip }
        }
        let cases = [
            plain("Shading: Solid", GameId::Halo3, (b"bipd", CHIEF), |state, _| {
                state.set_shading(ModelShading::Solid);
            }),
            plain("Shading: Wireframe", GameId::Halo3, (b"bipd", CHIEF), |state, _| {
                state.set_shading(ModelShading::Wireframe);
            }),
            plain("Wireframe", GameId::Halo3, (b"bipd", CHIEF), |state, _| {
                let on = state.wireframe_overlay();
                state.set_wireframe_overlay(!on);
            }),
            // The wireframe shading has no fill to hide the far side: its back edges draw only with Render Backfaces on.
            Toggle {
                setup: |state, _| {
                    state.set_shading(ModelShading::Wireframe);
                },
                ..plain("Render Backfaces", GameId::Halo3, (b"bipd", CHIEF), |state, _| state.show_backfaces = !state.show_backfaces)
            },
            toggle("Default Lights", GameId::Halo2, (b"bipd", CHIEF), |state, _| state.default_lights = !state.default_lights),
            toggle("PRT", GameId::Halo3, (b"bipd", CHIEF), |state, _| state.prt = !state.prt),
            // Taken only with Default Lights off, which place the lights themselves.
            toggle("Light Follows Camera", GameId::Halo2, (b"bipd", CHIEF), |state, _| {
                state.default_lights = false;
                state.light_follows_camera = !state.light_follows_camera;
            }),
            toggle("Active Camo", GameId::HaloCe, (b"bipd", r"characters\cyborg\cyborg"), |state, _| state.active_camo = !state.active_camo),
            toggle("Bloom", GameId::Halo3, (b"bipd", CHIEF), |state, _| state.bloom = !state.bloom),
            toggle("Self Shadow", GameId::Halo3, (b"bipd", CHIEF), |state, _| state.self_shadow = !state.self_shadow),
            toggle("Background Color: White", GameId::Halo3, (b"bipd", CHIEF), |_, prefs| prefs.background = ModelPreviewBackground::White),
            toggle("Background Color: Green Screen", GameId::Halo3, (b"bipd", CHIEF), |_, prefs| {
                prefs.background = ModelPreviewBackground::GreenScreen;
            }),
            toggle("Imposter", GameId::HaloReach, (b"vehi", r"objects\vehicles\covenant\banshee\banshee"), |state, _| {
                state.show_imposter = !state.show_imposter;
            }),
        ];
        let changed = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(a, b)| a[..3] != b[..3]).count();
        let mut failures = Vec::new();
        for case in &cases {
            let mut state = ModelPreviewState::default();
            let mut prefs = ViewportPrefs::default();
            (case.setup)(&mut state, &mut prefs);
            let options = LoadOptions { game_shaders: state.game_shaders, ..LoadOptions::default() };
            let Some(mut shot) = WorldShot::object_with(case.game, case.tag, options) else { continue };
            let view = shot.opening_camera().view(GameRules::of(Some(case.game)).camera, SIZE);
            let mut picture = |state: &ModelPreviewState, prefs: &ViewportPrefs| {
                let mut input = shot.input(view);
                input.studio = Some(Arc::new(studio_input(state, prefs, Some(case.game), &egui::Visuals::dark())));
                shot.draw(&input).ldr
            };
            let before = picture(&state, &prefs);
            let again = picture(&state, &prefs);
            (case.flip)(&mut state, &mut prefs);
            let after = picture(&state, &prefs);
            let (noise, toggled) = (changed(&before, &again), changed(&before, &after));
            eprintln!("{} ({:?}): {toggled} pixels changed; {noise} drawn again", case.toggle, case.game);
            if noise != 0 {
                failures.push(format!("{}: the same input drew {noise} pixels differently", case.toggle));
            }
            if toggled < MIN_CHANGED {
                failures.push(format!("{}: the switch changed {toggled} pixels", case.toggle));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

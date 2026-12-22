//! The selection: an ordered set of [`SubjectRef`]s and an anchor, changed
//! by clicks and box selects with Sapien's modifier rules, and the tab's
//! editor state that keeps it with its history. Owned by P1-C.
//!
//! Sapien's rules (PLAN §1.4):
//! - Halo 3 on (`sapien_selection_click_mcc` 0x1400E5EE0, `halo3.md` §3.1):
//!   no modifier selects only the clicked item, unless it is already
//!   selected; Shift adds; Ctrl (or Ctrl+Shift) toggles. Halo 4 / H2AMP's
//!   list and tree selection read the modifiers the same way
//!   (`sapien_get_modifier_flags` 0x1401dac30).
//! - Halo CE (sub_418AF0, `haloce.md` §4): Shift adds, Ctrl removes.
//! - Lock selection (H3 on, H2AMP 1047 read by `no_selection_task`): a
//!   click cannot change the selection.
//! - Box select (OD `bulk_selection_task`; CE's crosshair rubber band):
//!   release selects every element whose screen box lies inside the band.

use super::history::NavigationHistory;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_sim::render::render_view::{Mat4, View, mat_vec};
use blam_tags::math::real_math::Aabb;

/// What a click or a band does to the selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClickModifier {
    /// Select only what was hit.
    #[default]
    Replace,
    Add,
    Toggle,
    Remove,
}

impl ClickModifier {
    /// From the keys held: `shift` adds; `toggle_key` (Cmd on macOS, Ctrl
    /// elsewhere: the caller maps the platform) toggles, or removes under
    /// Halo CE's rule (`ctrl_removes`). Both held: toggle (H3), remove (CE).
    pub fn from_keys(shift: bool, toggle_key: bool, ctrl_removes: bool) -> ClickModifier {
        match (shift, toggle_key) {
            (_, true) if ctrl_removes => ClickModifier::Remove,
            (_, true) => ClickModifier::Toggle,
            (true, false) => ClickModifier::Add,
            (false, false) => ClickModifier::Replace,
        }
    }
}

/// An ordered set of subjects, no duplicates, and its anchor (the last one
/// clicked in, where a range or a gizmo starts).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    subjects: Vec<SubjectRef>,
    anchor: Option<SubjectRef>,
}

impl Selection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn single(subject: SubjectRef) -> Self {
        Self { subjects: vec![subject], anchor: Some(subject) }
    }

    /// `subjects` in order, repeats dropped; the anchor is the last.
    pub fn from_subjects(subjects: impl IntoIterator<Item = SubjectRef>) -> Self {
        let mut selection = Self::new();
        selection.set(subjects);
        selection
    }

    pub fn subjects(&self) -> &[SubjectRef] {
        &self.subjects
    }

    pub fn iter(&self) -> std::slice::Iter<'_, SubjectRef> {
        self.subjects.iter()
    }

    pub fn anchor(&self) -> Option<SubjectRef> {
        self.anchor
    }

    pub fn len(&self) -> usize {
        self.subjects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.subjects.is_empty()
    }

    pub fn contains(&self, subject: &SubjectRef) -> bool {
        self.subjects.contains(subject)
    }

    pub fn clear(&mut self) {
        self.subjects.clear();
        self.anchor = None;
    }

    /// Exactly `subjects`, in order, repeats dropped.
    pub fn set(&mut self, subjects: impl IntoIterator<Item = SubjectRef>) {
        self.clear();
        for subject in subjects {
            self.add(subject);
        }
    }

    /// `subject` added at the end (kept where it is when already in), and
    /// made the anchor.
    pub fn add(&mut self, subject: SubjectRef) {
        if !self.contains(&subject) {
            self.subjects.push(subject);
        }
        self.anchor = Some(subject);
    }

    /// `subject` taken out; whether it was in. The anchor moves to the last
    /// one left when it was the anchor.
    pub fn remove(&mut self, subject: &SubjectRef) -> bool {
        let Some(at) = self.subjects.iter().position(|s| s == subject) else { return false };
        self.subjects.remove(at);
        if self.anchor.as_ref() == Some(subject) {
            self.anchor = self.subjects.last().copied();
        }
        true
    }

    pub fn toggle(&mut self, subject: SubjectRef) {
        if !self.remove(&subject) {
            self.add(subject);
        }
    }

    /// A click on `hit` (`None`: on nothing) with `modifier`; with `locked`
    /// (Lock selection) nothing changes. Whether the selection changed.
    pub fn click(&mut self, hit: Option<SubjectRef>, modifier: ClickModifier, locked: bool) -> bool {
        if locked {
            return false;
        }
        let before = self.clone();
        match (modifier, hit) {
            // Sapien: only the clicked item, unless it is already selected
            // (the group stays, to be dragged).
            (ClickModifier::Replace, Some(subject)) if self.contains(&subject) => self.anchor = Some(subject),
            (ClickModifier::Replace, Some(subject)) => *self = Self::single(subject),
            (ClickModifier::Replace, None) => self.clear(),
            (ClickModifier::Add, Some(subject)) => self.add(subject),
            (ClickModifier::Toggle, Some(subject)) => self.toggle(subject),
            (ClickModifier::Remove, Some(subject)) => {
                self.remove(&subject);
            }
            // A modified click on nothing keeps the selection.
            (_, None) => {}
        }
        // What is selected, not where the anchor sits (as `EditorTabState::select`).
        self.subjects != before.subjects
    }

    /// A band released over `inside` (the subjects whose screen box lies in
    /// it) with `modifier`: Replace makes the selection exactly `inside` (an
    /// empty band clears it), Add adds each, Toggle toggles each, Remove
    /// removes each. With `locked` nothing changes. Whether it changed.
    pub fn apply_box(&mut self, inside: &[SubjectRef], modifier: ClickModifier, locked: bool) -> bool {
        if locked {
            return false;
        }
        let before = self.clone();
        match modifier {
            ClickModifier::Replace => self.set(inside.iter().copied()),
            ClickModifier::Add => inside.iter().for_each(|&s| self.add(s)),
            ClickModifier::Toggle => inside.iter().for_each(|&s| self.toggle(s)),
            ClickModifier::Remove => inside.iter().for_each(|s| {
                self.remove(s);
            }),
        }
        // What is selected, not where the anchor sits (as `EditorTabState::select`).
        self.subjects != before.subjects
    }

    /// Every subject through an edit's remap (`None` drops it), repeats
    /// merged.
    pub fn remap(&mut self, mut f: impl FnMut(SubjectRef) -> Option<SubjectRef>) {
        let anchor = self.anchor.and_then(&mut f);
        let subjects: Vec<SubjectRef> = self.subjects.iter().copied().filter_map(&mut f).collect();
        self.set(subjects);
        if anchor.is_some_and(|a| self.contains(&a)) {
            self.anchor = anchor;
        }
    }
}

/// A rectangle in a viewport's pixels: rect-relative, top-left origin, y
/// down (egui's).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ScreenRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl ScreenRect {
    /// The rectangle with corners `a` and `b`, either way round.
    pub fn from_corners(a: [f32; 2], b: [f32; 2]) -> Self {
        Self { min: [a[0].min(b[0]), a[1].min(b[1])], max: [a[0].max(b[0]), a[1].max(b[1])] }
    }

    pub fn contains_point(self, p: [f32; 2]) -> bool {
        (0..2).all(|i| self.min[i] <= p[i] && p[i] <= self.max[i])
    }

    /// Whether `other` lies wholly inside.
    pub fn contains(self, other: ScreenRect) -> bool {
        self.contains_point(other.min) && self.contains_point(other.max)
    }

    pub fn with_point(self, p: [f32; 2]) -> Self {
        Self { min: [self.min[0].min(p[0]), self.min[1].min(p[1])], max: [self.max[0].max(p[0]), self.max[1].max(p[1])] }
    }
}

/// Where `p` lands in `view`'s pixels (rect-relative, y down); `None` at or
/// behind the eye.
pub fn project_to_screen(view: &View, p: [f32; 3]) -> Option<[f32; 2]> {
    screen_from_clip(view.size, view.clip(p))
}

/// As [`project_to_screen`], reusing the view-projection for a batch of points.
pub(crate) fn project_with_matrix(matrix: &Mat4, size: [u32; 2], p: [f32; 3]) -> Option<[f32; 2]> {
    screen_from_clip(size, mat_vec(matrix, [p[0], p[1], p[2], 1.0]))
}

fn screen_from_clip(size: [u32; 2], clip: [f32; 4]) -> Option<[f32; 2]> {
    if clip[3] <= 1e-6 {
        return None;
    }
    let ndc = [clip[0] / clip[3], clip[1] / clip[3]];
    let [w, h] = size.map(|side| side.max(1) as f32);
    Some([(ndc[0] * 0.5 + 0.5) * w, (0.5 - ndc[1] * 0.5) * h])
}

/// The screen rectangle around `world`'s eight corners; `None` when the box
/// is empty or any corner lies behind the eye (a box the eye is in or
/// beside is never inside a band).
pub fn screen_box(view: &View, world: &Aabb) -> Option<ScreenRect> {
    if world.is_empty() {
        return None;
    }
    let mut rect: Option<ScreenRect> = None;
    for corner in 0..8 {
        let p = std::array::from_fn(|i| if corner & (1 << i) != 0 { world.max[i] } else { world.min[i] });
        let s = project_to_screen(view, p)?;
        rect = Some(rect.map_or(ScreenRect { min: s, max: s }, |r| r.with_point(s)));
    }
    rect
}

/// The candidates whose screen box lies wholly inside `band`, in the
/// candidates' order.
pub fn box_select(view: &View, band: ScreenRect, candidates: impl IntoIterator<Item = (SubjectRef, Aabb)>) -> Vec<SubjectRef> {
    let mut inside = Vec::new();
    for (subject, world) in candidates {
        if screen_box(view, &world).is_some_and(|r| band.contains(r)) && !inside.contains(&subject) {
            inside.push(subject);
        }
    }
    inside
}

/// The editor's per-tab state, kept with
/// `host::state::with_tab_state::<EditorTabState>` by tag key.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditorTabState {
    pub selection: Selection,
    pub history: NavigationHistory,
    /// Lock selection (H3 on): clicks and bands leave the selection.
    pub lock_selection: bool,
    /// The subject under the cursor, for the hover highlight.
    pub hover: Option<SubjectRef>,
}

impl EditorTabState {
    /// Make `next` the selection, recording the current one in the history
    /// when they differ. Whether it changed.
    pub fn select(&mut self, next: Selection) -> bool {
        if next.subjects == self.selection.subjects {
            self.selection.anchor = next.anchor;
            return false;
        }
        let previous = std::mem::replace(&mut self.selection, next);
        self.history.record(previous);
        true
    }

    /// A click, through the history (see [`Selection::click`]).
    pub fn click(&mut self, hit: Option<SubjectRef>, modifier: ClickModifier) -> bool {
        let mut next = self.selection.clone();
        next.click(hit, modifier, self.lock_selection);
        self.select(next)
    }

    /// A band, through the history (see [`Selection::apply_box`]).
    pub fn apply_box(&mut self, inside: &[SubjectRef], modifier: ClickModifier) -> bool {
        let mut next = self.selection.clone();
        next.apply_box(inside, modifier, self.lock_selection);
        self.select(next)
    }

    /// Back in the history; whether there was somewhere to go.
    pub fn back(&mut self) -> bool {
        match self.history.back(&self.selection) {
            Some(to) => {
                self.selection = to;
                true
            }
            None => false,
        }
    }

    /// Forward in the history; whether there was somewhere to go.
    pub fn forward(&mut self) -> bool {
        match self.history.forward(&self.selection) {
            Some(to) => {
                self.selection = to;
                true
            }
            None => false,
        }
    }

    /// The selection, history and hover through an edit's remap.
    pub fn remap(&mut self, mut f: impl FnMut(SubjectRef) -> Option<SubjectRef>) {
        self.selection.remap(&mut f);
        self.history.remap(&mut f);
        self.hover = self.hover.and_then(&mut f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::scenario::scenario_subjects::SubjectSource;
    use blam_tags::math::RealPoint3d;

    fn s(i: u32) -> SubjectRef {
        SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Scenery, block_index: i }
    }

    #[test]
    fn modifiers_map_as_sapien_reads_them() {
        assert_eq!(ClickModifier::from_keys(false, false, false), ClickModifier::Replace);
        assert_eq!(ClickModifier::from_keys(true, false, false), ClickModifier::Add);
        assert_eq!(ClickModifier::from_keys(false, true, false), ClickModifier::Toggle);
        assert_eq!(ClickModifier::from_keys(true, true, false), ClickModifier::Toggle, "H3: Ctrl+Shift toggles");
        assert_eq!(ClickModifier::from_keys(false, true, true), ClickModifier::Remove, "CE: Ctrl removes");
    }

    /// A plain click on an already selected item keeps the group (Sapien);
    /// control: on another item it replaces the group with that one.
    #[test]
    fn a_plain_click_keeps_a_selected_group_and_replaces_otherwise() {
        let mut sel = Selection::from_subjects([s(1), s(2), s(3)]);
        assert!(!sel.click(Some(s(2)), ClickModifier::Replace, false));
        assert_eq!(sel.subjects(), &[s(1), s(2), s(3)]);
        assert_eq!(sel.anchor(), Some(s(2)));
        assert!(sel.click(Some(s(9)), ClickModifier::Replace, false));
        assert_eq!(sel.subjects(), &[s(9)]);
        assert!(sel.click(None, ClickModifier::Replace, false), "a click on nothing clears");
        assert!(sel.is_empty());
    }

    /// H3's Ctrl toggles an item in and out; CE's Ctrl only removes (a
    /// second Ctrl-click does not put it back: the control).
    #[test]
    fn ctrl_toggles_in_halo3_and_removes_in_ce() {
        let mut h3 = Selection::from_subjects([s(1), s(2)]);
        h3.click(Some(s(2)), ClickModifier::from_keys(false, true, false), false);
        assert_eq!(h3.subjects(), &[s(1)]);
        h3.click(Some(s(2)), ClickModifier::from_keys(false, true, false), false);
        assert_eq!(h3.subjects(), &[s(1), s(2)]);
        let mut ce = Selection::from_subjects([s(1), s(2)]);
        ce.click(Some(s(2)), ClickModifier::from_keys(false, true, true), false);
        assert_eq!(ce.subjects(), &[s(1)]);
        ce.click(Some(s(2)), ClickModifier::from_keys(false, true, true), false);
        assert_eq!(ce.subjects(), &[s(1)], "CE's Ctrl never adds");
        let mut shift = Selection::single(s(1));
        shift.click(Some(s(4)), ClickModifier::Add, false);
        shift.click(None, ClickModifier::Add, false);
        assert_eq!(shift.subjects(), &[s(1), s(4)], "Shift adds; Shift on nothing keeps");
    }

    #[test]
    fn a_locked_selection_ignores_clicks_and_bands() {
        let mut sel = Selection::single(s(1));
        assert!(!sel.click(Some(s(2)), ClickModifier::Replace, true));
        assert!(!sel.click(None, ClickModifier::Replace, true));
        assert!(!sel.apply_box(&[], ClickModifier::Replace, true));
        assert_eq!(sel.subjects(), &[s(1)]);
    }

    /// A camera at the origin looking along +x; unit boxes ahead of it.
    fn view() -> View {
        let camera = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
        camera.view([800, 600])
    }

    fn unit_box(at: [f32; 3]) -> Aabb {
        Aabb { min: at.map(|v| v - 0.5), max: at.map(|v| v + 0.5) }
    }

    /// A band over the whole view selects all N boxes ahead; a band over
    /// empty sky selects none and, with Replace, clears (the control). A box
    /// beside or behind the eye is never inside.
    #[test]
    fn box_select_takes_exactly_the_boxes_inside_the_band() {
        let view = view();
        let ahead: Vec<(SubjectRef, Aabb)> = (0..5).map(|i| (s(i), unit_box([20.0, i as f32 * 2.0 - 4.0, 0.0]))).collect();
        let behind = (s(99), unit_box([-20.0, 0.0, 0.0]));
        let around_eye = (s(98), unit_box([0.2, 0.0, 0.0]));
        let mut candidates = ahead.clone();
        candidates.extend([behind, around_eye]);
        let whole = ScreenRect::from_corners([0.0, 0.0], [800.0, 600.0]);
        let inside = box_select(&view, whole, candidates.iter().copied());
        assert_eq!(inside, (0..5).map(s).collect::<Vec<_>>());
        let mut sel = Selection::single(s(42));
        assert!(sel.apply_box(&inside, ClickModifier::Replace, false));
        assert_eq!(sel.len(), 5);
        // A band in the top-left corner holds none of them.
        let empty = ScreenRect::from_corners([2.0, 2.0], [30.0, 30.0]);
        let none = box_select(&view, empty, candidates.iter().copied());
        assert!(none.is_empty());
        assert!(sel.apply_box(&none, ClickModifier::Replace, false));
        assert!(sel.is_empty(), "an empty band clears");
        // The middle box's own screen box sits around the view's centre.
        let middle = screen_box(&view, &ahead[2].1).expect("in front");
        assert!(middle.contains_point([400.0, 300.0]), "{middle:?}");
    }

    /// Through the tab state: each change goes into the history; back
    /// restores. Control: a click that changes nothing records nothing.
    #[test]
    fn the_tab_state_records_changes_only() {
        let mut tab = EditorTabState::default();
        assert!(tab.click(Some(s(1)), ClickModifier::Replace));
        assert!(tab.click(Some(s(2)), ClickModifier::Add));
        assert!(!tab.click(Some(s(2)), ClickModifier::Replace), "already selected: no change");
        assert!(tab.back());
        assert_eq!(tab.selection.subjects(), &[s(1)]);
        assert!(tab.back());
        assert!(tab.selection.is_empty());
        assert!(!tab.back(), "nothing before the first");
        assert!(tab.forward());
        assert_eq!(tab.selection.subjects(), &[s(1)]);
    }
}

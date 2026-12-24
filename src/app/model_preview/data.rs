//! What the page works out from an opened object: what of it can be chosen and what a choice shows ([`Offered`]), which of its clips
//! are for what a unit holds, and what its load has to say.

use std::collections::{BTreeSet, HashMap};

use blam_render::main::preview_load::LoadedPreview;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use blam_sim::animations::model_animations::AnimationGraphChain;
use blam_sim::models::models::{LoadedObject, ModelVariant, VariantRoll};
use blam_sim::models::render_model_markers::{ModelRegionSelection, RenderModelPreviewRegion};
use blam_sim::objects::object_definitions::ObjectModel;
use blam_sim::objects::object_placement::ObjectIndex;
use blam_sim::units::units::{Equippable, UnitHolds};
use blam_tags::animation::GraphMode;

use super::panel::notes::{Note, NoteLevel};

/// What an opened object offers to choose from: its variants, and the permutations of each region of its model.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct Offered<'a> {
    regions: Regions<'a>,
    variants: &'a [ModelVariant],
    default_variant: Option<usize>,
}

#[derive(Clone, Copy)]
enum Regions<'a> {
    Model(&'a ObjectModel),
    /// Of a mesh no render model tag gave (Campaign Evolved's Unreal meshes, a mesh without a tag).
    Mesh(&'a [RenderModelPreviewRegion]),
}

impl<'a> Offered<'a> {
    pub(in crate::app::model_preview) fn by(object: &'a LoadedObject) -> Self {
        let root = ObjectIndex(0);
        let model = object.objects.model_of(root).filter(|model| !model.regions.is_empty());
        let definition = object.objects.definition_of(root);
        Self {
            regions: match model {
                Some(model) => Regions::Model(model),
                None => Regions::Mesh(object.mesh.as_ref().map_or(&[][..], |mesh| &mesh.regions)),
            },
            variants: definition.map_or(&[][..], |definition| &definition.variants),
            // With no name asked for: the object's `default model variant`, else the model's first.
            default_variant: definition.and_then(|definition| definition.variant_index("")),
        }
    }

    /// The name of the variant at `index`; `""` for the base selection.
    pub(in crate::app::model_preview) fn variant_name(&self, index: Option<usize>) -> &'a str {
        index.and_then(|index| self.variants.get(index)).map_or("", |variant| &variant.name)
    }

    pub(in crate::app::model_preview) fn variant_named(&self, name: &str) -> Option<usize> {
        self.variants.iter().position(|variant| variant.name == name)
    }

    /// The region selection (shown or not, and the permutation, by region name) that selecting `variant` gives; `None` is the base
    /// selection. A region that draws nothing keeps the permutation it would draw first, for when it is shown by hand.
    pub(in crate::app::model_preview) fn selection(&self, variant: Option<usize>) -> HashMap<String, ModelRegionSelection> {
        match self.regions {
            Regions::Model(model) => {
                let variant = variant.and_then(|index| self.variants.get(index));
                let drawn = model.region_permutations(variant, VariantRoll::Likeliest);
                let choices = model.regions.iter().zip(drawn.iter().copied().chain(std::iter::repeat(None)));
                choices
                    .map(|(region, drawn)| {
                        let drawn = drawn.and_then(|index| region.permutations.get(usize::from(index)));
                        let permutation = match drawn {
                            Some(permutation) => permutation.name.clone(),
                            None => first_permutation(&region.permutations.iter().map(|permutation| permutation.name.as_str())),
                        };
                        (region.name.clone(), ModelRegionSelection { enabled: drawn.is_some(), permutation })
                    })
                    .collect()
            }
            Regions::Mesh(regions) => regions
                .iter()
                .map(|region| {
                    let permutation = first_permutation(&region.permutations.iter().map(String::as_str));
                    (region.name.clone(), ModelRegionSelection { enabled: true, permutation })
                })
                .collect(),
        }
    }

    /// The picks in `selections` that differ from what selecting `variant` gives: what the user changed by hand.
    pub(in crate::app::model_preview) fn picks_beyond(
        &self,
        variant: Option<usize>,
        selections: &HashMap<String, ModelRegionSelection>,
    ) -> HashMap<String, ModelRegionSelection> {
        let given = self.selection(variant);
        selections
            .iter()
            .filter(|(region, selection)| given.get(*region) != Some(*selection))
            .map(|(region, selection)| (region.clone(), selection.clone()))
            .collect()
    }

    /// Pick `picks` over `selections`, by name: a region the model does not have is left out, and a permutation it does not have
    /// leaves the region as its variant gives it (only a region hidden by hand stays hidden).
    pub(in crate::app::model_preview) fn pick_again(&self, selections: &mut HashMap<String, ModelRegionSelection>, picks: HashMap<String, ModelRegionSelection>) {
        for (region, pick) in picks {
            let Some(kept) = selections.get_mut(&region) else { continue };
            if self.has_permutation(&region, &pick.permutation) {
                *kept = pick;
            } else if !pick.enabled {
                kept.enabled = false;
            }
        }
    }

    fn has_permutation(&self, region: &str, permutation: &str) -> bool {
        match self.regions {
            Regions::Model(model) => model
                .regions
                .iter()
                .any(|other| other.name == region && other.permutations.iter().any(|other| other.name == permutation)),
            Regions::Mesh(regions) => regions
                .iter()
                .any(|other| other.name == region && other.permutations.iter().any(|other| other == permutation)),
        }
    }

    /// What to select of this load, `before` being the one it takes the place of, of which `selected` and `selections` are what is
    /// selected. `asked` names a variant (`""` for the base selection) and permutations picked over it, which go first; what is
    /// selected stays selected by name; and a first load starts at the default variant.
    pub(in crate::app::model_preview) fn carried_over(
        &self,
        before: Option<Offered<'_>>,
        selected: Option<usize>,
        selections: &HashMap<String, ModelRegionSelection>,
        asked: (Option<String>, Option<HashMap<String, ModelRegionSelection>>),
    ) -> (Option<usize>, HashMap<String, ModelRegionSelection>) {
        let (asked, asked_picks) = asked;
        let (name, picks) = match (asked, before) {
            (Some(name), _) => (Some(name), HashMap::new()),
            (None, Some(before)) => before.selected_by_name(self, selected, selections),
            (None, None) => (None, HashMap::new()),
        };
        let variant = match name {
            Some(name) if name.is_empty() => None,
            Some(name) => self.variant_named(&name).or(self.default_variant),
            None => self.default_variant,
        };
        let mut chosen = self.selection(variant);
        self.pick_again(&mut chosen, picks);
        self.pick_again(&mut chosen, asked_picks.unwrap_or_default());
        (variant, chosen)
    }

    /// What is selected here, by name, for `now`, a later load of the same tag: the variant whose permutations are the ones shown (the
    /// selected one first), else the selected one and the permutations picked over it.
    ///
    /// Nothing is selected of a variant that was deleted, and what is still shown is what it gave: the user picked none of that, so the
    /// object starts at its default.
    fn selected_by_name(
        &self,
        now: &Offered<'_>,
        selected: Option<usize>,
        selections: &HashMap<String, ModelRegionSelection>,
    ) -> (Option<String>, HashMap<String, ModelRegionSelection>) {
        let choices = [selected, None].into_iter().chain((0..self.variants.len()).map(Some));
        for choice in choices {
            if self.selection(choice) == *selections {
                return (Some(self.variant_name(choice).to_owned()), HashMap::new());
            }
        }
        if selected.is_none() && self.variants.iter().any(|variant| now.variant_named(&variant.name).is_none()) {
            return (None, HashMap::new());
        }
        (Some(self.variant_name(selected).to_owned()), self.picks_beyond(selected, selections))
    }
}

/// What the game's choosing of a first permutation falls back on: an ordinary one, as a name starting `~` keeps one out of it.
fn first_permutation<'a>(names: &(impl Iterator<Item = &'a str> + Clone)) -> String {
    names.clone().find(|name| !name.starts_with('~')).or_else(|| names.clone().next()).unwrap_or_default().to_owned()
}

/// Clips with empty hands are of this class, and those with a weapon in each hand of the other.
const UNARMED: &str = "unarmed";
const DUAL: &str = "dual";
/// A word of a clip's name that stands for every one.
const ANY: &str = "any";

/// What a unit's clips are named by for what it holds: the class (`unarmed` with empty hands, `dual` with both full) and the kind of
/// each weapon.
struct HeldWords<'a> {
    class: &'a str,
    kinds: Vec<&'a str>,
}

impl<'a> HeldWords<'a> {
    fn of(holds: &'a UnitHolds, primary: Option<&str>, secondary: Option<&str>) -> Self {
        let at = |path: &str, all: Vec<&'a Equippable>| all.into_iter().find(|held| held.option.path.eq_ignore_ascii_case(path));
        let first = primary.and_then(|path| at(path, holds.primaries()));
        let second = first.zip(secondary).and_then(|(first, path)| at(path, holds.secondaries(first)));
        match (first, second) {
            (Some(first), Some(second)) => Self { class: DUAL, kinds: vec![first.kind.as_str(), second.kind.as_str()] },
            (Some(first), None) => Self { class: &first.class, kinds: vec![first.kind.as_str()] },
            (None, _) => Self { class: UNARMED, kinds: Vec::new() },
        }
    }
}

/// The clips of an opened unit that are for something else than it holds, by their places in [`LoadedObject::entries`]. None with
/// empty hands, and none for an object that holds nothing.
pub(in crate::app::model_preview) fn hidden_clips(object: &LoadedObject, primary: Option<&str>, secondary: Option<&str>) -> BTreeSet<usize> {
    let Some(holds) = &object.holds else { return BTreeSet::new() };
    let known = holds.primaries();
    let classes = known.iter().map(|weapon| weapon.class.as_str()).chain([UNARMED, DUAL]).collect();
    let kinds = known.iter().map(|weapon| weapon.kind.as_str()).filter(|kind| !kind.is_empty()).collect();
    let held = HeldWords::of(holds, primary, secondary);
    let slotted = object.chain.as_deref().map(|chain| slotted_clips(chain, &held)).unwrap_or_default();
    clips_not_for(&object.entries, &held, &classes, &kinds, &slotted)
}

/// The clips the held class and kinds' own slots (actions and overlays of their `any` set) play, by name, whatever kind their names
/// give: the Assault Rifle's slot may point at `combat:rifle:br:fire_1`. Only a graph's own: what names another graph's clip is that
/// graph's to list.
fn slotted_clips(chain: &AnimationGraphChain, held: &HeldWords<'_>) -> BTreeSet<String> {
    let mut slotted = BTreeSet::new();
    for graph in &chain.graphs {
        slotted.extend(slotted_in(&graph.modes, held, |index| graph.clips.get(index).map(|clip| clip.name.as_str())));
    }
    slotted
}

/// [`slotted_clips`] of one graph, of whose own clips `clip_name` gives the name by number.
fn slotted_in<'a>(modes: &[GraphMode], held: &HeldWords<'_>, clip_name: impl Fn(usize) -> Option<&'a str>) -> Vec<String> {
    let classes = modes.iter().flat_map(|mode| &mode.weapon_classes).filter(|class| class.label == held.class);
    let kinds = classes.flat_map(|class| &class.weapon_types).filter(|kind| held.kinds.contains(&kind.label.as_str()));
    let sets = kinds.flat_map(|kind| &kind.sets).filter(|set| set.label == ANY);
    let slots = sets.flat_map(|set| set.actions.iter().chain(&set.overlays));
    let own = slots.filter(|slot| slot.animation.graph < 0);
    own.filter_map(|slot| clip_name(usize::try_from(slot.animation.index).ok()?)).map(str::to_owned).collect()
}

/// A clip is named `mode:class:kind:action`, without the kind where it is for all of them; Halo CE's is `seat class action`. A mode
/// without clips for the class held keeps all of its own, and what is under `any` is for anything, as the game's search falls through
/// to it.
fn clips_not_for(
    clips: &[PreviewAnimationEntry],
    held: &HeldWords<'_>,
    classes: &BTreeSet<&str>,
    kinds: &BTreeSet<&str>,
    slotted: &BTreeSet<String>,
) -> BTreeSet<usize> {
    if held.class == UNARMED {
        return BTreeSet::new();
    }
    let words: Vec<Vec<&str>> = clips.iter().map(|clip| clip.name.split([':', ' ']).collect()).collect();
    let modes: BTreeSet<&str> = words
        .iter()
        .filter_map(|words| match words[..] {
            [mode, class, _, ..] if class == held.class => Some(mode),
            _ => None,
        })
        .collect();
    let is_for_another = |words: &[&str]| {
        let [mode, class, rest @ ..] = words else { return false };
        if !modes.contains(mode) {
            return false;
        }
        let other_class = *class != held.class && classes.contains(class);
        let other_kind = match rest {
            [kind, _, ..] => kinds.contains(kind) && *kind != ANY && !held.kinds.contains(kind),
            _ => false,
        };
        other_class || (other_kind && (*class == held.class || *class == ANY))
    };
    // What the held weapon's own slots play is its, by any name.
    (0..clips.len()).filter(|index| !slotted.contains(&clips[*index].name) && is_for_another(&words[*index])).collect()
}

/// Where the clip called `clip` is among those of `object`, a new load. A unit that holds something else now takes the same clip of
/// another number (`idle%0`), else the idle of what it holds, in the same seat.
pub(in crate::app::model_preview) fn clip_after_load(object: &LoadedObject, clip: &str, primary: Option<&str>, secondary: Option<&str>) -> Option<usize> {
    let hidden = hidden_clips(object, primary, secondary);
    let shown = |is_it: &dyn Fn(&str) -> bool| {
        let mut clips = object.entries.iter().enumerate();
        clips.find(|(index, entry)| is_it(&entry.name) && !hidden.contains(index)).map(|(index, _)| index)
    };
    if let Some(same) = shown(&|name| name == clip) {
        return Some(same);
    }
    let class = HeldWords::of(object.holds.as_deref()?, primary, secondary).class;
    let stem = without_number(clip);
    let idle = match stem.split_once([':', ' ']) {
        Some((seat, _)) if stem.contains(':') => format!("{seat}:{class}:idle"),
        Some((seat, _)) => format!("{seat} {class} idle"),
        None => return shown(&|name| without_number(name) == stem),
    };
    shown(&|name| without_number(name) == stem).or_else(|| shown(&|name| without_number(name) == idle))
}

/// A clip with variations is listed by each: `idle%0`, `idle%1`.
fn without_number(clip: &str) -> &str {
    clip.split('%').next().unwrap_or(clip)
}

/// What a load has to say. All of it is of an object or a level that is drawn, so of parts that are not.
pub(in crate::app::model_preview) fn load_notes(loaded: &LoadedPreview) -> impl Iterator<Item = Note> + '_ {
    loaded.notes.iter().map(|text| Note { level: NoteLevel::Partial, text: text.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::models::models::{VariantChoice, VariantRegion};
    use blam_sim::objects::object_definitions::{ModelPermutation, ModelRegion};

    type Selections = HashMap<String, ModelRegionSelection>;

    fn model_of(permutations: &[&str]) -> ObjectModel {
        let region = |name: &str, permutations: &[&str]| ModelRegion {
            name: name.to_owned(),
            permutations: permutations.iter().map(|name| ModelPermutation { name: (*name).to_owned(), sections: vec![0] }).collect(),
        };
        ObjectModel { regions: vec![region("body", permutations), region("arm", &["base", "other"])], ..Default::default() }
    }

    /// Variants by name, each with the permutation it gives the `arm`.
    fn variants_of(variants: &[(&str, &str)]) -> Vec<ModelVariant> {
        let arm = |permutation: &str| VariantRegion {
            name: "arm".to_owned(),
            choices: vec![VariantChoice { permutation: Some(permutation.to_owned()), probability: 1.0, states: Vec::new() }],
            sort: 0.0,
        };
        variants.iter().map(|(name, permutation)| ModelVariant { name: (*name).to_owned(), regions: vec![arm(permutation)], ..Default::default() }).collect()
    }

    fn offered<'a>(model: &'a ObjectModel, variants: &'a [ModelVariant]) -> Offered<'a> {
        Offered { regions: Regions::Model(model), variants, default_variant: (!variants.is_empty()).then_some(0) }
    }

    fn first_load(now: Offered<'_>) -> (Option<usize>, Selections) {
        now.carried_over(None, None, &Selections::new(), (None, None))
    }

    /// A reload of the same model keeps the variant and the permutations
    /// picked by hand, by name, though the reload lists them in another
    /// order.
    #[test]
    fn a_reload_keeps_the_picked_variant_and_permutations_by_name() {
        let (model, variants) = (model_of(&["base", "damaged"]), variants_of(&[("default", "base"), ("mp", "other")]));
        let before = offered(&model, &variants);
        let (selected, selections) = first_load(before);
        assert_eq!(before.variant_name(selected), "default", "a fresh model starts at its default");
        assert_eq!(selections["body"].permutation, "base");

        // Pick `mp`, then `body`'s `damaged` by hand.
        let mut selections = before.selection(Some(1));
        selections.get_mut("body").unwrap().permutation = "damaged".to_owned();

        let (model, variants) = (model_of(&["base", "burnt", "damaged"]), variants_of(&[("mp", "other"), ("default", "base")]));
        let now = offered(&model, &variants);
        let (selected, selections) = now.carried_over(Some(before), Some(1), &selections, (None, None));
        assert_eq!(now.variant_name(selected), "mp");
        assert_eq!(selections["arm"].permutation, "other", "the variant's own pick");
        assert_eq!(selections["body"].permutation, "damaged", "the hand pick");
        assert!(selections.values().all(|selection| selection.enabled));
    }

    /// A permutation picked by hand that the reload no longer has (renamed
    /// or removed) falls back to what the variant gives; a region hidden by
    /// hand stays hidden; and a variant it no longer has gives the default.
    #[test]
    fn a_reload_drops_a_pick_the_model_no_longer_has() {
        let (model, variants) = (model_of(&["base", "damaged"]), variants_of(&[("default", "base"), ("mp", "other")]));
        let before = offered(&model, &variants);
        let (selected, mut selections) = first_load(before);
        selections.get_mut("body").unwrap().permutation = "damaged".to_owned();
        selections.get_mut("arm").unwrap().enabled = false;
        let broken = model_of(&["base", "broken"]);
        let now = offered(&broken, &variants);
        let (selected, selections) = now.carried_over(Some(before), selected, &selections, (None, None));
        assert_eq!(now.variant_name(selected), "default");
        assert_eq!(selections["body"], ModelRegionSelection { enabled: true, permutation: "base".to_owned() }, "the default permutation");
        assert!(!selections["arm"].enabled, "hidden by hand");

        let renamed = variants_of(&[("default", "base"), ("multiplayer", "other")]);
        let now = offered(&model, &renamed);
        let (selected, selections) = now.carried_over(Some(before), Some(1), &before.selection(Some(1)), (None, None));
        assert_eq!(now.variant_name(selected), "default");
        assert_eq!(selections["arm"].permutation, "base", "the mp variant's pick is not the user's");
    }

    /// After the variant shown was deleted nothing is selected, and the permutations it gave, with one picked over them, are still
    /// shown: the object starts at its default. The base selection with the same pick stays what it is.
    #[test]
    fn a_deleted_variant_leaves_no_picks_behind() {
        let (model, variants) = (model_of(&["base", "damaged"]), variants_of(&[("default", "base"), ("mp", "other")]));
        let before = offered(&model, &variants);
        let mut shown = before.selection(Some(1));
        shown.get_mut("body").unwrap().permutation = "damaged".to_owned();
        let left = variants_of(&[("default", "base")]);
        let (selected, selections) = offered(&model, &left).carried_over(Some(before), None, &shown, (None, None));
        assert_eq!(selected, Some(0));
        assert_eq!(selections["body"].permutation, "base");

        let (selected, selections) = before.carried_over(Some(before), None, &shown, (None, None));
        assert_eq!(selected, None);
        assert_eq!(selections["body"].permutation, "damaged");
    }

    /// With a rifle held its clips and those for anything are listed; a seat without any for it keeps all of its own.
    #[test]
    fn clips_of_what_is_not_held_are_hidden() {
        let names = [
            "combat:rifle:idle",
            "combat:rifle:pr:idle",
            "combat:rifle:br:idle",
            "combat:pistol:idle",
            "combat:any:airborne",
            "warthog_d:unarmed:idle",
            "berserk",
        ];
        let clip = |name: &&str| PreviewAnimationEntry { name: (*name).to_owned(), frame_count: 1, kind: "JMM", playable: true };
        let clips: Vec<_> = names.iter().map(clip).collect();
        let hidden = |class, kinds: &[&'static str]| {
            let held = HeldWords { class, kinds: kinds.to_vec() };
            let hidden =
                clips_not_for(&clips, &held, &BTreeSet::from(["rifle", "pistol", UNARMED, DUAL]), &BTreeSet::from(["pr", "br"]), &BTreeSet::new());
            hidden.into_iter().map(|index| names[index]).collect::<Vec<_>>()
        };
        assert_eq!(hidden("rifle", &["br"]), ["combat:rifle:pr:idle", "combat:pistol:idle"]);
        assert!(hidden(UNARMED, &[]).is_empty());
    }

    /// A clip the held weapon's own slot plays stays listed whatever kind its name gives: with the Assault Rifle held, the AR slot that
    /// plays `combat:rifle:br:fire_1` keeps it; a held sniper rifle has no such slot.
    #[test]
    fn a_clip_the_held_types_slot_names_stays_whatever_it_is_called() {
        use blam_tags::animation::{AnimationId, GraphAction, GraphSet, GraphWeaponClass, GraphWeaponType};

        let names = ["combat:rifle:ar:grip", "combat:rifle:br:fire_1", "combat:rifle:br:grip", "combat:rifle:sr:fire_1"];
        let kind = |label: &str, actions: Vec<GraphAction>| GraphWeaponType {
            label: label.to_owned(),
            sets: vec![GraphSet { label: ANY.to_owned(), actions, ..Default::default() }],
            ..Default::default()
        };
        let fire = GraphAction { label: "fire_1".to_owned(), animation: AnimationId { graph: -1, index: 1 }, ..Default::default() };
        let class = GraphWeaponClass {
            label: "rifle".to_owned(),
            weapon_types: vec![kind("ar", vec![fire]), kind("br", Vec::new()), kind("sr", Vec::new())],
            ..Default::default()
        };
        let modes = [GraphMode { label: "combat".to_owned(), weapon_classes: vec![class], ..Default::default() }];
        let entry = |name: &&str| PreviewAnimationEntry { name: (*name).to_owned(), frame_count: 1, kind: "JMM", playable: true };
        let clips: Vec<_> = names.iter().map(entry).collect();
        let hidden = |kind: &'static str| {
            let held = HeldWords { class: "rifle", kinds: vec![kind] };
            let slotted: BTreeSet<String> = slotted_in(&modes, &held, |index| names.get(index).copied()).into_iter().collect();
            clips_not_for(&clips, &held, &BTreeSet::from(["rifle", UNARMED, DUAL]), &BTreeSet::from(["ar", "br", "sr"]), &slotted)
        };
        assert_eq!(hidden("ar"), BTreeSet::from([2, 3]), "only the BR's own stay hidden");
        assert!(hidden("sr").contains(&1), "the AR's slot means nothing to a held sniper rifle");
    }

    /// Empty hands are `unarmed`, one weapon is its own class and kind, and a second one in the left hand makes the class `dual` with
    /// both kinds: the chief's graph names its two-handed clips `combat:dual:<kind>:…`. `BLAM_TEST_H3EK` names the kit.
    #[test]
    fn a_second_weapon_makes_the_class_dual() {
        use blam_sim::animations::clip_poses::ObjectClips;
        use blam_sim::objects::object_definitions::ObjectDefinition;
        use blam_sim::units::units::kit_equippables;
        use blam_tags::game::GameId;

        let Some(kit) = blam_sim::tag_files::test_kits::kit(GameId::Halo3) else { return };
        let tags = kit.tags();
        let biped = tags.runtime::<ObjectDefinition>((b"bipd", r"objects\characters\masterchief\masterchief"), &()).expect("the chief loads");
        let chain = ObjectClips::new(&tags).chain(&biped).expect("the chief has an animation graph");
        let holds = UnitHolds::read(&biped, &chain, &kit_equippables(&tags));

        let unarmed = HeldWords::of(&holds, None, None);
        assert_eq!((unarmed.class, unarmed.kinds.len()), (UNARMED, 0));

        let (primary, secondary) = holds
            .primaries()
            .into_iter()
            .find_map(|primary| holds.secondaries(primary).first().map(|secondary| (primary.clone(), (*secondary).clone())))
            .expect("the chief dual wields something");
        let single = HeldWords::of(&holds, Some(primary.option.path.as_str()), None);
        assert_eq!((single.class, single.kinds.clone()), (primary.class.as_str(), vec![primary.kind.as_str()]));

        let dual = HeldWords::of(&holds, Some(primary.option.path.as_str()), Some(secondary.option.path.as_str()));
        assert_eq!(dual.class, DUAL);
        assert_eq!(dual.kinds, [primary.kind.as_str(), secondary.kind.as_str()]);
    }

    /// A region shown that draws nothing starts at its first ordinary permutation; a `~` one only where it has no other.
    #[test]
    fn a_tilde_permutation_is_never_the_default() {
        assert_eq!(first_permutation(&["~hidden", "base"].into_iter()), "base");
        assert_eq!(first_permutation(&["~only"].into_iter()), "~only");
        assert_eq!(first_permutation(&std::iter::empty::<&str>()), "");
    }
}

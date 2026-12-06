//! Linking a pass's program, with the vertex attributes it binds, and the program cache.

use std::rc::Rc;
use crate::app::model_preview::renderer::RenderCore;
use super::{Gen3Pass, Gen3State, Linked};
use eframe::glow;
use eframe::glow::HasContext as _;
use std::collections::HashMap;
use std::sync::Arc;

/// Which attributes of the preview's vertex each semantic reads. The
/// translator names an ordinary semantic with its index whichever way the
/// shader spells it (`POSITION` and `POSITION0` are both `a_POSITION0`), so
/// one entry covers each.
const ATTRIBUTES: [(&str, &str); 7] = [
    ("a_POSITION0", "a_position"),
    ("a_TEXCOORD0", "a_texcoord"),
    ("a_NORMAL0", "a_normal"),
    ("a_TANGENT0", "a_tangent"),
    ("a_BINORMAL0", "a_binormal"),
    ("a_BLENDINDICES0", "a_node_indices"),
    ("a_BLENDWEIGHT0", "a_node_weights"),
];

/// Where `static_prt_*`'s coefficients arrive, past the preview's own.
pub(in crate::app::model_preview) const PRT_ATTRIBUTES: [u32; 3] = [11, 12, 13];

const PRT_NAMES: [&str; 3] = ["a_BLENDWEIGHT1", "a_BLENDWEIGHT2", "a_BLENDWEIGHT3"];

/// A linked pass and where its uniforms landed.
pub(in crate::app::model_preview) struct Gen3Program {
    linked: Linked,
}

impl std::ops::Deref for Gen3Program {
    type Target = Linked;

    fn deref(&self) -> &Linked {
        &self.linked
    }
}

impl Gen3State {
    /// Run `draw` with `pass`'s program, linking it the first time, and keep
    /// it for the next frame whatever `draw` returns. `None` when the pass
    /// does not link. The program leaves the cache while `draw` runs, so
    /// `draw` can use the renderer too.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn with_program<R>(
        &mut self,
        core: &mut RenderCore,
        gl: &glow::Context,
        pass: &Arc<Gen3Pass>,
        draw: impl FnOnce(&mut Self, &mut RenderCore, &Gen3Program) -> R,
    ) -> Option<R> {
        let program = unsafe { self.program(core, gl, pass) }?;
        Some(draw(self, core, &program))
    }

    /// `pass`'s program, linked the first time its source is asked for. It
    /// stays in the cache while lent, so a pass drawn inside another's draw
    /// finds it.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn program(
        &mut self,
        core: &mut RenderCore,
        gl: &glow::Context,
        pass: &Arc<Gen3Pass>,
    ) -> Option<Rc<Gen3Program>> {
        let key = Arc::as_ptr(pass) as usize;
        let known = match self.programs.get(&key) {
            Some((_, known)) => known.clone(),
            None => {
                // A new pass: the old ones only these entries still hold go.
                self.programs
                    .retain(|_, (held, _)| Arc::strong_count(held) > 1);
                let source = source_key(&pass.vertex, &pass.pixel);
                let known = match self.linked.get(source) {
                    Some(known) => known,
                    None => {
                        let linked = unsafe { link_pass(core, gl, pass) };
                        for evicted in self.linked.insert(source, linked.clone()) {
                            unsafe { gl.delete_program(evicted.program) };
                        }
                        linked
                    }
                };
                self.programs.insert(key, (Arc::clone(pass), known.clone()));
                known
            }
        };
        match known {
            Ok(program) => Some(program),
            Err(error) => {
                core.note(format!("a pass did not link: {error}"));
                None
            }
        }
    }
}

/// How many linked programs [`LinkedCache`] keeps past those in use.
pub(in crate::app::model_preview) const LINKED_KEPT: usize = 256;

/// A pass's stages, as [`LinkedCache`] knows them: a hash of both sources,
/// so the cache holds no copy of the source (often tens of kilobytes).
pub(in crate::app::model_preview) fn source_key(vertex: &str, pixel: &str) -> u128 {
    use std::hash::{Hash as _, Hasher as _};
    let half = |seed: u8| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        seed.hash(&mut hasher);
        vertex.hash(&mut hasher);
        pixel.hash(&mut hasher);
        hasher.finish()
    };
    (u128::from(half(0)) << 64) | u128::from(half(1))
}

/// The programs linked, by their stages' source: every resolve makes its
/// passes anew, so a model opened again, or another with the same shaders,
/// links none again. It keeps at most [`LINKED_KEPT`] that no pass holds,
/// the least lately used going first, so a long session does not keep every
/// program it ever linked.
pub(in crate::app::model_preview) struct LinkedCache<T> {
    entries: HashMap<u128, (Result<Rc<T>, String>, u64)>,
    clock: u64,
}

impl<T> Default for LinkedCache<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
        }
    }
}

impl<T> LinkedCache<T> {
    /// What linking `key`'s stages came to, if they were linked.
    pub(in crate::app::model_preview) fn get(&mut self, key: u128) -> Option<Result<Rc<T>, String>> {
        self.clock += 1;
        let clock = self.clock;
        self.entries.get_mut(&key).map(|(linked, used)| {
            *used = clock;
            linked.clone()
        })
    }

    /// Keep `linked` for `key`, and hand back the programs that leave to
    /// make room, for the caller to delete: only ones nothing else holds.
    pub(in crate::app::model_preview) fn insert(&mut self, key: u128, linked: Result<Rc<T>, String>) -> Vec<Rc<T>> {
        self.clock += 1;
        self.entries.insert(key, (linked, self.clock));
        let mut evicted = Vec::new();
        while self.entries.len() > LINKED_KEPT {
            let oldest = self
                .entries
                .iter()
                .filter(|(_, (linked, _))| {
                    linked
                        .as_ref()
                        .ok()
                        .is_none_or(|program| Rc::strong_count(program) == 1)
                })
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| *key);
            let Some(oldest) = oldest else {
                break;
            };
            if let Some((Ok(program), _)) = self.entries.remove(&oldest) {
                evicted.push(program);
            }
        }
        evicted
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// `pass`'s stages linked, with the attributes the preview's vertices bind.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
unsafe fn link_pass(
    core: &RenderCore,
    gl: &glow::Context,
    pass: &Gen3Pass,
) -> crate::app::model_preview::gen3::state::LinkedPass {
    unsafe {
        let stages = [
            (glow::VERTEX_SHADER, pass.vertex.as_str()),
            (glow::FRAGMENT_SHADER, pass.pixel.as_str()),
        ];
        let mut attributes = Vec::new();
        for (name, preview) in ATTRIBUTES {
            if let Some(location) = gl.get_attrib_location(core.program, preview) {
                attributes.push((location, name));
            }
        }
        attributes.extend(PRT_ATTRIBUTES.into_iter().zip(PRT_NAMES));
        attributes.extend(crate::app::model_preview::decorators::INSTANCE_ATTRIBUTES);
        match crate::app::model_preview::gl::link::link(gl, &stages, &attributes) {
            Ok(program) => Ok(Rc::new(Gen3Program {
                linked: Linked::new(program),
            })),
            Err(error) => {
                eprintln!("h3 program: {error}");
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_stages_find_one_key_and_other_stages_another() {
        assert_eq!(source_key("v", "p"), source_key("v", "p"));
        assert_ne!(source_key("v", "p"), source_key("v", "q"));
        // The split between the stages counts, not just their text together.
        assert_ne!(source_key("vp", ""), source_key("v", "p"));
    }

    #[test]
    fn the_cache_lets_the_least_lately_used_unheld_program_go_and_keeps_a_held_one() {
        let mut cache: LinkedCache<u32> = LinkedCache::default();
        let held = Rc::new(0);
        assert!(cache.insert(0, Ok(Rc::clone(&held))).is_empty());
        for key in 1..LINKED_KEPT as u128 {
            assert!(cache.insert(key, Ok(Rc::new(key as u32))).is_empty());
        }
        // Key 1 used lately, so key 2 is the oldest nothing holds.
        assert!(cache.get(1).is_some());
        let evicted = cache.insert(LINKED_KEPT as u128, Ok(Rc::new(7)));
        assert_eq!(evicted.iter().map(|program| **program).collect::<Vec<_>>(), [2]);
        assert_eq!(cache.len(), LINKED_KEPT);
        assert!(cache.get(0).is_some(), "the held program stays though oldest");
        assert!(cache.get(2).is_none());
    }
}

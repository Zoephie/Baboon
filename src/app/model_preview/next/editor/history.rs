//! Navigation history: back and forward through the selections (H2 on).
//!
//! Sapien keeps two deques in its editor facade (ODST `+184` / `+224`,
//! Halo 4 `+0xB8` / `+0xE0`). Back pops the back deque, pushes the current
//! entry onto the forward deque and navigates to what it popped; forward is
//! the mirror (ODST `editor_facade_navigate_back_mcc` 0x1400F9B30 /
//! `_forward_mcc` 0x1400F9C30; Reach 0x140104640; Halo 4 0x1401dc440 /
//! 0x1401dc540). A new selection goes onto the back deque and empties the
//! forward one, as every browser history does: Sapien's push site was not
//! found, so that rule is Baboon's reading of "history".

use std::collections::VecDeque;

use blam_sim::scenario::scenario_subjects::SubjectRef;

use super::selection::Selection;

/// The two deques.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NavigationHistory {
    back: VecDeque<Selection>,
    forward: VecDeque<Selection>,
}

impl NavigationHistory {
    /// Entries kept each way. Sapien's bound is not known.
    pub const LIMIT: usize = 64;

    /// A new selection replaced `previous`: `previous` goes onto the back
    /// deque and the forward deque empties.
    pub fn record(&mut self, previous: Selection) {
        self.forward.clear();
        if self.back.back() == Some(&previous) {
            return;
        }
        self.back.push_back(previous);
        while self.back.len() > Self::LIMIT {
            self.back.pop_front();
        }
    }

    /// Back from `current`: the selection to go to, `current` kept for
    /// forward; `None` when there is none.
    pub fn back(&mut self, current: &Selection) -> Option<Selection> {
        let to = self.back.pop_back()?;
        self.forward.push_back(current.clone());
        while self.forward.len() > Self::LIMIT {
            self.forward.pop_front();
        }
        Some(to)
    }

    /// Forward from `current`: the mirror of [`Self::back`].
    pub fn forward(&mut self, current: &Selection) -> Option<Selection> {
        let to = self.forward.pop_back()?;
        self.back.push_back(current.clone());
        while self.back.len() > Self::LIMIT {
            self.back.pop_front();
        }
        Some(to)
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Follow every entry to the corresponding rows in the current scenario.
    /// An entry whose rows were all deleted is dropped.
    pub fn remap(&mut self, mut f: impl FnMut(SubjectRef) -> Option<SubjectRef>) {
        for deque in [&mut self.back, &mut self.forward] {
            for entry in deque.iter_mut() {
                entry.remap(&mut f);
            }
            deque.retain(|entry| !entry.is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::scenario::scenario::PlacementSource;

    fn one(i: u32) -> Selection {
        Selection::single(SubjectRef::Placement { source: PlacementSource::Scenario, kind: ObjectType::Scenery, block_index: i })
    }

    /// A → B → C, back twice gives B then A, forward gives B again. Control:
    /// after going back and choosing a new selection, forward is empty.
    #[test]
    fn back_and_forward_restore_and_a_new_selection_clears_forward() {
        let mut history = NavigationHistory::default();
        history.record(one(0));
        history.record(one(1));
        let current = one(2);
        let b = history.back(&current).expect("back to B");
        assert_eq!(b, one(1));
        let a = history.back(&b).expect("back to A");
        assert_eq!(a, one(0));
        assert!(history.back(&a).is_none(), "nothing before A");
        assert_eq!(history.forward(&a), Some(one(1)));
        assert!(history.can_forward(), "C is still ahead");
        // A new selection from B: forward empties.
        history.record(one(1));
        assert!(!history.can_forward());
        assert!(history.forward(&one(7)).is_none());
    }

    #[test]
    fn the_deques_are_bounded_and_an_edit_remaps_them() {
        let mut history = NavigationHistory::default();
        for i in 0..(NavigationHistory::LIMIT as u32 + 10) {
            history.record(one(i));
        }
        assert_eq!(history.back.len(), NavigationHistory::LIMIT);
        assert_eq!(history.back.front(), Some(&one(10)), "the oldest went first");
        history.remap(|subject| {
            let block_index = subject.index()?;
            (block_index > 10).then(|| SubjectRef::Placement {
                source: PlacementSource::Scenario,
                kind: ObjectType::Scenery,
                block_index: block_index - 1,
            })
        });
        assert_eq!(history.back.len(), NavigationHistory::LIMIT - 1);
        assert_eq!(history.back.front(), Some(&one(10)), "scenery[11] is now scenery[10]");
    }
}

//! A game's own state for each of the renderer's slots, kept while the slot
//! holds the same model.

/// What a game keeps for one slot: its simulations, which start over when
/// the slot takes another model, and whatever else it keeps by geometry.
pub(in crate::app::model_preview) trait GameSlot: Default {
    /// Start the simulations over, for the slot's next model.
    fn restart(&mut self);
}

/// A game's state for each slot, with the slot's upload it is for: the core
/// counts the models each slot takes, and another count restarts it, as the
/// core's own simulations restart.
pub(in crate::app::model_preview) struct GameSlots<S> {
    slots: Vec<(Option<u64>, S)>,
}

impl<S> Default for GameSlots<S> {
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<S: GameSlot> GameSlots<S> {
    /// `slot`'s state for its `uploads`th model, started afresh if it was for
    /// another.
    pub(in crate::app::model_preview) fn of(&mut self, slot: usize, uploads: u64) -> &mut S {
        if self.slots.len() <= slot {
            self.slots.resize_with(slot + 1, || (None, S::default()));
        }
        let (upload, state) = &mut self.slots[slot];
        if *upload != Some(uploads) {
            state.restart();
            *upload = Some(uploads);
        }
        state
    }

    /// `slot`'s state as it is, whatever model it was for, without starting
    /// it over: for letting go of what it holds when the slot takes another
    /// game's model.
    pub(in crate::app::model_preview) fn held_mut(&mut self, slot: usize) -> Option<&mut S> {
        self.slots.get_mut(slot).map(|(_, state)| state)
    }

    /// `slot`'s state, if it is for the slot's `uploads`th model.
    #[cfg(test)]
    pub(in crate::app::model_preview) fn current(&self, slot: usize, uploads: u64) -> Option<&S> {
        let (upload, state) = self.slots.get(slot)?;
        (*upload == Some(uploads)).then_some(state)
    }
}

/// A game's size-keyed surfaces for each of the renderer's slots. One game
/// serves every pane of a GL context, so surfaces it kept once for all of
/// them would be rebuilt every frame by two panes of different sizes, and a
/// texture one pane held would be deleted under it by the other. Unlike
/// [`GameSlots`], nothing here starts over with the slot's next model: the
/// surfaces follow the pane's size, not what it shows.
pub(in crate::app::model_preview) struct SlotSurfaces<T> {
    slots: Vec<T>,
}

impl<T> Default for SlotSurfaces<T> {
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<T: Default> SlotSurfaces<T> {
    /// Trades `current` for `slot`'s own: called once before a slot draws,
    /// to put its surfaces where the game's draws read them, and once after,
    /// to put them back.
    pub(in crate::app::model_preview) fn swap(&mut self, slot: usize, current: &mut T) {
        if self.slots.len() <= slot {
            self.slots.resize_with(slot + 1, T::default);
        }
        std::mem::swap(&mut self.slots[slot], current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_slot_keeps_its_own_surfaces_between_its_draws() {
        let mut surfaces = SlotSurfaces::<Option<[i32; 2]>>::default();
        let mut current = None;
        // Slot 0 draws at one size and builds its surfaces.
        surfaces.swap(0, &mut current);
        current = Some([640, 480]);
        surfaces.swap(0, &mut current);
        // Slot 1, another size, finds none of slot 0's.
        surfaces.swap(1, &mut current);
        assert_eq!(current, None, "another slot does not see slot 0's surfaces");
        current = Some([200, 100]);
        surfaces.swap(1, &mut current);
        // Slot 0's next draw finds its own, at its size, still there.
        surfaces.swap(0, &mut current);
        assert_eq!(current, Some([640, 480]));
        surfaces.swap(0, &mut current);
        surfaces.swap(1, &mut current);
        assert_eq!(current, Some([200, 100]));
    }

    /// How many times a slot's state has started over.
    #[derive(Default)]
    struct Counted(u32);

    impl GameSlot for Counted {
        fn restart(&mut self) {
            self.0 += 1;
        }
    }

    #[test]
    fn a_slots_state_starts_over_for_each_model_it_takes() {
        let mut slots = GameSlots::<Counted>::default();
        assert_eq!(slots.of(1, 1).0, 1, "a slot's first model starts it");
        assert_eq!(slots.of(1, 1).0, 1, "the same model keeps it");
        assert_eq!(slots.of(0, 1).0, 1, "each slot keeps its own");
        assert_eq!(slots.of(1, 2).0, 2, "the slot's next model starts it over");
        assert!(
            slots.current(1, 1).is_none(),
            "nothing is kept for a model the slot let go"
        );
        assert_eq!(slots.current(1, 2).map(|state| state.0), Some(2));
        assert!(slots.current(5, 1).is_none());
    }

    /// What a slot holds can be reached to let it go without starting it
    /// over, and a slot the game never used holds nothing.
    #[test]
    fn a_slots_held_state_is_reached_without_starting_it_over() {
        let mut slots = GameSlots::<Counted>::default();
        slots.of(2, 1);
        assert_eq!(slots.held_mut(2).map(|state| state.0), Some(1), "not started again");
        assert!(slots.held_mut(7).is_none(), "a slot never used");
    }
}

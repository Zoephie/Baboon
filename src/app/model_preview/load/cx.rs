//! What every feature reader is handed: the tag reader, the model's markers and the preview being built.

use crate::app::model_preview::data::RenderModelPreviewMarker;
use blam_tags::TagFile;
use super::TagReader;

/// What a feature reader reads an object with: the kit, the object's tag, the
/// owner its features hang on, its markers and where `frame` places each, and
/// the name an attached object goes by (none for the previewed object).
pub(in crate::app::model_preview) struct LoadCx<'a, F> {
    pub(in crate::app::model_preview) reader: &'a TagReader,
    pub(in crate::app::model_preview) object: &'a TagFile,
    pub(in crate::app::model_preview) owner: u8,
    pub(in crate::app::model_preview) markers: &'a [RenderModelPreviewMarker],
    pub(in crate::app::model_preview) frame: &'a F,
    pub(in crate::app::model_preview) name: Option<&'a str>,
}

impl<F> Clone for LoadCx<'_, F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<F> Copy for LoadCx<'_, F> {}

impl<'a, F> LoadCx<'a, F> {
    /// The previewed object's own: its features hang on owner 0 and go by no
    /// name.
    pub(in crate::app::model_preview) fn own(
        reader: &'a TagReader,
        object: &'a TagFile,
        markers: &'a [RenderModelPreviewMarker],
        frame: &'a F,
    ) -> Self {
        Self { reader, object, owner: 0, markers, frame, name: None }
    }

    /// `found` renamed after this object when it is attached (see
    /// [`named`](crate::app::model_preview::common::attached::named)).
    pub(in crate::app::model_preview) fn named<T, I>(&self, found: I) -> impl Iterator<Item = T> + use<'a, T, F, I>
    where
        T: crate::app::model_preview::common::attached::Attached,
        I: IntoIterator<Item = T>,
    {
        crate::app::model_preview::common::attached::named(found, self.name)
    }
}

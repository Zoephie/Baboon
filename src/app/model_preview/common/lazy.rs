//! A thing made on first use that may fail to make: a GL program, target or
//! writer a driver might refuse. Once making it failed it is not asked for
//! again, so a driver that cannot is not retried (and nothing leaks) every
//! frame.

/// Not tried yet, tried and failed, or made.
#[derive(Debug, Default)]
pub(in crate::app::model_preview) enum Tried<T> {
    #[default]
    Untried,
    Failed,
    Made(T),
}

impl<T> Tried<T> {
    /// What was made, making it with `make` first if it was never tried; `None`
    /// once making it failed, now or before.
    pub(in crate::app::model_preview) fn get_or_try(&mut self, make: impl FnOnce() -> Option<T>) -> Option<&mut T> {
        if matches!(self, Self::Untried) {
            *self = make().map_or(Self::Failed, Self::Made);
        }
        self.made_mut()
    }

    /// What was made, if it was.
    pub(in crate::app::model_preview) fn made(&self) -> Option<&T> {
        match self {
            Self::Made(made) => Some(made),
            _ => None,
        }
    }

    /// What was made, if it was.
    pub(in crate::app::model_preview) fn made_mut(&mut self) -> Option<&mut T> {
        match self {
            Self::Made(made) => Some(made),
            _ => None,
        }
    }

    /// Whether it was made.
    pub(in crate::app::model_preview) fn is_made(&self) -> bool {
        matches!(self, Self::Made(_))
    }

    /// What was made, taken out and leaving `Failed` until the caller puts
    /// it back; `None`, and nothing changed, when nothing was made.
    pub(in crate::app::model_preview) fn take_made(&mut self) -> Option<T> {
        match std::mem::replace(self, Self::Failed) {
            Self::Made(made) => Some(made),
            other => {
                *self = other;
                None
            }
        }
    }

    /// What was made, for deleting with the context it was made in.
    pub(in crate::app::model_preview) fn into_made(self) -> Option<T> {
        match self {
            Self::Made(made) => Some(made),
            _ => None,
        }
    }
}

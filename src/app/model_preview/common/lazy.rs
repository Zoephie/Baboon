//! A thing made on first use that may fail to make: a GL program, target or
//! writer a driver might refuse. Once making it failed it is not asked for
//! again, so a driver that cannot is not retried (and nothing leaks) every
//! frame. Why it failed is kept, so the frame can say so each time it
//! draws without it.

/// Not tried yet, tried and failed (and why, when the maker said), or made.
#[derive(Debug, Default)]
pub(in crate::app::model_preview) enum Tried<T> {
    #[default]
    Untried,
    Failed(String),
    Made(T),
}

impl<T> Tried<T> {
    /// What was made, making it with `make` first if it was never tried; `None`
    /// once making it failed, now or before.
    pub(in crate::app::model_preview) fn get_or_try(&mut self, make: impl FnOnce() -> Option<T>) -> Option<&mut T> {
        self.get_or_explain(|| make().ok_or_else(String::new)).ok()
    }

    /// What was made, making it with `make` first if it was never tried; once
    /// making it failed, now or before, why it did.
    pub(in crate::app::model_preview) fn get_or_explain(
        &mut self,
        make: impl FnOnce() -> Result<T, String>,
    ) -> Result<&mut T, &str> {
        if matches!(self, Self::Untried) {
            *self = make().map_or_else(Self::Failed, Self::Made);
        }
        match self {
            Self::Made(made) => Ok(made),
            Self::Failed(why) => Err(why),
            Self::Untried => unreachable!("tried just now"),
        }
    }

    /// What was made, if it was.
    pub(in crate::app::model_preview) fn made(&self) -> Option<&T> {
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
        match std::mem::replace(self, Self::Failed(String::new())) {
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

#[cfg(test)]
mod tests {
    use super::Tried;

    /// A make that failed is not asked again, and its reason is kept for
    /// every later ask (WP19b-10: the frame notes it each time).
    #[test]
    fn a_failure_keeps_its_reason_and_is_not_retried() {
        let mut tried = Tried::<u32>::Untried;
        assert_eq!(tried.get_or_explain(|| Err("no vertex array".to_owned())), Err("no vertex array"));
        let mut asked = false;
        assert_eq!(
            tried.get_or_explain(|| {
                asked = true;
                Ok(1)
            }),
            Err("no vertex array")
        );
        assert!(!asked, "a failed make was tried again");
        assert!(matches!(&tried, Tried::Failed(why) if why == "no vertex array"));
        let mut made = Tried::<u32>::Untried;
        assert_eq!(made.get_or_explain(|| Ok(7)).copied(), Ok(7));
        assert_eq!(made.get_or_explain(|| Ok(8)).copied(), Ok(7), "a made value was made again");
        assert!(Tried::<u32>::Untried.get_or_try(|| None).is_none());
    }
}

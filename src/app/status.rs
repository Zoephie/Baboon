//! The status line: one message and what kind of message it is.
//!
//! The kind is set where the message is written, not worked out from its
//! words later, so the status bar can colour a failure and the sound player
//! can put its errors on their own line however a message is reworded. A
//! literal message is borrowed for free; a formatted one is moved in.

use std::borrow::Cow;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// The stamp the next message takes: 0 is the empty default's.
static NEXT_STAMP: AtomicU64 = AtomicU64::new(1);

/// What a status message reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum StatusKind {
    /// Progress or a result: what happened.
    #[default]
    Info,
    /// A caution or a refusal: nothing went wrong, but nothing was done, or
    /// not all of it.
    Warning,
    /// A failure.
    Error,
}

/// A status message and its kind. The default is an empty info line, which
/// the status bar shows as nothing.
///
/// Each message made carries a stamp of its own, so the same words raised
/// again (a second save of the same tag, a retried check failing the same
/// way) are a new message to time, though they compare equal.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct Status {
    text: Cow<'static, str>,
    kind: StatusKind,
    stamp: u64,
}

/// The words and the kind; not the stamp.
impl PartialEq for Status {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text && self.kind == other.kind
    }
}

impl Eq for Status {}

impl Status {
    pub(in crate::app) fn new(kind: StatusKind, text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            text: text.into(),
            kind,
            stamp: NEXT_STAMP.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// Whether `other` is this very message as it stands, not just the same
    /// words: the same message made once (or a copy of it), not since added
    /// to.
    pub(in crate::app) fn is_same_message(&self, other: &Self) -> bool {
        self.stamp == other.stamp && self == other
    }

    pub(in crate::app) fn info(text: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusKind::Info, text)
    }

    pub(in crate::app) fn warning(text: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusKind::Warning, text)
    }

    pub(in crate::app) fn error(text: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusKind::Error, text)
    }

    pub(in crate::app) fn text(&self) -> &str {
        &self.text
    }

    pub(in crate::app) fn kind(&self) -> StatusKind {
        self.kind
    }

    pub(in crate::app) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub(in crate::app) fn is_error(&self) -> bool {
        self.kind == StatusKind::Error
    }

    /// Blank the line.
    pub(in crate::app) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Add to the message, keeping its kind.
    pub(in crate::app) fn push_str(&mut self, more: &str) {
        self.text.to_mut().push_str(more);
    }

    /// Raise the kind to `kind` if it is worse than the current one: a
    /// result that gains a note of what failed reads as that failure.
    pub(in crate::app) fn escalate(&mut self, kind: StatusKind) {
        let rank = |kind: StatusKind| match kind {
            StatusKind::Info => 0,
            StatusKind::Warning => 1,
            StatusKind::Error => 2,
        };
        if rank(kind) > rank(self.kind) {
            self.kind = kind;
        }
    }
}

/// `write!` appends to the message, keeping its kind.
impl fmt::Write for Status {
    fn write_str(&mut self, more: &str) -> fmt::Result {
        self.push_str(more);
        Ok(())
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// Compares the text only, so a test can say what the line reads.
impl PartialEq<str> for Status {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

/// Compares the text only, so a test can say what the line reads.
impl PartialEq<&str> for Status {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

/// Compares the text only, so a test can say what the line reads.
impl PartialEq<String> for Status {
    fn eq(&self, other: &String) -> bool {
        self.text == other.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    /// The same words raised twice are two messages, so the status line
    /// times the second from when it was raised; a copy is the same message,
    /// and one added to is not.
    #[test]
    fn the_same_words_raised_again_are_a_new_message() {
        let first = Status::info("Saved objects\\x.weapon");
        let again = Status::info("Saved objects\\x.weapon");
        assert_eq!(first, again);
        assert!(!first.is_same_message(&again));
        let shown = first.clone();
        assert!(shown.is_same_message(&first));
        let mut grown = first.clone();
        grown.push_str(" (and more)");
        assert!(!shown.is_same_message(&grown));
    }

    #[test]
    fn appending_keeps_the_kind_and_escalating_only_raises_it() {
        let mut status = Status::error("Save failed");
        let reason = "disk full";
        let _ = write!(status, ": {reason}");
        assert_eq!(status, "Save failed: disk full");
        assert!(status.is_error());
        status.escalate(StatusKind::Warning);
        assert_eq!(status.kind(), StatusKind::Error);
        let mut status = Status::info("Saved");
        status.escalate(StatusKind::Warning);
        assert_eq!(status.kind(), StatusKind::Warning);
        status.clear();
        assert!(status.is_empty());
        assert_eq!(status.kind(), StatusKind::Info);
    }
}

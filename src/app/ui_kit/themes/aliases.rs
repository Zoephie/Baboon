//! The accessors in `ui_kit/style.rs` that return one token's colour, named
//! for where they are used (`save_error_text` is `status.error`). The Theme
//! Editor searches them, so an author who knows a feature's name finds its
//! token. `style.rs` writes the table with the accessors.

use super::Token;

/// Each accessor's name and the token it returns, by name: written with the
/// accessors themselves by `style.rs`'s `color_accessors!`.
pub(in crate::app) const ALIASES: &[(&str, Token)] = crate::app::ui_kit::style::COLOR_ACCESSORS;

/// The accessors that return `token`.
pub(in crate::app) fn of(token: Token) -> impl Iterator<Item = &'static str> {
    ALIASES
        .iter()
        .filter(move |(_, aliased)| *aliased == token)
        .map(|(name, _)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is in name order with each name once, as the editor lists
    /// a token's names.
    #[test]
    fn the_alias_table_is_sorted_by_name() {
        assert!(ALIASES.len() > 100, "the accessors are listed");
        assert!(ALIASES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }

    #[test]
    fn a_token_lists_its_aliases() {
        assert!(of(Token::StatusError).any(|name| name == "save_error_text"));
    }
}

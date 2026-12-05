//! The games' string text syntax, shared by the Strings editor, Find and
//! Replace in strings, and the string list transfers.

use blam_tags::string_list::TextSyntax;
use crate::core::game::GameId;
use std::path::Path;

/// The game's string text syntax, read once per definitions folder and game
/// from its `_meta.json`. Sources with no definitions folder of their own
/// read the bundled one; a game that can't be read gets only `&&` and
/// `&U+XXXX`.
pub(in crate::app) fn text_syntax(definitions_root: Option<&Path>, game: Option<GameId>) -> TextSyntax {
    static CACHE: crate::core::game_cache::DefinitionsCache<TextSyntax> = crate::core::game_cache::DefinitionsCache::new();
    let Some(game) = game else {
        return TextSyntax::unknown();
    };
    CACHE.get(definitions_root, game, |root| {
        TextSyntax::load(root.join(game.as_str())).unwrap_or_else(|error| {
            eprintln!("string text syntax for {}: {error}", game.as_str());
            TextSyntax::unknown()
        })
    })
}

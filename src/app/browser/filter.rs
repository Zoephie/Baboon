//! Browser filter parsing, warnings, and match computation.
//! It owns tag-browser filtering and presentation; source discovery, document loading, and edit application belong elsewhere.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) struct BrowserSearchScope {
    pub tags: bool,
    pub folders: bool,
    pub keywords: bool,
}
impl Default for BrowserSearchScope {
    fn default() -> Self {
        Self {
            tags: true,
            folders: false,
            keywords: false,
        }
    }
}
impl BrowserSearchScope {
    pub(in crate::app) fn hint(self) -> String {
        let names: Vec<_> = [
            (self.tags, "tags"),
            (self.folders, "folders"),
            (self.keywords, "keywords"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
        let targets = if names.len() == 3 {
            format!("{}, {} & {}", names[0], names[1], names[2])
        } else {
            names.join(" & ")
        };
        format!("search {targets}")
    }
}

pub(in crate::app) fn search_scope_controls(ui: &mut Ui, scope: &mut BrowserSearchScope) {
    ui.label(RichText::new("Search in").color(subtle_dark()));
    ui.baboon_checkbox(&mut scope.tags, "Tags");
    ui.baboon_checkbox(&mut scope.folders, "Folders");
    ui.baboon_checkbox(&mut scope.keywords, "Keywords");
    // A search always has at least one target.
    if !scope.tags && !scope.folders && !scope.keywords {
        scope.tags = true;
    }
}

/// Marks a search term as a keyword pill: it matches a tag or folder carrying
/// exactly that keyword, whatever the scope. Spaces inside the keyword are
/// [`KEYWORD_SPACE`] and bars [`KEYWORD_BAR`], so the term stays one word in
/// one `|` branch.
const KEYWORD_TERM: char = '\u{1}';
const KEYWORD_SPACE: char = '\u{2}';
const KEYWORD_BAR: char = '\u{3}';
/// Where any other whitespace in a pill's keyword is carried, offset by the
/// character's own code point so it comes back exactly. A no-break space
/// (Option+Space on macOS) or a pasted tab would otherwise split the pill
/// into two terms, as `split_whitespace` breaks on every Unicode space.
const KEYWORD_WHITESPACE_BASE: u32 = 0xF_0000;

/// `keyword` with the characters a query gives meaning to carried as ones
/// it does not, undone by [`keyword_term`].
fn escape_pill_keyword(keyword: &str) -> String {
    keyword
        .chars()
        .map(|character| match character {
            ' ' => KEYWORD_SPACE,
            '|' => KEYWORD_BAR,
            other if other.is_whitespace() => {
                char::from_u32(KEYWORD_WHITESPACE_BASE + other as u32).unwrap_or(KEYWORD_SPACE)
            }
            other => other,
        })
        .collect()
}

/// The search a box runs: its text, with each keyword pill required too.
/// The pills join every `|` branch, so `a | b` with a pill finds either with
/// that keyword.
pub(in crate::app) fn keyword_query(text: &str, pills: &[String]) -> String {
    let text = text.trim();
    if pills.is_empty() {
        return text.to_owned();
    }
    let terms: Vec<String> = pills
        .iter()
        .map(|pill| {
            let keyword = pill.trim().to_ascii_lowercase();
            format!("{KEYWORD_TERM}{}", escape_pill_keyword(&keyword))
        })
        .collect();
    let terms = terms.join(" ");
    // No text is the pills alone; without this the split below would drop
    // them as an empty side of `|`.
    if text.is_empty() {
        return terms;
    }
    // An empty side of `|` matches nothing, as it does without pills, rather
    // than becoming the pills alone and finding everything they tag.
    let branches: Vec<String> = text
        .split('|')
        .filter(|branch| !branch.trim().is_empty())
        .map(|branch| format!("{} {terms}", branch.trim()))
        .collect();
    // Text that is only bars is all empty sides, which match nothing. Kept
    // as the bars, so the search finds nothing as it does without pills;
    // an empty query would find every tag.
    if branches.is_empty() {
        return text.to_owned();
    }
    branches.join(" | ")
}

/// The keyword a pill's term asks for, or `None` for an ordinary term.
fn keyword_term(term: &str) -> Option<String> {
    term.strip_prefix(KEYWORD_TERM).map(|keyword| {
        keyword
            .chars()
            .map(|character| match character {
                KEYWORD_SPACE => ' ',
                KEYWORD_BAR => '|',
                other => (other as u32)
                    .checked_sub(KEYWORD_WHITESPACE_BASE)
                    .and_then(char::from_u32)
                    .filter(|original| original.is_whitespace())
                    .unwrap_or(other),
            })
            .collect()
    })
}

/// One term of a search: typed text, or a keyword pill's keyword. Told apart
/// once when the query is parsed; decoding a pill per entry tested was two
/// `String`s for every pill term on every entry.
enum Term {
    Text(String),
    Keyword(String),
}

/// Parsed once per search, then matched without per-entry lowercase strings.
pub(in crate::app) struct ScopedSearchQuery {
    branches: Vec<Vec<Term>>,
}
impl ScopedSearchQuery {
    pub(in crate::app) fn new(query: &str) -> Self {
        Self {
            branches: query
                .split('|')
                .map(|branch| {
                    branch
                        .split_whitespace()
                        .map(|term| {
                            let term = term.to_ascii_lowercase();
                            match keyword_term(&term) {
                                Some(keyword) => Term::Keyword(keyword),
                                None => Term::Text(term),
                            }
                        })
                        .collect()
                })
                .collect(),
        }
    }
    /// Whether the search holds a keyword pill, which finds folders by
    /// their own keywords whatever the scope.
    pub(in crate::app) fn has_keyword_pill(&self) -> bool {
        self.branches.iter().flatten().any(|term| matches!(term, Term::Keyword(_)))
    }
    fn matches(&self, matches_term: impl Fn(&Term) -> bool) -> bool {
        let mut had_term = false;
        for branch in &self.branches {
            had_term |= !branch.is_empty();
            if !branch.is_empty() && branch.iter().all(&matches_term) {
                return true;
            }
        }
        // No term at all matches everything, but only for a query with no
        // `|`: an empty side of one matches nothing, so a query of bars alone
        // finds nothing, as its warning says.
        !had_term && self.branches.len() <= 1
    }
    pub(in crate::app) fn entry(
        &self,
        entry: &TagEntry,
        scope: BrowserSearchScope,
        keywords: &[String],
    ) -> bool {
        self.entry_beneath(entry, scope, keywords, "")
    }
    /// [`Self::entry`] for a search of the folder `prefix` (its path and a
    /// separator, which `entry` lies beneath): folder terms match only the
    /// folders below it. Matched on the whole path, a folder tab's own name,
    /// or any folder above it, matched every tag in the tab.
    pub(in crate::app) fn entry_beneath(
        &self,
        entry: &TagEntry,
        scope: BrowserSearchScope,
        keywords: &[String],
        prefix: &str,
    ) -> bool {
        let split = entry.display_path.rfind(tag_path::SEPARATOR);
        let filename = split
            .map(|at| &entry.display_path[at + 1..])
            .unwrap_or(&entry.display_path);
        let parents = split.map(|at| &entry.display_path[..at]).unwrap_or("");
        let parents = below_prefix(parents, prefix).unwrap_or("");
        let group_bytes = entry.group_tag.to_be_bytes();
        let fourcc = std::str::from_utf8(&group_bytes).unwrap_or("");
        self.matches(|term| {
            let term = match term {
                Term::Keyword(keyword) => return keywords.contains(keyword),
                Term::Text(term) => term.as_str(),
            };
            (scope.tags
                && (search_term_matches(term, filename)
                    || (!term.starts_with('^')
                        && !term.ends_with('$')
                        && (search_term_matches(term, fourcc)
                            || search_term_matches(
                                term,
                                entry.group_name.as_deref().unwrap_or(""),
                            )))))
                || (scope.folders
                    && tag_path::segments(parents).any(|part| search_term_matches(term, part)))
                || (scope.keywords
                    && keywords
                        .iter()
                        .any(|keyword| search_term_matches(term, keyword)))
        })
    }
    /// Whether a tag's name, four-CC or group name matches: the tag
    /// browser's plain filter, with no folder or keyword scope.
    pub(in crate::app) fn tags_only(&self, entry: &TagEntry) -> bool {
        self.entry(entry, BrowserSearchScope::default(), &[])
    }
    /// Whether a folder matches the way [`Self::entry`] matches a tag: each
    /// term of a branch by the folder's name segments in `path` (Folders
    /// scope) or a substring of one of its own keywords (Keywords scope), and
    /// a keyword pill by an exact keyword whatever the scope. Name and
    /// keywords used to be two passes, each needing every term, and the
    /// keyword pass matched the typed text even with Keywords unchecked.
    pub(in crate::app) fn folder_entry(&self, path: &str, keywords: &[String], scope: BrowserSearchScope) -> bool {
        self.matches(|term| {
            let term = match term {
                Term::Keyword(wanted) => return keywords.contains(wanted),
                Term::Text(term) => term.as_str(),
            };
            (scope.folders && tag_path::segments(path).any(|part| search_term_matches(term, part)))
                || (scope.keywords && keywords.iter().any(|keyword| search_term_matches(term, keyword)))
        })
    }
    pub(in crate::app) fn folder(&self, path: &str) -> bool {
        self.matches(|term| match term {
            Term::Text(term) => tag_path::segments(path).any(|part| search_term_matches(term, part)),
            Term::Keyword(_) => false,
        })
    }
}
fn search_term_matches(term: &str, text: &str) -> bool {
    let start = term.starts_with('^');
    let end = term.ends_with('$') && term.len() > 1;
    let inner = term.trim_start_matches('^');
    let inner = if end {
        &inner[..inner.len().saturating_sub(1)]
    } else {
        inner
    };
    if inner.is_empty() {
        return true;
    }
    match (start, end) {
        (true, true) => text.eq_ignore_ascii_case(inner),
        (true, false) => text
            .get(..inner.len())
            .is_some_and(|text| text.eq_ignore_ascii_case(inner)),
        (false, true) => text
            .get(text.len().saturating_sub(inner.len())..)
            .is_some_and(|text| text.eq_ignore_ascii_case(inner)),
        (false, false) => contains_ignore_ascii_case(text, inner),
    }
}
pub(in crate::app) fn scoped_entry_matches(
    entry: &TagEntry,
    filter: &str,
    scope: BrowserSearchScope,
    keywords: &[String],
) -> bool {
    ScopedSearchQuery::new(filter).entry(entry, scope, keywords)
}
pub(in crate::app) fn scoped_folder_matches(path: &str, filter: &str) -> bool {
    ScopedSearchQuery::new(filter).folder(path)
}

/// The part of `path` below the folder `prefix` (its path and a separator,
/// compared without ASCII case), `""` for the folder itself, or `None` when
/// `path` is not in it. An empty prefix is the root, above everything.
pub(in crate::app) fn below_prefix<'p>(path: &'p str, prefix: &str) -> Option<&'p str> {
    if prefix.is_empty() {
        return Some(path);
    }
    if let Some(rest) = path.get(prefix.len()..)
        && path.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    {
        return Some(rest);
    }
    // The folder itself: its path is the prefix without the separator.
    let folder = &prefix[..prefix.len() - tag_path::SEPARATOR.len_utf8()];
    path.eq_ignore_ascii_case(folder).then_some("")
}

/// The prefix is normalized once by the search job, not once per tag.
pub(in crate::app) fn search_entry_is_beneath(entry: &TagEntry, prefix: &str) -> bool {
    prefix.is_empty()
        || (entry.display_path.len() > prefix.len()
            && entry
                .display_path
                .as_bytes()
                .iter()
                .take(prefix.len())
                .zip(prefix.as_bytes())
                .all(|(a, b)| a.eq_ignore_ascii_case(b)))
}

pub(in crate::app) fn node_matches(node: &TagTreeNode, entries: &[TagEntry], filter: &str) -> bool {
    node_holds_match(node, entries, &ScopedSearchQuery::new(filter))
}

pub(in crate::app) fn lazy_node_matches(
    node: &TagTreeNode,
    entries: &[TagEntry],
    filter: &str,
) -> bool {
    // Only show a folder node if it contains files whose NAME matches —
    // don't keep a folder open just because its own path contains the term.
    node_holds_match(node, entries, &ScopedSearchQuery::new(filter))
}

/// Whether any tag in `node` or beneath it matches, with the query parsed
/// once for the whole walk.
fn node_holds_match(node: &TagTreeNode, entries: &[TagEntry], query: &ScopedSearchQuery) -> bool {
    node.entries
        .iter()
        .any(|&index| entries.get(index).is_some_and(|entry| query.tags_only(entry)))
        || node
            .children
            .iter()
            .any(|child| node_holds_match(child, entries, query))
}

/// Whether `haystack` contains `needle`, ignoring ASCII case, without
/// lowercasing a copy of either. For filters that test every row, every frame.
pub(in crate::app) fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    needle.is_empty()
        || haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

/// Whether one tag matches the tag browser's filter. The grammar (all
/// case-insensitive): whitespace is AND (`elite arm`), `|` is OR
/// (`elite | rifle`), `^foo` anchors to the start of the filename and `foo$`
/// to its end, so `^foo$` is an exact filename match. A plain term matches
/// the filename, the group four-CC or the group name; an anchored term
/// matches the filename only, never a parent folder.
///
/// This parses `filter` on every call: a caller testing many tags builds
/// one [`ScopedSearchQuery`] and calls [`ScopedSearchQuery::tags_only`],
/// which every production caller does.
#[cfg(test)]
pub(in crate::app) fn entry_matches(entry: &TagEntry, filter: &str) -> bool {
    filter.is_empty() || ScopedSearchQuery::new(filter).tags_only(entry)
}

/// A human-readable warning for a degenerate browser filter, or `None` when it's
/// well-formed. The boolean grammar (space = AND, `|` = OR, `^`/`$` anchors) has
/// no hard syntax errors, so we flag the cases that silently misbehave: an empty
/// operand around `|`, and a term that is only an anchor.
pub(in crate::app) fn browser_filter_warning(filter: &str) -> Option<String> {
    let trimmed = filter.trim();
    if trimmed.is_empty() {
        return None;
    }
    let operands: Vec<&str> = trimmed.split('|').collect();
    if operands.len() > 1 && operands.iter().any(|operand| operand.trim().is_empty()) {
        return Some("empty term around '|' — that side matches nothing".to_owned());
    }
    for operand in &operands {
        for term in operand.split_whitespace() {
            // A lone `$` is literal text, as the matchers read it; only a
            // longer term ends in an anchor.
            let inner = term.trim_start_matches('^');
            let inner = if term.len() > 1 {
                inner.strip_suffix('$').unwrap_or(inner)
            } else {
                inner
            };
            if inner.is_empty() {
                return Some(format!("'{term}' is only an anchor — matches everything"));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::source::{TagEntry, TagEntryLocation};
    use std::path::PathBuf;

    /// The indices of the tags the browser's filter keeps, in order.
    fn compute_filter_matches(entries: &[TagEntry], filter: &str) -> Vec<usize> {
        let query = ScopedSearchQuery::new(filter);
        entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| query.tags_only(entry))
            .map(|(index, _)| index)
            .collect()
    }

    #[test]
    fn the_tag_filter_and_the_scoped_search_are_one_grammar() {
        let mut rifle = entry("objects\\weapons\\rifle.render_model", *b"mode");
        rifle.group_name = Some("render_model".into());
        for (filter, expected) in [
            ("rifle mode", true),
            ("RENDER_model", true),
            ("^rifle", true),
            ("^rifle.render_model$", true),
            ("model$", true),
            // Anchored terms test the filename only, never the group.
            ("^mode", false),
            // Parent folders are not part of a tag's name.
            ("weapons", false),
            ("pistol | rifle", true),
            ("", true),
        ] {
            assert_eq!(entry_matches(&rifle, filter), expected, "{filter:?}");
            assert_eq!(
                ScopedSearchQuery::new(filter).tags_only(&rifle),
                expected,
                "{filter:?}"
            );
        }
    }

    fn entry(display_path: &str, group: [u8; 4]) -> TagEntry {
        TagEntry {
            key: display_path.to_owned(),
            display_path: display_path.to_owned(),
            group_tag: u32::from_be_bytes(group),
            group_name: None,
            location: TagEntryLocation::LooseFile(tag_path::to_relative(display_path)),
        }
    }

    #[test]
    fn search_scopes_match_folders_keywords_and_combined_terms() {
        let e = entry("objects\\brute\\armor.bitmap", *b"bitm");
        let tags = BrowserSearchScope {
            tags: true,
            folders: false,
            keywords: false,
        };
        let folders = BrowserSearchScope {
            tags: false,
            folders: true,
            keywords: false,
        };
        let keywords = BrowserSearchScope {
            tags: false,
            folders: false,
            keywords: true,
        };
        let words = vec!["needs work".into(), "paddy".into()];
        assert!(scoped_entry_matches(&e, "armor", tags, &words));
        assert!(!scoped_entry_matches(&e, "brute", tags, &words));
        assert!(scoped_entry_matches(&e, "^BRUTE$", folders, &words));
        assert!(!scoped_entry_matches(&e, "armor", folders, &words));
        assert!(scoped_entry_matches(&e, "needs work", keywords, &words));
        assert!(!scoped_entry_matches(&e, "armor", keywords, &words));
        assert!(scoped_entry_matches(
            &e,
            "brute armor paddy",
            BrowserSearchScope {
                tags: true,
                folders: true,
                keywords: true
            },
            &words
        ));
        assert!(scoped_entry_matches(&e, "wrong | paddy", keywords, &words));
        assert_eq!(folders.hint(), "search folders");
        assert_eq!(
            BrowserSearchScope {
                tags: true,
                folders: false,
                keywords: true
            }
            .hint(),
            "search tags & keywords"
        );
        assert_eq!(BrowserSearchScope::default().hint(), "search tags");
    }

    #[test]
    fn scoped_cache_tracks_keyword_edits_and_keeps_empty_folder_matches() {
        let root =
            std::env::temp_dir().join(format!("baboon-folder-search-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("empty_brute/nested")).unwrap();
        let mut cache = FilterCache::default();
        let e = entry("objects\\armor.bitmap", *b"bitm");
        let mut keywords = std::collections::BTreeMap::new();
        cache.refresh_scoped(
            1,
            "brute",
            std::slice::from_ref(&e),
            false,
            Path::new(""),
            Some(&root),
            BrowserSearchScope {
                tags: false,
                folders: true,
                keywords: false,
            },
            &keywords,
        );
        assert!(cache.entries.is_empty());
        assert_eq!(cache.tree.children[0].label, "empty_brute");
        assert_eq!(cache.tree.children[0].children[0].label, "nested");
        let keyword_scope = BrowserSearchScope {
            tags: false,
            folders: false,
            keywords: true,
        };
        cache.refresh_scoped(
            1,
            "wip",
            std::slice::from_ref(&e),
            false,
            Path::new("objects"),
            None,
            keyword_scope,
            &keywords,
        );
        assert!(cache.entries.is_empty());
        keywords.insert(e.key.clone(), vec!["wip".into()]);
        cache.refresh_scoped(
            1,
            "wip",
            std::slice::from_ref(&e),
            false,
            Path::new("objects"),
            None,
            keyword_scope,
            &keywords,
        );
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.tree.entries, vec![0]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A folder carrying a keyword is found by a keyword search, though no
    /// tag in it carries the keyword and its name does not match.
    #[test]
    fn keyword_search_finds_folders_by_their_own_keywords() {
        let root =
            std::env::temp_dir().join(format!("baboon-folder-keywords-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("objects/jiralhanae")).unwrap();
        std::fs::create_dir_all(root.join("objects/elite")).unwrap();
        let mut keywords = std::collections::BTreeMap::new();
        keywords.insert(
            crate::core::tag_key::folder_entry_key(&root, "objects\\jiralhanae"),
            vec!["brute".to_owned()],
        );
        let mut cache = FilterCache::default();
        cache.refresh_scoped(
            1,
            "brute",
            &[entry("objects\\armor.bitmap", *b"bitm")],
            false,
            Path::new(""),
            Some(&root),
            BrowserSearchScope {
                tags: false,
                folders: false,
                keywords: true,
            },
            &keywords,
        );
        assert!(cache.entries.is_empty());
        let objects = &cache.tree.children[0];
        assert_eq!(objects.label, "objects");
        let labels: Vec<_> = objects.children.iter().map(|node| node.label.as_str()).collect();
        assert_eq!(labels, ["jiralhanae"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// In a folder tab, a Folders-scope term matches only the folders below
    /// the tab: its own name, or a folder above it, matched every tag in it.
    #[test]
    fn a_folder_tab_search_matches_only_folders_below_the_tab() {
        let rifle = entry(r"objects\weapons\rifle\assault.weapon", *b"weap");
        let scope = BrowserSearchScope { tags: false, folders: true, keywords: false };
        let tab = r"objects\weapons\";
        let query = |text: &str| ScopedSearchQuery::new(text);
        assert!(!query("weapons").entry_beneath(&rifle, scope, &[], tab), "the tab's own name");
        assert!(!query("objects").entry_beneath(&rifle, scope, &[], tab), "a folder above the tab");
        assert!(query("rifle").entry_beneath(&rifle, scope, &[], tab), "a folder below it");
        assert!(query("weapons").entry(&rifle, scope, &[]), "from the root, every folder counts");
        assert_eq!(below_prefix(r"objects\weapons\rifle", tab), Some("rifle"));
        assert_eq!(below_prefix(r"Objects\Weapons", tab), Some(""), "the tab folder itself");
        assert_eq!(below_prefix("objects", tab), None);
        assert_eq!(below_prefix(r"objects\weaponsmith", tab), None);
    }

    /// A folder matches as a tag does: text by its name only under Folders
    /// and by its keywords only under Keywords, and a pill by an exact
    /// keyword. With the default (Tags only) scope, text plus a pill found a
    /// folder whose keywords merely contained the text.
    #[test]
    fn a_folder_matches_text_and_pills_by_the_search_scope() {
        let keywords = ["wip".to_owned(), "rockface".to_owned()];
        let query = ScopedSearchQuery::new(&keyword_query("rock", &["wip".to_owned()]));
        let tags_only = BrowserSearchScope::default();
        assert!(!query.folder_entry("drafts", &keywords, tags_only));
        let keywords_scope = BrowserSearchScope { tags: false, folders: false, keywords: true };
        assert!(query.folder_entry("drafts", &keywords, keywords_scope));
        let folders_scope = BrowserSearchScope { tags: false, folders: true, keywords: false };
        assert!(!query.folder_entry("drafts", &keywords, folders_scope), "no name has rock");
        assert!(query.folder_entry("rocks", &keywords, folders_scope), "named and tagged");
        assert!(!query.folder_entry("rocks", &[], folders_scope), "the pill needs its keyword");
    }

    /// A pill whose keyword holds a no-break space or a tab still matches
    /// that keyword, rather than splitting into two terms.
    #[test]
    fn a_pill_with_other_whitespace_still_matches_its_keyword() {
        let tag = entry("objects\\crate.model", *b"mode");
        let scope = BrowserSearchScope::default();
        for keyword in ["needs\u{a0}work", "needs\twork"] {
            let pill = keyword_query("", &[keyword.to_owned()]);
            assert!(scoped_entry_matches(&tag, &pill, scope, &[keyword.to_owned()]), "{keyword:?}");
            assert!(!scoped_entry_matches(&tag, &pill, scope, &["needs".to_owned()]), "{keyword:?}");
        }
    }

    /// A keyword pill matches its keyword exactly, whatever the scope:
    /// "wip" doesn't find "wip-old", and typed text still has to match too.
    /// A folder carrying it is found by its own keywords.
    #[test]
    fn keyword_pills_match_exactly_and_combine_with_typed_text() {
        let wip = entry("objects\\wip.model", *b"mode");
        let old = entry("objects\\old.model", *b"mode");
        let scope = BrowserSearchScope::default();
        let wip_keywords = ["wip".to_owned(), "to be deleted".to_owned()];
        let old_keywords = ["wip-old".to_owned()];
        let pill = keyword_query("", &["WIP".to_owned()]);
        assert!(scoped_entry_matches(&wip, &pill, scope, &wip_keywords));
        assert!(!scoped_entry_matches(&old, &pill, scope, &old_keywords));
        let spaced = keyword_query("", &["To Be Deleted".to_owned()]);
        assert!(scoped_entry_matches(&wip, &spaced, scope, &wip_keywords));
        let barred = keyword_query("", &["wip|old".to_owned()]);
        assert!(!scoped_entry_matches(&old, &barred, scope, &old_keywords), "a bar is no `|`");
        assert!(scoped_entry_matches(&old, &barred, scope, &["wip|old".to_owned()]));
        let with_text = keyword_query("old", &["wip".to_owned()]);
        assert!(!scoped_entry_matches(&wip, &with_text, scope, &wip_keywords));
        let either = keyword_query("wip | old", &["wip".to_owned()]);
        assert!(scoped_entry_matches(&wip, &either, scope, &wip_keywords));
        // An empty side of `|` finds nothing, not everything with the pill.
        let open_bar = keyword_query("old |", &["wip".to_owned()]);
        assert!(!scoped_entry_matches(&wip, &open_bar, scope, &wip_keywords));
        assert!(!scoped_folder_matches("wip", &pill), "a pill never matches a folder's name");
        assert_eq!(keyword_query(" plain ", &[]), "plain");
        // Text that is only bars finds nothing, pills or not, rather than
        // dropping the pills and finding every tag.
        for bars in ["|", "| |", " | "] {
            let only_bars = keyword_query(bars, &["wip".to_owned()]);
            assert!(!scoped_entry_matches(&wip, &only_bars, scope, &wip_keywords), "{bars:?}");
            assert!(!scoped_entry_matches(&old, &only_bars, scope, &old_keywords), "{bars:?}");
        }

        let root =
            std::env::temp_dir().join(format!("baboon-keyword-pills-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("objects/drafts")).unwrap();
        let mut keywords = std::collections::BTreeMap::new();
        keywords.insert(
            crate::core::tag_key::folder_entry_key(&root, "objects\\drafts"),
            vec!["wip".to_owned()],
        );
        keywords.insert(wip.key.clone(), vec!["wip".to_owned()]);
        let mut cache = FilterCache::default();
        cache.refresh_scoped(
            1,
            &pill,
            &[wip.clone(), old],
            false,
            Path::new(""),
            Some(&root),
            BrowserSearchScope { tags: true, folders: false, keywords: true },
            &keywords,
        );
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries[0].key, wip.key);
        let objects = &cache.tree.children[0];
        let labels: Vec<_> = objects.children.iter().map(|node| node.label.as_str()).collect();
        assert_eq!(labels, ["drafts"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn matches_filename_not_parent_folders() {
        let entries = vec![
            entry("floodcombat_elite\\garbage\\hg_arm\\hg_arm.model", *b"mode"),
            entry("characters\\elite\\elite.model", *b"mode"),
        ];
        // "elite" should match only the tag whose *filename* contains it.
        let matches = compute_filter_matches(&entries, "elite");
        assert_eq!(matches, vec![1]);
    }

    #[test]
    fn matches_group_tag_and_is_case_insensitive() {
        let entries = vec![
            entry("fx\\spark.effect", *b"effe"),
            entry("weapons\\rifle.weapon", *b"weap"),
        ];
        // Group four-CC match, regardless of query case.
        assert_eq!(compute_filter_matches(&entries, "WEAP"), vec![1]);
    }

    #[test]
    fn reference_input_uses_fourcc_and_backslash_path_without_extension() {
        let e = entry("objects\\weapons\\rifle\\rifle.weapon", *b"weap");
        // "weap" four-CC, backslash path, extension stripped.
        assert_eq!(
            entry_reference_input(&e),
            "weap:objects\\weapons\\rifle\\rifle"
        );
    }

    #[test]
    fn malformed_filter_warnings() {
        // Well-formed filters: no warning.
        assert!(browser_filter_warning("").is_none());
        assert!(browser_filter_warning("elite").is_none());
        assert!(browser_filter_warning("arm | rifle").is_none());
        assert!(browser_filter_warning("^elite.model$").is_none());
        assert!(browser_filter_warning("weapon$").is_none());
        // Empty OR operand.
        assert!(browser_filter_warning("foo |").is_some());
        assert!(browser_filter_warning("a || b").is_some());
        // Anchor-only term.
        assert!(browser_filter_warning("^").is_some());
        assert!(browser_filter_warning("foo ^").is_some());
        assert!(browser_filter_warning("^$").is_some());
        // A lone `$` is literal text to the matchers, so it is no anchor.
        assert!(browser_filter_warning("$").is_none());
        assert!(browser_filter_warning("foo $").is_none());
        // Bars alone are warned about, and find nothing, as the warning says.
        let rifle = entry("weapons\\rifle.weapon", *b"weap");
        for bars in ["|", "| |", " | "] {
            assert!(browser_filter_warning(bars).is_some(), "{bars:?}");
            assert!(compute_filter_matches(std::slice::from_ref(&rifle), bars).is_empty(), "{bars:?}");
            assert!(!scoped_folder_matches("weapons", bars), "{bars:?}");
        }
    }

    #[test]
    fn boolean_and_or_and_anchors() {
        let entries = vec![
            entry("characters\\elite\\elite_arm.model", *b"mode"),
            entry("characters\\elite\\elite.model", *b"mode"),
            entry("weapons\\rifle.weapon", *b"weap"),
        ];
        // AND: both terms must match the same entry.
        assert_eq!(compute_filter_matches(&entries, "elite arm"), vec![0]);
        // OR: either side matches.
        assert_eq!(compute_filter_matches(&entries, "arm | rifle"), vec![0, 2]);
        // Prefix anchor on filename.
        assert_eq!(compute_filter_matches(&entries, "^elite_"), vec![0]);
        // Suffix anchor on filename.
        assert_eq!(compute_filter_matches(&entries, "weapon$"), vec![2]);
        // Exact filename anchor.
        assert_eq!(compute_filter_matches(&entries, "^elite.model$"), vec![1]);
    }

    #[test]
    fn folder_hlsl_include_collector_finds_nested_include_entries() {
        let entries = vec![
            entry("rasterizer\\hlsl\\ssao.hlsl_include", *b"hlsl"),
            entry("rasterizer\\hlsl\\post\\tonemap.hlsl_include", *b"hlsl"),
            entry("rasterizer\\bitmaps\\noise.bitmap", *b"bitm"),
        ];
        let tree = crate::core::source::build_tree(&entries);
        let rasterizer = tree
            .children
            .iter()
            .find(|node| node.label == "rasterizer")
            .expect("rasterizer folder");

        assert_eq!(
            collect_hlsl_include_keys(rasterizer, &entries),
            vec![
                "rasterizer\\hlsl\\ssao.hlsl_include".to_owned(),
                "rasterizer\\hlsl\\post\\tonemap.hlsl_include".to_owned(),
            ]
        );
    }

    #[test]
    fn folder_material_shader_collector_finds_nested_material_shader_entries() {
        let entries = vec![
            entry(
                "shaders\\material_shaders\\decals\\base.material_shader",
                *b"mats",
            ),
            entry(
                "shaders\\material_shaders\\decals\\palette\\palette.material_shader",
                *b"mats",
            ),
            entry("shaders\\material_shaders\\decals\\noise.bitmap", *b"bitm"),
        ];
        let tree = crate::core::source::build_tree(&entries);
        let shaders = tree
            .children
            .iter()
            .find(|node| node.label == "shaders")
            .expect("shaders folder");

        assert_eq!(
            collect_material_shader_keys(shaders, &entries),
            vec![
                "shaders\\material_shaders\\decals\\base.material_shader".to_owned(),
                "shaders\\material_shaders\\decals\\palette\\palette.material_shader".to_owned(),
            ]
        );
    }

    /// An entry of `group` in `game`, named as that game names it.
    fn game_entry(game: GameId, group: [u8; 4]) -> TagEntry {
        let group_tag = u32::from_be_bytes(group);
        let name = crate::app::help::bundled_group_hierarchy(Some(game))
            .name(group_tag)
            .map(str::to_owned);
        assert!(
            name.is_some(),
            "{game:?} has no {}",
            String::from_utf8_lossy(&group)
        );
        TagEntry {
            key: format!("file:a.{group_tag:08x}"),
            display_path: "a".to_owned(),
            group_tag,
            group_name: name,
            location: TagEntryLocation::LooseFile(PathBuf::from("a")),
        }
    }

    #[test]
    fn tag_extract_menu_covers_every_group_with_an_asset_extractor() {
        for (game, group) in [
            (GameId::HaloReach, b"hlmt"),
            (GameId::HaloReach, b"mode"),
            (GameId::HaloCe, b"mode"),
            (GameId::HaloCe, b"mod2"),
            (GameId::HaloReach, b"coll"),
            (GameId::HaloCe, b"coll"),
            (GameId::HaloReach, b"phmo"),
            (GameId::HaloReach, b"jmad"),
            (GameId::HaloCe, b"antr"),
        ] {
            assert!(
                supports_tag_extract_menu(&game_entry(game, *group), Some(game)),
                "{game:?} {}",
                String::from_utf8_lossy(group)
            );
        }
        // Per-asset extraction moved into this menu, so the button has to enable
        // for these groups too — otherwise the items are unreachable.
        for (game, group) in [
            (GameId::HaloReach, b"bitm"),
            (GameId::Halo4, b"mats"),
            (GameId::HaloReach, b"hlsl"),
        ] {
            assert!(
                supports_tag_extract_menu(&game_entry(game, *group), Some(game)),
                "{} should enable the Extract menu",
                String::from_utf8_lossy(group)
            );
        }
        // Level geometry: a BSP exports one ASS, and a scenario exports one per
        // BSP it references. The scenario's *script* items still sit inline
        // rather than in this menu, but its geometry item lives here, so the
        // menu must enable for both groups.
        for group in [b"sbsp", b"scnr"] {
            assert!(
                supports_tag_extract_menu(&game_entry(GameId::HaloReach, *group), Some(GameId::HaloReach)),
                "{} should enable the Extract menu",
                String::from_utf8_lossy(group)
            );
        }
        // A particle_model exports its source JMI plus one JMS per object.
        // `pmdf` is Halo 3 / Reach / Halo 4; `PRTM` is Halo 2's unrelated
        // tag of the same name, which routes through the same menu item.
        for (game, group) in [(GameId::HaloReach, b"pmdf"), (GameId::Halo2, b"PRTM")] {
            assert!(
                supports_tag_extract_menu(&game_entry(game, *group), Some(game)),
                "{} should enable the Extract menu",
                String::from_utf8_lossy(group)
            );
        }
        // A tag no extractor reads must leave it disabled. (A weapon used to
        // stand in here, but Extract animations follows an object's model.)
        assert!(!supports_tag_extract_menu(
            &game_entry(GameId::HaloReach, *b"effe"),
            Some(GameId::HaloReach),
        ));
        // A model FOURCC its game doesn't name as one, or doesn't name at all,
        // is not a model: the FOURCC alone says nothing.
        let mut renamed = game_entry(GameId::HaloReach, *b"mode");
        renamed.group_name = Some("structure_meta".to_owned());
        assert!(!supports_tag_geometry_extraction(&renamed));
        renamed.group_name = None;
        assert!(!supports_tag_geometry_extraction(&renamed));
    }
}

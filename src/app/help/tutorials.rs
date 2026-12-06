//! Data and loaded thumbnail state for Baboon's game-filtered tutorial catalog.
//! Tutorial metadata remains editable beside the other packaged help documents.

use super::*;
use serde::Deserialize;
use std::path::Component;

const TUTORIALS_FILE: &str = "tutorials.json";
const TUTORIALS_SCHEMA_VERSION: u32 = 3;

pub(in crate::app) const TUTORIAL_CATEGORIES: [TutorialCategory; 3] = [
    TutorialCategory::ThreeD,
    TutorialCategory::Sound,
    TutorialCategory::Script,
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
pub(in crate::app) enum TutorialCategory {
    #[serde(rename = "3d")]
    ThreeD,
    #[serde(rename = "sound")]
    Sound,
    #[serde(rename = "script")]
    Script,
}

impl TutorialCategory {
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Self::ThreeD => "3D",
            Self::Sound => "Sound",
            Self::Script => "Script",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(in crate::app) enum TutorialKind {
    Video,
    Article,
}

pub(in crate::app) enum TutorialsState {
    Loaded(TutorialCatalog),
    Failed(String),
}

impl TutorialsState {
    pub(in crate::app) fn load(ctx: &egui::Context) -> Self {
        let root = locate_help_docs_root();
        match load_tutorial_catalog(&root) {
            Ok(mut catalog) => {
                hydrate_tutorial_thumbnails(ctx, &root, &mut catalog);
                Self::Loaded(catalog)
            }
            Err(error) => Self::Failed(error),
        }
    }
}

#[derive(Deserialize)]
pub(in crate::app) struct TutorialCatalog {
    version: u32,
    pub(in crate::app) tutorials: Vec<TutorialEntry>,
}

impl TutorialCatalog {
    pub(in crate::app) fn entries_for<'a>(
        &'a self,
        game: GameId,
        category: TutorialCategory,
    ) -> impl Iterator<Item = &'a TutorialEntry> {
        self.tutorials
            .iter()
            .filter(move |tutorial| tutorial.game == game && tutorial.category == category)
    }
}

#[derive(Deserialize)]
pub(in crate::app) struct TutorialEntry {
    /// Read from its id; an id this build does not know fails the catalog,
    /// naming it.
    pub(in crate::app) game: GameId,
    pub(in crate::app) category: TutorialCategory,
    pub(in crate::app) kind: TutorialKind,
    pub(in crate::app) title: String,
    pub(in crate::app) title_url: Option<String>,
    pub(in crate::app) creator: String,
    pub(in crate::app) url: Option<String>,
    pub(in crate::app) thumbnail: Option<String>,
    #[serde(default)]
    pub(in crate::app) blocks: Vec<TutorialBlock>,
    #[serde(skip)]
    pub(in crate::app) thumbnail_texture: Option<egui::TextureHandle>,
    #[serde(skip)]
    pub(in crate::app) thumbnail_error: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind")]
pub(in crate::app) enum TutorialBlock {
    #[serde(rename = "heading")]
    Heading { text: String },
    #[serde(rename = "paragraph")]
    Paragraph { spans: Vec<TutorialSpan> },
    #[serde(rename = "numbered_steps")]
    NumberedSteps { items: Vec<Vec<TutorialSpan>> },
}

#[derive(Deserialize)]
pub(in crate::app) struct TutorialSpan {
    pub(in crate::app) text: String,
    pub(in crate::app) url: Option<String>,
}

fn load_tutorial_catalog(root: &Path) -> Result<TutorialCatalog, String> {
    let path = root.join(TUTORIALS_FILE);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    parse_tutorial_catalog(&text)
        .map_err(|error| format!("Could not parse {}: {error}", path.display()))
}

fn parse_tutorial_catalog(text: &str) -> Result<TutorialCatalog, String> {
    let catalog =
        serde_json::from_str::<TutorialCatalog>(text).map_err(|error| error.to_string())?;
    validate_tutorial_catalog(&catalog)?;
    Ok(catalog)
}

fn validate_tutorial_catalog(catalog: &TutorialCatalog) -> Result<(), String> {
    if catalog.version != TUTORIALS_SCHEMA_VERSION {
        return Err(format!(
            "unsupported tutorial catalog version {}; expected {TUTORIALS_SCHEMA_VERSION}",
            catalog.version
        ));
    }

    for (index, tutorial) in catalog.tutorials.iter().enumerate() {
        if !EDITING_KIT_SHORTCUTS
            .iter()
            .any(|shortcut| shortcut.game == tutorial.game)
        {
            return Err(format!(
                "tutorial {index} uses {}, which has no editing kit",
                tutorial.game
            ));
        }
        if tutorial.title.trim().is_empty() {
            return Err(format!("tutorial {index} has an empty title"));
        }
        if let Some(title_url) = tutorial.title_url.as_deref()
            && !title_url.starts_with("https://")
        {
            return Err(format!("tutorial {index} title link must use an https URL"));
        }
        if tutorial.creator.trim().is_empty() {
            return Err(format!("tutorial {index} has an empty creator"));
        }
        match tutorial.kind {
            TutorialKind::Video => {
                let url = tutorial
                    .url
                    .as_deref()
                    .ok_or_else(|| format!("video tutorial {index} is missing its URL"))?;
                if !url.starts_with("https://") {
                    return Err(format!("video tutorial {index} must use an https URL"));
                }
                let thumbnail = tutorial
                    .thumbnail
                    .as_deref()
                    .ok_or_else(|| format!("video tutorial {index} is missing its thumbnail"))?;
                validate_thumbnail_path(index, thumbnail)?;
            }
            TutorialKind::Article => {
                if tutorial.blocks.is_empty() {
                    return Err(format!("article tutorial {index} has no content blocks"));
                }
                validate_article_blocks(index, &tutorial.blocks)?;
            }
        }
    }

    Ok(())
}

fn validate_article_blocks(index: usize, blocks: &[TutorialBlock]) -> Result<(), String> {
    for block in blocks {
        match block {
            TutorialBlock::Heading { text } => {
                if text.trim().is_empty() {
                    return Err(format!("article tutorial {index} has an empty heading"));
                }
            }
            TutorialBlock::Paragraph { spans } => validate_spans(index, spans)?,
            TutorialBlock::NumberedSteps { items } => {
                if items.is_empty() {
                    return Err(format!("article tutorial {index} has no numbered steps"));
                }
                for spans in items {
                    validate_spans(index, spans)?;
                }
            }
        }
    }
    Ok(())
}

fn validate_spans(index: usize, spans: &[TutorialSpan]) -> Result<(), String> {
    if spans.is_empty() || spans.iter().all(|span| span.text.trim().is_empty()) {
        return Err(format!("article tutorial {index} has an empty text block"));
    }
    for span in spans {
        if let Some(url) = span.url.as_deref()
            && !url.starts_with("https://")
        {
            return Err(format!(
                "article tutorial {index} contains a link without an https URL"
            ));
        }
    }
    Ok(())
}

fn validate_thumbnail_path(index: usize, thumbnail: &str) -> Result<(), String> {
    let path = Path::new(thumbnail);
    if thumbnail.trim().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(format!(
            "tutorial {index} thumbnail must be a relative path inside docs"
        ));
    }
    Ok(())
}

fn hydrate_tutorial_thumbnails(ctx: &egui::Context, root: &Path, catalog: &mut TutorialCatalog) {
    for (index, tutorial) in catalog.tutorials.iter_mut().enumerate() {
        let Some(thumbnail) = tutorial.thumbnail.as_deref() else {
            continue;
        };
        let path = root.join(thumbnail);
        let texture = std::fs::read(&path)
            .map_err(|error| format!("Could not read {}: {error}", path.display()))
            .and_then(|bytes| {
                load_png_texture(
                    ctx,
                    &format!("tutorial_thumbnail_{}_{}", tutorial.game, index),
                    &bytes,
                )
                .ok_or_else(|| format!("Could not decode {} as PNG", path.display()))
            });
        match texture {
            Ok(texture) => tutorial.thumbnail_texture = Some(texture),
            Err(error) => tutorial.thumbnail_error = Some(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_CATALOG: &str = r#"{
        "version": 3,
        "tutorials": [{
            "game": "haloce_evolved",
            "category": "3d",
            "kind": "video",
            "title": "Tutorial",
            "creator": "Creator",
            "url": "https://www.youtube.com/watch?v=example",
            "thumbnail": "tutorials/example.png"
        }]
    }"#;

    /// What every shipped entry must satisfy, whatever the catalog lists:
    /// secure links, and a thumbnail that exists, decodes and is packaged.
    /// Pinning its entries' counts and URLs failed on documentation edits
    /// rather than on code that broke the catalog.
    #[test]
    fn shipped_tutorial_catalog_and_thumbnails_are_valid() {
        let root = locate_help_docs_root();
        let catalog = load_tutorial_catalog(&root).expect("shipped tutorial catalog should load");
        assert!(!catalog.tutorials.is_empty(), "the shipped catalog lists nothing");
        for entry in &catalog.tutorials {
            let links = entry
                .url
                .iter()
                .chain(&entry.title_url)
                .map(String::as_str)
                .chain(
                    entry
                        .blocks
                        .iter()
                        .flat_map(block_spans)
                        .filter_map(|span| span.url.as_deref()),
                );
            for link in links {
                assert!(link.starts_with("https://"), "{}: {link}", entry.title);
            }
            if entry.kind == TutorialKind::Video {
                assert!(entry.thumbnail.is_some(), "{}: a video names no thumbnail", entry.title);
            }
            let Some(thumbnail) = entry.thumbnail.as_deref() else {
                continue;
            };
            let bytes = std::fs::read(root.join(thumbnail))
                .unwrap_or_else(|error| panic!("{}: thumbnail {thumbnail}: {error}", entry.title));
            image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .unwrap_or_else(|error| panic!("{}: thumbnail {thumbnail}: {error}", entry.title));
            let build_thumbnail = Path::new(env!("OUT_DIR")).join("docs").join(thumbnail);
            assert!(
                build_thumbnail.is_file(),
                "build script should package the tutorial thumbnail at {}",
                build_thumbnail.display()
            );
        }
    }

    #[test]
    fn tutorial_catalog_rejects_unknown_games_and_invalid_json() {
        let unknown_game = VALID_CATALOG.replace("haloce_evolved", "unknown_game");
        let unknown_category = VALID_CATALOG.replace("\"3d\"", "\"unknown\"");
        let insecure_title_link = VALID_CATALOG.replace(
            "\"title\": \"Tutorial\"",
            "\"title\": \"Tutorial\", \"title_url\": \"http://example.com\"",
        );
        assert!(parse_tutorial_catalog(&unknown_game).is_err());
        // A game Baboon knows but has no editing kit for is refused too.
        let kitless_game = VALID_CATALOG.replace("haloce_evolved", "halo5_guardians");
        assert!(parse_tutorial_catalog(&kitless_game).is_err());
        assert!(parse_tutorial_catalog(&unknown_category).is_err());
        assert!(parse_tutorial_catalog(&insecure_title_link).is_err());
        assert!(parse_tutorial_catalog("{ not json }").is_err());
    }

    #[test]
    fn missing_thumbnail_keeps_tutorial_metadata_available() {
        let mut catalog = parse_tutorial_catalog(VALID_CATALOG).unwrap();
        hydrate_tutorial_thumbnails(
            &egui::Context::default(),
            Path::new("definitely-missing-tutorial-root"),
            &mut catalog,
        );
        let entry = &catalog.tutorials[0];
        assert!(entry.thumbnail_texture.is_none());
        assert!(entry.thumbnail_error.is_some());
        assert_eq!(entry.title, "Tutorial");
        assert_eq!(
            entry.url.as_deref(),
            Some("https://www.youtube.com/watch?v=example")
        );
    }

    fn block_spans(block: &TutorialBlock) -> Vec<&TutorialSpan> {
        match block {
            TutorialBlock::Heading { .. } => Vec::new(),
            TutorialBlock::Paragraph { spans } => spans.iter().collect(),
            TutorialBlock::NumberedSteps { items } => {
                items.iter().flat_map(|item| item.iter()).collect()
            }
        }
    }
}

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
    /// The catalog, with each thumbnail's file noted but not read: decoding
    /// the two 1280x720 PNGs took 20 ms of every start (and of every test
    /// app), on the UI thread, for a tab that is rarely opened. A thumbnail
    /// is decoded on a worker when it is first drawn; see
    /// [`TutorialEntry::thumbnail`].
    pub(in crate::app) fn load() -> Self {
        let root = locate_help_docs_root();
        match load_tutorial_catalog(&root) {
            Ok(mut catalog) => {
                note_tutorial_thumbnails(&root, &mut catalog);
                Self::Loaded(catalog)
            }
            Err(error) => Self::Failed(error),
        }
    }
}

/// Where a tutorial's thumbnail is: not read yet, being decoded, uploaded, or
/// failed with the reason.
#[derive(Default)]
pub(in crate::app) enum TutorialThumbnail {
    /// No thumbnail file, or not asked for yet.
    #[default]
    NotStarted,
    Decoding(std::sync::mpsc::Receiver<Result<egui::ColorImage, String>>),
    Ready(egui::TextureHandle),
    Failed(String),
}

/// What a tutorial's thumbnail shows this frame.
pub(in crate::app) enum ThumbnailView {
    Ready(egui::TextureHandle),
    Loading,
    /// None to show, with the reason when there is one.
    Unavailable(Option<String>),
}

impl TutorialEntry {
    /// The thumbnail to draw: the first ask starts its decode on a worker,
    /// later asks take the decoded image once it lands and upload it.
    pub(in crate::app) fn thumbnail(&self, ctx: &egui::Context) -> ThumbnailView {
        let mut state = self.thumbnail_state.borrow_mut();
        if matches!(*state, TutorialThumbnail::NotStarted)
            && let Some(path) = self.thumbnail_path.clone()
        {
            let (tx, rx) = std::sync::mpsc::channel();
            crate::app::shell::worker::spawn_worker(
                &tx,
                ctx,
                move || decode_thumbnail(&path),
                Err,
            );
            *state = TutorialThumbnail::Decoding(rx);
        }
        if let TutorialThumbnail::Decoding(rx) = &*state {
            use std::sync::mpsc::TryRecvError;
            *state = match rx.try_recv() {
                Ok(Ok(image)) => TutorialThumbnail::Ready(ctx.load_texture(
                    &self.thumbnail_name,
                    image,
                    egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
                )),
                Ok(Err(error)) => TutorialThumbnail::Failed(error),
                Err(TryRecvError::Empty) => return ThumbnailView::Loading,
                Err(TryRecvError::Disconnected) => {
                    TutorialThumbnail::Failed("The thumbnail decode ended without an answer".to_owned())
                }
            };
        }
        match &*state {
            TutorialThumbnail::Ready(texture) => ThumbnailView::Ready(texture.clone()),
            TutorialThumbnail::Failed(error) => ThumbnailView::Unavailable(Some(error.clone())),
            _ => ThumbnailView::Unavailable(None),
        }
    }
}

/// The PNG at `path`, decoded for upload; the reason when it can't be.
fn decode_thumbnail(path: &Path) -> Result<egui::ColorImage, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|_| format!("Could not decode {} as PNG", path.display()))?;
    let rgba = image.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

#[derive(Deserialize)]
pub(in crate::app) struct TutorialCatalog {
    version: u32,
    pub(in crate::app) tutorials: Vec<TutorialEntry>,
}

impl TutorialCatalog {
    pub(in crate::app) fn entries_for(
        &self,
        game: GameId,
        category: TutorialCategory,
    ) -> impl Iterator<Item = &TutorialEntry> {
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
    /// The thumbnail's file, under the help documents.
    #[serde(skip)]
    pub(in crate::app) thumbnail_path: Option<PathBuf>,
    /// The texture name the thumbnail is uploaded under.
    #[serde(skip)]
    pub(in crate::app) thumbnail_name: String,
    #[serde(skip)]
    pub(in crate::app) thumbnail_state: std::cell::RefCell<TutorialThumbnail>,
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

fn note_tutorial_thumbnails(root: &Path, catalog: &mut TutorialCatalog) {
    for (index, tutorial) in catalog.tutorials.iter_mut().enumerate() {
        tutorial.thumbnail_path = tutorial.thumbnail.as_deref().map(|thumbnail| root.join(thumbnail));
        tutorial.thumbnail_name = format!("tutorial_thumbnail_{}_{}", tutorial.game, index);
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

    /// Loading the catalog reads no thumbnail; the first draw's ask decodes
    /// one on a worker, and once it answers the texture is uploaded at the
    /// image's size and kept, with no second decode.
    #[test]
    fn shipped_thumbnails_decode_on_a_worker_when_first_asked_for() {
        let spawned = crate::app::shell::worker::workers_spawned_on_this_thread();
        let TutorialsState::Loaded(catalog) = TutorialsState::load() else { panic!("the shipped catalog should load") };
        assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), spawned, "loading decoded a thumbnail");
        let entry = catalog.tutorials.iter().find(|entry| entry.thumbnail.is_some()).expect("a shipped thumbnail");
        let ctx = egui::Context::default();
        // The worker can answer before thumbnail's first try_recv.
        assert!(matches!(entry.thumbnail(&ctx), ThumbnailView::Loading | ThumbnailView::Ready(_)));
        assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), spawned + 1);
        let ThumbnailView::Ready(texture) = settled_thumbnail(entry, &ctx) else { panic!("the shipped thumbnail did not decode") };
        let bytes = std::fs::read(entry.thumbnail_path.as_ref().unwrap()).unwrap();
        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
        assert_eq!(texture.resolution(), [image.width() as usize, image.height() as usize]);
        assert!(matches!(entry.thumbnail(&ctx), ThumbnailView::Ready(_)));
        assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), spawned + 1, "decoded once");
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

    /// Asks for `entry`'s thumbnail until its worker answers.
    fn settled_thumbnail(entry: &TutorialEntry, ctx: &egui::Context) -> ThumbnailView {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            match entry.thumbnail(ctx) {
                ThumbnailView::Loading if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                ThumbnailView::Loading => panic!("the thumbnail decode never answered"),
                settled => return settled,
            }
        }
    }

    #[test]
    fn missing_thumbnail_keeps_tutorial_metadata_available() {
        let mut catalog = parse_tutorial_catalog(VALID_CATALOG).unwrap();
        note_tutorial_thumbnails(Path::new("definitely-missing-tutorial-root"), &mut catalog);
        let entry = &catalog.tutorials[0];
        let ctx = egui::Context::default();
        let spawned = crate::app::shell::worker::workers_spawned_on_this_thread();
        // A missing file can fail before the first nonblocking receive.
        assert!(matches!(entry.thumbnail(&ctx), ThumbnailView::Loading | ThumbnailView::Unavailable(Some(_))));
        assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), spawned + 1);
        let ThumbnailView::Unavailable(Some(error)) = settled_thumbnail(entry, &ctx) else {
            panic!("a missing thumbnail did not fail with its reason");
        };
        assert!(error.contains("definitely-missing-tutorial-root"), "{error}");
        assert!(matches!(entry.thumbnail(&ctx), ThumbnailView::Unavailable(Some(_))));
        assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), spawned + 1, "a failure is not retried every frame");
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

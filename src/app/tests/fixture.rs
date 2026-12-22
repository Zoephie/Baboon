use super::*;
use crate::app::editor::shader::grid_forms::{GridForms, GridInputs};
use crate::core::source::{LoadedSourceData, TagEntry, TagEntryLocation, TagSource};
use blam_tags::render_method::{
    BitmapAddressMode, BitmapComparisonFunction, BitmapFilterMode, RenderMethod,
    RenderMethodDefinition, RenderMethodDefinitionCategory,
    RenderMethodDefinitionCategoryOption, RenderMethodOption, RenderMethodOptionParameter,
    RenderMethodParameterType,
};
use blam_tags::{Enum, TagFieldData, TagName, TagReadList, TagReferenceData, TagStructMut};

pub(in crate::app) const GAME: &str = "halo3_mcc";

/// `folders` × `subfolders` × `tags` loose-file entries, as
/// `folder_NN\sub_NN\tag_NNN.biped`. The defaults (40 × 10 × 150) are
/// the 60,000 tags the browser virtualization tests use.
pub(in crate::app) fn synthetic_entries(
    folders: usize,
    subfolders: usize,
    tags: usize,
) -> Vec<TagEntry> {
    let mut entries = Vec::with_capacity(folders * subfolders * tags);
    for top in 0..folders {
        for sub in 0..subfolders {
            for tag in 0..tags {
                let path = format!(r"folder_{top:02}\sub_{sub:02}\tag_{tag:03}.biped");
                entries.push(TagEntry {
                    key: entry_key(&path),
                    display_path: path.clone(),
                    group_tag: u32::from_be_bytes(*b"bipd"),
                    group_name: Some("biped".into()),
                    location: TagEntryLocation::LooseFile(tag_path::to_relative(&path)),
                });
            }
        }
    }
    entries
}

/// The key of the loose file a tag path names, relative to no root.
pub(in crate::app) fn entry_key(display_path: &str) -> String {
    crate::core::tag_key::file_entry_key(&tag_path::to_relative(display_path))
}

/// The browser entry for a document built in memory.
pub(in crate::app) fn document_entry(display_path: &str, tag: &TagFile) -> TagEntry {
    TagEntry {
        key: entry_key(display_path),
        display_path: display_path.to_owned(),
        group_tag: tag.header.group_tag,
        group_name: tag_path::split_extension(display_path)
            .map(|(_, extension)| crate::core::source::intern_group_name(extension)),
        location: TagEntryLocation::LooseFile(tag_path::to_relative(display_path)),
    }
}

/// Install `entries` as the active kit's source: an in-memory source,
/// so the browser draws the full (non-lazy) tree and nothing is read
/// off disk. This is the tree container and monolithic sources draw,
/// which are the ones that reach tens of thousands of tags.
pub(in crate::app) fn install_kit(app: &mut Baboon, entries: Vec<TagEntry>) {
    install_kit_for_game(app, entries, GAME);
}

pub(in crate::app) fn install_kit_for_game(
    app: &mut Baboon,
    entries: Vec<TagEntry>,
    game: &str,
) {
    app.install_loaded_source(LoadedSourceData::for_entries(
        "perf",
        TagSource::SingleFile {
            path: PathBuf::from("perf-synthetic"),
        },
        GameId::from_id(game),
        TagNameIndex::clone(&app.model.default_names),
        entries,
    ));
    let kit = &mut app.model.kits[app.model.active];
    let view = &mut app.views[kit.id];
    view.browser.home_view_mut().mode = BrowserMode::Folders;
}

/// Open `tag` in a tab, as if it had just finished loading. Its entry
/// must already be in the kit (see [`document_entry`]).
pub(in crate::app) fn open_document(
    app: &mut Baboon,
    display_path: &str,
    tag: TagFile,
) -> String {
    let key = entry_key(display_path);
    let mut kit = app.kit_and_view(app.model.active);
    kit.kit.parsed_tags.insert(key.clone(), TagDocument::clean(tag));
    kit.open_tag_pane(&key);
    key
}

/// The tag tab's "Expand all" for `key`, applied on the next draw of the
/// pane that tab shows.
pub(in crate::app) fn expand_all(app: &mut Baboon, key: &str) {
    let kit = app.model.kits[app.model.active].id;
    let view = &mut app.views[kit];
    let tile = view.tag_trees.home_tree().unwrap().tiles.find_pane(&key.to_owned()).expect("the tag has a tab");
    let pane = crate::app::shell::tag_tiles::tag_pane_scope(kit, tile);
    view.pending_expand.insert(key.to_owned(), crate::app::editor::PendingExpand { open: true, pane });
}

/// The browser search box's contents, as if typed.
pub(in crate::app) fn set_filter(app: &mut Baboon, text: &str) {
    app.views[app.model.kits[app.model.active].id].browser.home_view_mut().filter = text.to_owned();
}

/// "Reveal in browser": opens the tag's folders and scrolls to it.
pub(in crate::app) fn reveal(app: &mut Baboon, key: &str) {
    app.reveal_in_browser(key);
}

pub(in crate::app) fn open_terminal(
    app: &mut Baboon,
    lines: impl IntoIterator<Item = String>,
) {
    let terminal = app.terminal_mut();
    terminal.open = true;
    terminal.lines = lines.into_iter().map(TerminalLineEntry::new).collect();
    terminal.scroll_to_bottom = true;
}

pub(in crate::app) fn last_terminal_line(app: &Baboon) -> Option<String> {
    app.terminal().lines.last().map(|line| line.text.clone())
}

pub(in crate::app) fn terminal_line(index: usize) -> String {
    format!(
        "{index}: tool.exe: importing C:\\Halo\\tags\\objects\\weapons\\rifle_{index}\\\
     render\\rifle_{index}.render_model from data\\objects\\weapons ... done"
    )
}

/// A new tag of `group` from this repository's definitions.
pub(in crate::app) fn new_tag(group: &str) -> TagFile {
    new_tag_for(GAME, group)
}

pub(in crate::app) fn new_tag_for(game: &str, group: &str) -> TagFile {
    TagFile::new(
        locate_definitions_root()
            .join(game)
            .join(format!("{group}.json")),
    )
    .unwrap_or_else(|error| panic!("{game}/{group}.json: {error:?}"))
}

/// A Halo CE sound whose one pitch range holds `permutations`
/// permutations of `seconds` of inline 16-bit PCM (the schema's default
/// compression, big-endian; mono; 22 kHz): a sine sweep, so the
/// waveform has shape. Inline samples are what CE plays from, so the
/// player and its waveform work with no sound bank or audio files.
pub(in crate::app) fn synthetic_ce_sound(permutations: usize, seconds: f32) -> TagFile {
    let frames = (22_050.0 * seconds) as usize;
    ce_sound_with_samples(permutations, |index| {
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let t = frame as f32 / 22_050.0;
            let envelope = 0.5 + 0.5 * (t * 0.7 + index as f32).sin();
            let value = (t * (220.0 + 40.0 * index as f32) * std::f32::consts::TAU).sin()
                * envelope
                * 20_000.0;
            samples.extend_from_slice(&(value as i16).to_be_bytes());
        }
        samples
    })
}

/// A Halo CE sound whose one pitch range holds `permutations` permutations
/// named `perm_{index}`, each holding `samples(index)` as its inline samples.
pub(in crate::app) fn ce_sound_with_samples(
    permutations: usize,
    samples: impl Fn(usize) -> Vec<u8>,
) -> TagFile {
    let mut tag = new_tag_for("haloce_mcc", "sound");
    let mut root = tag.root_mut();
    let mut field = root.field_path_mut("pitch ranges").expect("pitch ranges");
    let mut ranges = field.as_block_mut().expect("pitch ranges is a block");
    ranges.add_element();
    let mut range = ranges.element_mut(0).expect("the pitch range");
    let mut field = range.field_path_mut("permutations").expect("permutations");
    let mut block = field.as_block_mut().expect("permutations is a block");
    for index in 0..permutations {
        block.add_element();
        let mut permutation = block.element_mut(index).expect("the permutation");
        permutation
            .field_path_mut("name")
            .expect("permutation name")
            .set(TagFieldData::String(format!("perm_{index}")))
            .expect("set the permutation name");
        permutation
            .field_path_mut("samples")
            .expect("permutation samples")
            .set(TagFieldData::Data(samples(index)))
            .expect("set the samples");
    }
    tag
}

/// Give every block in `tag_struct` `counts[0]` elements, and every
/// block in each block's first element `counts[1]`, and so on down.
pub(in crate::app) fn populate_blocks(
    tag_struct: &mut TagStructMut<'_>,
    counts: &[usize],
) -> usize {
    let Some((&count, deeper)) = counts.split_first() else {
        return 0;
    };
    let ordinals: Vec<usize> = tag_struct
        .as_ref()
        .fields()
        .filter(|field| field.as_block().is_some())
        .map(|field| field.ordinal())
        .collect();
    let mut added = 0;
    for ordinal in ordinals {
        let Some(mut field) = tag_struct.field_at_mut(ordinal) else {
            continue;
        };
        let Some(mut block) = field.as_block_mut() else {
            continue;
        };
        let max = block.definition().max_count().max(1) as usize;
        for _ in 0..count.min(max) {
            block.add_element();
            added += 1;
        }
        if let Some(mut first) = block.element_mut(0) {
            added += populate_blocks(&mut first, deeper);
        }
    }
    added
}

/// A scenario whose every top-level block holds `counts[0]` elements and
/// so on down (see [`populate_blocks`]). Returns it with its element
/// count.
pub(in crate::app) fn large_scenario(counts: &[usize]) -> (TagFile, usize) {
    let mut tag = new_tag("scenario");
    let added = populate_blocks(&mut tag.root_mut(), counts);
    (tag, added)
}

/// A shader naming a render method definition of `categories` categories.
/// The definition and its options are given to the shader's page by
/// [`install_render_method`], once the kit is installed.
pub(in crate::app) fn synthetic_shader(categories: usize) -> TagFile {
    let mut tag = new_tag("shader");
    {
        let mut root = tag.root_mut();
        root.field_path_mut("render_method/definition")
            .expect("shader has render_method/definition")
            .set(TagFieldData::TagReference(TagReferenceData {
                group_tag_and_name: Some((
                    u32::from_be_bytes(*b"rmdf"),
                    "shaders\\perf_shader".to_owned(),
                )),
            }))
            .expect("set the shader's definition");
        let mut field = root
            .field_path_mut("render_method/options")
            .expect("shader has render_method/options");
        let mut options = field.as_block_mut().expect("options is a block");
        for _ in 0..categories {
            options.add_element();
        }
    }
    tag
}

/// What the page of the shader at `path` needs of other tags, as its
/// worker would have loaded it: a definition of `categories` categories, each
/// with `options_per_category` options of `parameters` parameters. Nothing is
/// read off disk.
pub(in crate::app) fn install_render_method(
    app: &mut Baboon,
    path: &str,
    shader: &TagFile,
    categories: usize,
    options_per_category: usize,
    parameters: usize,
) {
    let render_method = RenderMethod::from_tag(shader).expect("synthetic shader parses");
    let mut forms = GridForms::default();
    let mut definition_categories = Vec::new();
    for category in 0..categories {
        let mut options = Vec::new();
        for option in 0..options_per_category {
            let option_path = format!("shaders\\perf_options\\cat{category}_opt{option}");
            options.push(RenderMethodDefinitionCategoryOption {
                option_name: format!("option_{option}"),
                option_path: option_path.clone(),
                vertex_function: String::new(),
                pixel_function: String::new(),
            });
            let kinds = [
                RenderMethodParameterType::Bitmap,
                RenderMethodParameterType::Color,
                RenderMethodParameterType::Real,
                RenderMethodParameterType::Int,
                RenderMethodParameterType::Bool,
                RenderMethodParameterType::ArgbColor,
            ];
            let option_parameters = (0..parameters)
                .map(|index| RenderMethodOptionParameter {
                    parameter_name: format!("perf_param_{category}_{index}"),
                    parameter_type: Some(Enum::from_variant(kinds[index % kinds.len()])),
                    source_extern: None,
                    default_bitmap_path: String::new(),
                    default_real_value: index as f32,
                    default_int_bool_value: 0,
                    flags: 0,
                    default_filter_mode: Enum::from_variant(BitmapFilterMode::Trilinear),
                    default_comparison_function: Enum::from_variant(
                        BitmapComparisonFunction::Never,
                    ),
                    default_address_mode: Enum::from_variant(BitmapAddressMode::Wrap),
                    default_filter_mode_index: 0,
                    default_address_mode_index: 0,
                    anisotropy_amount: 0,
                    default_color: blam_tags::math::ArgbColor(0xff80_4020),
                    default_bitmap_scale: 1.0,
                    help_text: String::new(),
                })
                .collect();
            forms.options.insert(
                TagName::new(&option_path),
                Ok(Arc::new(RenderMethodOption {
                    parameters: option_parameters,
                    filter_mode_names: Vec::new(),
                    address_mode_names: Vec::new(),
                })),
            );
        }
        definition_categories.push(RenderMethodDefinitionCategory {
            category_name: format!("perf_category_{category}"),
            vertex_function: String::new(),
            pixel_function: String::new(),
            options,
        });
    }
    forms.definitions.insert(
        TagName::new(&render_method.definition_path),
        Ok(Arc::new(RenderMethodDefinition {
            global_options_path: String::new(),
            categories: definition_categories,
            shared_pixel_shaders_path: String::new(),
            shared_vertex_shaders_path: String::new(),
            flags: 0,
            version: 0,
            ..Default::default()
        })),
    );
    let kit = app.model.kits[app.model.active].id;
    let inputs = GridInputs { forms: Arc::new(forms), reads: TagReadList::default(), number: 1 };
    app.views[kit].caches.grids.insert(entry_key(path), inputs);
}

//! Material-specific field presentation, color editing, and palette handling.
//! It owns material-specific presentation and color workflows; generic field editing and document persistence belong elsewhere.

use super::*;

mod color_picker;
pub(in crate::app) use color_picker::*;

#[cfg(test)]
thread_local! {
    /// Shader editor models built, for the test that they are not rebuilt
    /// every frame.
    pub(in crate::app) static SHADER_MODELS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(in crate::app) fn draw_material_tag(
    ui: &mut Ui,
    drawn: DrawnTag<'_>,
    shader_state: &mut ShaderPageState<'_>,
    expert_mode: bool,
    edit: &mut FieldEditContext<'_>,
) {
    let DrawnTag { tag, revision: document_revision, entry, names, .. } = drawn;
    let ShaderPageState { shader_models, forms, color_popup, function_popup } = shader_state;
    let is_shader = uses_shader_grid(entry, &bundled_group_hierarchy(edit.game));
    let is_material = is_material_tag(entry);
    Frame::NONE
        .fill(if is_shader { Color32::TRANSPARENT } else { material_panel() })
        .stroke(if is_shader { Stroke::NONE } else { Stroke::new(1.0_f32, material_panel_edge()) })
        // A 2-point inset: egui counts the stroke as padding.
        .inner_margin(egui::Margin::same(if is_shader { 0 } else { 1 }))
        .show(ui, |ui| {
            if is_shader {
                // Built once per revision of the document, not every frame:
                // building it parses the tag's render method and walks its
                // definition and options into rows. A failed build is kept
                // too, so a definition that does not load is not retried
                // every frame. Kept by tag key in the kit's caches, so it goes
                // with the document.
                let build = GridBuild {
                    models: shader_models,
                    forms,
                    tag_key: &entry.key,
                    revision: document_revision,
                    tag,
                };
                let (model, failure) = page_grid_model(build, entry);
                if let Some(model) = model {
                    // A retained grid can still point at the previous
                    // document's parameter indices.
                    let editable = edit.editable;
                    edit.editable &= shader_models.get(&entry.key).is_some_and(|memo| memo.revision == document_revision);
                    draw_shader_editor_model(
                        ui,
                        &model,
                        color_popup,
                        function_popup,
                        edit,
                        (expert_mode, ""),
                    );
                    edit.editable = editable;
                    return;
                }
                // Shader grid couldn't be built (rmdf/rmop chain didn't
                // resolve). Fall back to the standard EDITABLE field view so
                // the shader is still fully editable, rather than the
                // read-only material struct view — and say so, because a
                // silent downgrade reads as "the editor is broken" when the
                // actual problem is the kit's render_method_definition.
                let why = if is_material {
                    "Material editor unavailable — this material's fields could not be read. \
                     Showing raw fields."
                        .to_owned()
                } else {
                    format!(
                        "Shader editor unavailable — {}. Showing raw fields.",
                        failure.as_deref().unwrap_or("the shader grid could not be built")
                    )
                };
                ui.label(RichText::new(why).color(subtle_dark()));
                ui.add_space(4.0);
                draw_struct_fields(ui, tag.root(), 0, "", edit);
                return;
            }
            // A shader-like tag without a grid of its own (Halo 4's
            // `material_shader`) is edited in the standard field tree, under
            // a summary of its template; like every tag, it stays editable.
            draw_material_template_summary(ui, tag, names, color_popup, edit.shader_grid_classic);
            ui.add_space(2.0);
            draw_struct_fields(ui, tag.root(), 0, "", edit);
        });
}

/// A shader or material page's grid, built once per revision of the document, not
/// every frame: building it parses the tag's render method and walks its definition and
/// options into rows. A failed build is kept too, with why for a shader, so a definition
/// that does not load is not retried every frame. Kept by tag key in the kit's caches, so
/// it goes with the document. While the tag names something the forms do not have yet, it
/// is the last grid.
pub(in crate::app) fn page_grid_model(
    build: GridBuild<'_>,
    entry: &TagEntry,
) -> (Option<Arc<ShaderEditorModel>>, Option<Arc<str>>) {
    let GridBuild { models, forms, tag_key, revision, tag } = build;
    if let Some(memo) = models.get(tag_key)
        && (memo.revision == revision || (memo.model.is_some() && forms.awaited_by(tag)))
    {
        return (memo.model.clone(), memo.failure.clone());
    }
    let model = build_material_editor_model(tag, entry.group_tag, forms)
        .or_else(|| build_h2_shader_editor_model(tag, entry.group_tag, forms))
        .or_else(|| build_shader_editor_model(tag, entry.group_tag, forms))
        .map(Arc::new);
    #[cfg(test)]
    SHADER_MODELS_BUILT.with(|built| built.set(built.get() + 1));
    let failure = (model.is_none() && !is_material_tag(entry))
        .then(|| Arc::<str>::from(shader_editor_model_failure(tag, forms)));
    // The grids the tag embeds stay with the page's (none, for a shader page).
    let embedded = models
        .remove(tag_key)
        .filter(|memo| memo.revision == revision)
        .map(|memo| memo.embedded)
        .unwrap_or_default();
    models.insert(
        tag_key.to_owned(),
        ShaderModelMemo { revision, model: model.clone(), failure: failure.clone(), embedded },
    );
    (model, failure)
}

pub(in crate::app) fn clean_field_name(name: &str) -> String {
    blam_tags::clean_field_name(name).into_owned()
}

/// Canonical form of a field PATH (or a single field name): each `/`-segment
/// has its markup stripped and its element index / ordinal dropped. Backed by
/// the engine's `TagFieldPath`, so names and multi-segment paths normalize
/// uniformly. Used for path/name comparison keys.
pub(in crate::app) fn canonical_field_path(path: &str) -> String {
    blam_tags::TagFieldPath::parse(path)
        .strip_node_indices()
        .to_string()
}

/// A field name or path as a lowercase comparison key: the engine's rule, so
/// Baboon and the converter key fields the same way.
pub(in crate::app) use blam_tags::tag_files::tag_field_names::field_key as clean_field_key;

pub(in crate::app) fn clean_type_name(type_name: &str) -> String {
    type_name.replace('_', " ")
}

/// A block opened by default: `material parameters`, whatever markup its
/// definition name carries (the engine strips it).
pub(in crate::app) fn is_priority_section(name: &str) -> bool {
    blam_tags::clean_field_name(name).eq_ignore_ascii_case("material parameters")
}

pub(in crate::app) fn is_material_parameters_field(name: &str) -> bool {
    matches!(
        clean_field_key(name).as_str(),
        "material parameters" | "parameters"
    )
}

pub(in crate::app) fn is_none_like_value(value: &str) -> bool {
    matches!(value.trim(), "" | "NONE" | "\"NONE\"")
}

pub(in crate::app) fn trim_formatted_value(value: &str) -> String {
    value.trim().trim_matches('"').to_owned()
}

pub(in crate::app) fn float_channel_to_u8(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub(in crate::app) fn byte_to_float(value: u8) -> f32 {
    value as f32 / 255.0
}

/// A packed `0xAARRGGBB` colour (`argb_color`, or `rgb_color` with its top
/// byte unused) as unit floats, in `[red, green, blue, alpha]` order.
pub(in crate::app) fn argb_unit_channels(raw: u32) -> [f32; 4] {
    let [alpha, red, green, blue] = raw.to_be_bytes();
    [red, green, blue, alpha].map(byte_to_float)
}

pub(in crate::app) fn format_pc_float(value: f32) -> String {
    format_float_trimmed(value.clamp(0.0, 1.0))
}

/// `value` to seven places with trailing zeros dropped, unclamped: a color
/// channel field may hold values outside 0..1, which must show and commit as
/// they are.
pub(in crate::app) fn format_float_trimmed(value: f32) -> String {
    let mut text = format!("{value:.7}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

pub(in crate::app) fn format_rgb_hex(red: f32, green: f32, blue: f32) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        float_channel_to_u8(red),
        float_channel_to_u8(green),
        float_channel_to_u8(blue)
    )
}

pub(in crate::app) fn parse_rgb_hex(input: &str) -> Result<[u8; 3], String> {
    let hex = input.trim();
    if hex.strip_prefix('#').unwrap_or(hex).len() != 6 {
        return Err("Use #RRGGBB or RRGGBB".to_owned());
    }
    parse_hex_channels(input).ok_or_else(|| "Hex colour contains invalid characters".to_owned())
}

/// `text` as `N` bytes written in hex, two digits each (`#RRGGBB`,
/// `#RRGGBBAA`): the `#` is optional and surrounding spaces are ignored.
/// `None` for any other length or a character that is not a hex digit.
pub(in crate::app) fn parse_hex_channels<const N: usize>(text: &str) -> Option<[u8; N]> {
    let hex = text.trim();
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    if hex.len() != N * 2 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut channels = [0u8; N];
    for (index, channel) in channels.iter_mut().enumerate() {
        *channel = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(channels)
}

pub(in crate::app) fn rgb_to_hsb_255(red: f32, green: f32, blue: f32) -> (u8, u8, u8) {
    let red = red.clamp(0.0, 1.0);
    let green = green.clamp(0.0, 1.0);
    let blue = blue.clamp(0.0, 1.0);
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let delta = max - min;

    let mut hue = if delta == 0.0 {
        0.0
    } else if max == red {
        60.0 * ((green - blue) / delta).rem_euclid(6.0)
    } else if max == green {
        60.0 * (((blue - red) / delta) + 2.0)
    } else {
        60.0 * (((red - green) / delta) + 4.0)
    };
    if hue < 0.0 {
        hue += 360.0;
    }

    let saturation = if max == 0.0 { 0.0 } else { delta / max };
    (
        ((hue / 360.0) * 255.0).round() as u8,
        float_channel_to_u8(saturation),
        float_channel_to_u8(max),
    )
}

// Asked several times a frame per pane, so neither allocates: the group
// decides, with the file extension (compared without case) as the fallback
// for an entry whose group isn't known.
pub(in crate::app) fn is_material_tag(entry: &TagEntry) -> bool {
    entry.group_name.as_deref() == Some("material")
        || entry.group_tag == u32::from_be_bytes(*b"mat ")
        || ends_with_ignore_ascii_case(&entry.display_path, ".material")
}

pub(in crate::app) fn is_material_shader_tag(entry: &TagEntry) -> bool {
    entry.group_name.as_deref() == Some("material_shader")
        || entry.group_tag == u32::from_be_bytes(*b"mats")
        || ends_with_ignore_ascii_case(&entry.display_path, ".material_shader")
}

fn ends_with_ignore_ascii_case(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len()
        && text.as_bytes()[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

/// Whether `entry` is edited in the shader grid: a shader, or a `material`
/// (Halo 4, Halo 2 Anniversary, Halo 5), whose grid lists its material
/// shader's parameters.
pub(in crate::app) fn uses_shader_grid(entry: &TagEntry, groups: &TagGroupTable) -> bool {
    is_shader_tag(entry, groups) || is_material_tag(entry)
}

/// Whether a tag is drawn as a shader grid: Halo 2's `shad`, or from Halo 3
/// on any group that inherits `render_method` (`rm  `) in its game's
/// definitions, as `shader`, `shader_terrain`, ODST's and Reach's
/// `shader_screen` and Reach's `shader_glass` all do. Decided by ancestry,
/// not by name: a list of groups missed each subclass a game added, and
/// Halo CE's `shader_*` groups, Halo 2's `shader_template` and Reach's
/// `rumble` (`rmbl`) share a name or FOURCC prefix but have no grid.
pub(in crate::app) fn is_shader_tag(entry: &TagEntry, groups: &TagGroupTable) -> bool {
    entry.group_tag == u32::from_be_bytes(*b"shad")
        || groups.is_a(entry.group_tag, u32::from_be_bytes(*b"rm  "))
}

/// Halo 2's shader group, the one its classic shader editor reads.
pub(in crate::app) fn is_h2ek_shader_family_group(group_tag: u32) -> bool {
    group_tag == u32::from_be_bytes(*b"shad")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_channels_read_any_count_and_refuse_a_wrong_length_or_digit() {
        assert_eq!(parse_hex_channels::<3>(" #01abFF "), Some([0x01, 0xAB, 0xFF]));
        assert_eq!(parse_hex_channels::<4>("01ABFF80"), Some([0x01, 0xAB, 0xFF, 0x80]));
        assert_eq!(parse_hex_channels::<4>("#01ABFF"), None);
        assert_eq!(parse_hex_channels::<3>("#01ABZZ"), None);
        assert_eq!(parse_rgb_hex("#01AB"), Err("Use #RRGGBB or RRGGBB".to_owned()));
    }

    #[test]
    fn the_priority_section_is_found_under_any_markup() {
        assert!(is_priority_section("material parameters"));
        assert!(is_priority_section("Material Parameters*"));
        assert!(is_priority_section("material parameters#the shader's parameters"));
        assert!(is_priority_section("material parameters!"));
        assert!(!is_priority_section("parameters"));
        assert!(!is_priority_section("material parameters extra"));
    }
    use crate::app::editor::material::clean_field_key;
    use crate::app::editor::{canonical_field_path, clean_field_name, format_rgb_hex, parse_rgb_hex, strip_node_indices};

    fn entry(fourcc: [u8; 4], group_name: &str) -> TagEntry {
        TagEntry {
            key: format!("file:a.{group_name}"),
            display_path: format!("a.{group_name}"),
            group_tag: u32::from_be_bytes(fourcc),
            group_name: Some(crate::core::source::intern_group_name(group_name)),
            location: TagEntryLocation::LooseFile(format!("a.{group_name}").into()),
        }
    }

    /// Only groups a shader grid can be built for are routed to it, decided by
    /// each game's own group tree: Halo 2's `shad`, and from Halo 3 on every
    /// group that inherits `render_method`, the ones added after Halo 3
    /// included. Halo CE's shader family inherits `shader` but has no grid,
    /// Halo 2's template, pass and light response groups are not shaders, and
    /// Reach's `rumble` only shares the `rm` prefix; Find filters them all
    /// like any other tag.
    #[test]
    fn only_grid_shaders_are_routed_to_the_shader_grid() {
        for (game, fourcc, name) in [
            (GameId::Halo2, b"shad", "shader"),
            (GameId::Halo3, b"rmsh", "shader"),
            (GameId::Halo3, b"rm  ", "render_method"),
            (GameId::Halo3Odst, b"rmss", "shader_screen"),
            (GameId::Halo3Odst, b"rmbk", "shader_black"),
            (GameId::HaloReach, b"rmss", "shader_screen"),
            (GameId::HaloReach, b"rmgl", "shader_glass"),
            (GameId::HaloReach, b"rmmx", "shader_mux"),
            (GameId::Halo4, b"rmwf", "shader_waterfall"),
            (GameId::CampaignEvolved, b"rmsh", "shader"),
        ] {
            let groups = bundled_group_hierarchy(Some(game));
            assert!(
                is_shader_tag(&entry(*fourcc, name), &groups),
                "{game:?} {name}"
            );
        }
        for (game, fourcc, name) in [
            (GameId::HaloCe, b"shdr", "shader"),
            (GameId::HaloCe, b"soso", "shader_model"),
            (GameId::HaloCe, b"senv", "shader_environment"),
            (GameId::HaloCe, b"swat", "shader_transparent_water"),
            (GameId::Halo2, b"stem", "shader_template"),
            (GameId::Halo2, b"spas", "shader_pass"),
            (GameId::Halo2, b"slit", "shader_light_response"),
            (GameId::HaloReach, b"rmbl", "rumble"),
            (GameId::HaloReach, b"rmdf", "render_method_definition"),
            (GameId::HaloReach, b"rmop", "render_method_option"),
            (GameId::HaloReach, b"rmt2", "render_method_template"),
        ] {
            let groups = bundled_group_hierarchy(Some(game));
            let entry = entry(*fourcc, name);
            assert!(!is_shader_tag(&entry, &groups), "{game:?} {name}");
            assert!(supports_field_search(&entry, &groups), "{game:?} {name}");
        }
    }

    /// Reach's shader groups that Halo 3 doesn't have (screen, glass, fur,
    /// mux) open in the shader grid, not the raw-field fallback: the engine
    /// used to refuse them as render methods, so every one of them showed
    /// "Shader editor unavailable".
    #[test]
    fn reachs_newer_shader_groups_build_the_grid() {
        let root = crate::core::test_kits::hrek_tags();
        if !root.is_dir() {
            eprintln!("skipping: {} not present", root.display());
            return;
        }
        let definitions_root = crate::core::test_kits::definitions();
        let tags = crate::core::source::store::loose_tags(&root, GameId::HaloReach, definitions_root);
        let groups = bundled_group_hierarchy(Some(GameId::HaloReach));
        let names = TagNameIndex::default();
        let extensions = [
            "shader_screen",
            "shader_glass",
            "shader_fur",
            "shader_fur_stencil",
            "shader_mux",
        ];
        let mut built = 0;
        let mut failures = Vec::new();
        for item in walkdir::WalkDir::new(&root)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !item
                .path()
                .extension()
                .is_some_and(|ext| extensions.iter().any(|known| ext == *known))
            {
                continue;
            }
            let shown = item
                .path()
                .strip_prefix(&root)
                .unwrap_or(item.path())
                .display()
                .to_string();
            let Some(entry) = crate::core::source::loose_file_entry(&root, item.path(), &names)
                .ok()
                .flatten()
            else {
                failures.push(format!("{shown}: not indexed"));
                continue;
            };
            if !is_shader_tag(&entry, &groups) {
                failures.push(format!("{shown}: not routed to the shader grid"));
                continue;
            }
            let tag = match crate::core::source::read_tag_at_path(
                item.path(),
                Some(GameId::HaloReach),
                Some(definitions_root),
                entry.group_tag,
            ) {
                Ok(tag) => tag,
                Err(error) => {
                    failures.push(format!("{shown}: {error}"));
                    continue;
                }
            };
            let forms = load_grid_forms(&tags, &tag, entry.group_tag);
            match build_shader_editor_model(&tag, entry.group_tag, &forms) {
                Some(_) => built += 1,
                None => failures.push(format!("{shown}: no grid")),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        assert!(
            built > 0,
            "no tags of {extensions:?} under {}",
            root.display()
        );
        eprintln!("built the grid for {built} tags");
    }

    /// The shader grid's model is built once for a revision of the document,
    /// not on every frame, and again when the document changes. While the
    /// document names a definition that is not loaded yet, its last grid stays.
    #[test]
    fn the_shader_grid_is_built_once_per_revision() {
        let root = crate::core::test_kits::h3ek_tags();
        if !root.is_dir() {
            eprintln!("skipping: {} not present", root.display());
            return;
        }
        let definitions_root = crate::core::test_kits::definitions();
        let tags = crate::core::source::store::loose_tags(&root, GameId::Halo3, definitions_root);
        let names = TagNameIndex::default();
        let mut shader_models = ShaderModelCache::default();
        // A shader whose grid actually builds, so the path measured is the
        // H3+ one rather than the raw-field fallback.
        let (tag, entry, forms) = walkdir::WalkDir::new(root.join("shaders"))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|item| item.path().extension().is_some_and(|ext| ext == "shader"))
            .find_map(|item| {
                let entry = crate::core::source::loose_file_entry(&root, item.path(), &names).ok()??;
                let tag = crate::core::source::read_tag_at_path(
                    item.path(),
                    Some(GameId::Halo3),
                    Some(definitions_root),
                    entry.group_tag,
                )
                .ok()?;
                let forms = load_grid_forms(&tags, &tag, entry.group_tag);
                build_shader_editor_model(&tag, entry.group_tag, &forms)?;
                Some((tag, entry, forms))
            })
            .expect("a Halo 3 shader whose grid builds");

        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let draw = |tag: &TagFile, revision: DrawRevision, shader_models: &mut ShaderModelCache| {
            let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    crate::app::editor::shader::with_test_shader_grid(
                        true,
                        |edit| {
                            draw_material_tag(
                                ui,
                                DrawnTag {
                                    tag,
                                    revision,
                                    entry: &entry,
                                    names: &names,
                                    source_game: None,
                                },
                                &mut ShaderPageState {
                                    shader_models,
                                    forms: &forms,
                                    color_popup: &mut None,
                                    function_popup: &mut None,
                                },
                                false,
                                edit,
                            );
                        },
                    );
                });
            });
        };
        SHADER_MODELS_BUILT.with(|built| built.set(0));
        for _ in 0..3 {
            draw(&tag, DrawRevision { document: 7, edit: 1, inputs: 0 }, &mut shader_models);
        }
        assert_eq!(SHADER_MODELS_BUILT.with(std::cell::Cell::get), 1);
        assert!(
            shader_models.get(&entry.key).is_some_and(|memo| memo.model.is_some()),
            "the grid was drawn, and its memo is kept under the tag's key"
        );
        assert_eq!(shader_models.len(), 1, "one memo per tag, not per frame");
        draw(&tag, DrawRevision { document: 7, edit: 2, inputs: 0 }, &mut shader_models);
        assert_eq!(
            SHADER_MODELS_BUILT.with(std::cell::Cell::get),
            2,
            "an edit rebuilds it"
        );
        draw(&tag, DrawRevision { document: 7, edit: 2, inputs: 1 }, &mut shader_models);
        assert_eq!(
            SHADER_MODELS_BUILT.with(std::cell::Cell::get),
            3,
            "and so do new forms"
        );

        let mut pointed_away = tag.clone();
        crate::core::document::apply::apply_field_edit_in_game(
            &mut pointed_away,
            &append_field_path(&render_method_edit_prefix(&tag), "definition"),
            "shaders\\elsewhere.render_method_definition",
            Some(GameId::Halo3),
        )
        .unwrap();
        draw(&pointed_away, DrawRevision { document: 7, edit: 3, inputs: 1 }, &mut shader_models);
        assert_eq!(SHADER_MODELS_BUILT.with(std::cell::Cell::get), 3, "nothing to build it from yet");
        assert!(shader_models[&entry.key].model.is_some(), "the last grid is drawn until then");
    }

    #[test]
    fn clean_field_name_strips_every_markup_form() {
        // Display-label cleaning must strip all Guerilla markup so a segment
        // built from a field name never carries a path-grammar character. These
        // are the forms the compatibility sweep found across all 5 MCC kits.
        assert_eq!(clean_field_name("jump velocity"), "jump velocity");
        assert_eq!(clean_field_name("ambient color:[0,255]"), "ambient color");
        assert_eq!(
            clean_field_name("max sounds per tag [1,16]"),
            "max sounds per tag"
        );
        assert_eq!(clean_field_name("shader flags*"), "shader flags");
        assert_eq!(clean_field_name("activity!"), "activity");
        assert_eq!(clean_field_name("activity name^"), "activity name");
        assert_eq!(
            clean_field_name("acoustics{background sounds}*"),
            "acoustics"
        );
        assert_eq!(
            clean_field_name("bounds 480i&bounds 4x3 (640x480)"),
            "bounds 480i"
        );
        // H2 model_animation_graph dumper artifact `name|CODE`.
        assert_eq!(clean_field_name("animations|ABCDCC"), "animations");
    }

    #[test]
    fn canonical_field_path_normalizes_names_paths_and_codes() {
        // Single names normalize to their clean form.
        assert_eq!(
            canonical_field_path("ambient color:[0,255]"),
            "ambient color"
        );
        // Multi-segment paths drop element indices AND field ordinals per segment,
        // cleaning each name — the form the conversion loss-detector relies on.
        assert_eq!(
            canonical_field_path("bitmaps#21[0]/signature#0"),
            "bitmaps/signature"
        );
        assert_eq!(
            canonical_field_path("resources#0/animations|ABCDCC#8"),
            "resources/animations"
        );
        assert_eq!(
            canonical_field_path(
                "new damage info#19[0]/damage sections#26[0]/instant responses#3[0]/response type#0"
            ),
            "new damage info/damage sections/instant responses/response type"
        );
        // clean_field_key is the lowercased canonical form.
        assert_eq!(clean_field_key("Shader Flags*"), "shader flags");
        assert_eq!(
            clean_field_key("Bitmaps#21[0]/Signature#0"),
            "bitmaps/signature"
        );
    }

    #[test]
    fn resolvable_and_canonical_path_flavors_stay_consistent() {
        // The search-filter invariant (see `collect_visible_paths` /
        // `field_visible`): the canonical key a container is stored under equals
        // `strip_node_indices` of the resolvable render path. This only holds
        // because resolvable paths carry CLEAN names (a range hint left in the
        // name would strip-to a different key and break the filter).
        //
        // Simulate the two flavors for a markup-named field. `resolvable` is what
        // `append_field_path_for` emits (clean name + ordinal, plus a parent
        // element index); `canon` is what `collect_visible_paths` records.
        let seg = clean_field_name("max sounds per tag [1,16]"); // build-time clean
        let resolvable = format!("ambient color#5[0]/{seg}#9");
        let canon = format!("ambient color/{seg}");
        assert_eq!(strip_node_indices(&resolvable), canon);
        assert_eq!(canon, "ambient color/max sounds per tag");
    }

    #[test]
    fn editable_color_hex_accepts_standard_rgb_codes() {
        assert_eq!(parse_rgb_hex("#FF8040").unwrap(), [255, 128, 64]);
        assert_eq!(parse_rgb_hex("00aaff").unwrap(), [0, 170, 255]);
        assert_eq!(format_rgb_hex(1.0, 0.5, 0.0), "#FF8000");
        assert!(parse_rgb_hex("#12345").is_err());
        assert!(parse_rgb_hex("#12XX56").is_err());
    }
}

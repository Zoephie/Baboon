//! Render-method lookup, cache access, and edit-target construction.

use super::*;

/// Parsed render-method definitions by cache key, `None` for one that could
/// not be read.
pub(in crate::app) type RenderMethodDefinitionCache = HashMap<String, Option<Arc<RenderMethodDefinition>>>;
/// Parsed render-method options by cache key, `None` for one that could not
/// be read.
pub(in crate::app) type RenderMethodOptionCache = HashMap<String, Option<Arc<RenderMethodOption>>>;

/// What the shader grid is built from, kept between frames: render-method
/// definitions and options, Reach shader templates, and Halo 2 shader
/// templates.
#[derive(Default)]
pub(in crate::app) struct RenderMethodCaches {
    /// Source-local render-method definitions; `None` is a cached miss.
    pub(in crate::app) rmdf: RenderMethodDefinitionCache,
    /// Source-local render-method options; `None` is a cached miss.
    pub(in crate::app) rmop: RenderMethodOptionCache,
    /// Reach shader templates the grid reads.
    pub(in crate::app) templates: ShaderTemplateCache,
    pub(in crate::app) h2_templates: H2TemplateCache,
}

impl RenderMethodCaches {
    /// Drop every render-method definition, option and Reach shader
    /// template; Halo 2's templates check their files themselves.
    pub(in crate::app) fn forget_render_methods(&mut self) {
        self.rmdf.clear();
        self.rmop.clear();
        self.forget_shader_templates();
    }

    /// Drop the Reach shader templates.
    pub(in crate::app) fn forget_shader_templates(&mut self) {
        self.templates.clear();
    }
}

pub(in crate::app) fn render_method_flags_mask(render_method: &RenderMethod) -> u64 {
    let mut mask = 0u64;
    for flag in render_method.flags.get() {
        let bit = match flag {
            GlobalRenderMethodFlags::DontFogMe => 0,
            GlobalRenderMethodFlags::UseCustomSetting => 1,
            GlobalRenderMethodFlags::CalculateZCamera => 2,
            GlobalRenderMethodFlags::NeverRenderForShields => 3,
            GlobalRenderMethodFlags::OnlyRenderForShields => 4,
        };
        mask |= 1u64 << bit;
    }
    mask
}

/// The render method's `flags` as the tag stores them, with every bit the
/// field's schema names. Read from the field rather than the typed flags so a
/// game's own bits are offered (Reach's and Halo 4's shield flags) and a bit
/// no option names survives a toggle of another.
pub(in crate::app) fn render_method_flags_schema(tag: &TagFile, path: &str) -> Option<(u64, Vec<ShaderFlagOption>)> {
    if path.is_empty() {
        return None;
    }
    let field = tag.root().field_path(path)?;
    let raw = match field.value()? {
        blam_tags::TagFieldData::ByteFlags { value, .. } => u64::from(value),
        blam_tags::TagFieldData::WordFlags { value, .. } => u64::from(value),
        blam_tags::TagFieldData::LongFlags { value, .. } => u64::from(value as u32),
        _ => return None,
    };
    let Some(blam_tags::TagOptions::Flags(options)) = field.options() else {
        return None;
    };
    let options = options
        .iter()
        .map(|option| ShaderFlagOption {
            bit: option.bit,
            label: blam_tags::parse_field_name(option.name).display().into_owned(),
        })
        .collect();
    Some((raw, options))
}

/// The path the field tree and Find address the field at `path` by: each
/// struct and field segment with its `#ordinal`, as `append_field_path_for`
/// writes it. Empty when `path` doesn't resolve, as then nothing is found.
/// `path` names fields of nested structs only (no block elements), as the
/// render_method rows' paths do.
pub(in crate::app) fn render_method_find_path(tag: &TagFile, path: &str) -> String {
    let mut canonical = String::new();
    let mut found = String::new();
    for segment in path.split('/').filter(|segment| !segment.is_empty()) {
        canonical = append_field_path(&canonical, segment);
        let Some(field) = tag.root().field_path(&canonical) else {
            return String::new();
        };
        found = append_field_path_for(&found, &field);
    }
    found
}

/// The `sort layer` field's option names and the index of its stored value.
pub(in crate::app) fn render_method_sort_layer_schema(tag: &TagFile, path: &str) -> Option<(usize, Vec<String>)> {
    if path.is_empty() {
        return None;
    }
    let field = tag.root().field_path(path)?;
    let Some(blam_tags::TagOptions::Enum { names, current }) = field.options() else {
        return None;
    };
    let index = usize::try_from(current?).ok()?;
    let names = names.iter().map(|name| blam_tags::parse_field_name(name).display().into_owned()).collect();
    Some((index, names))
}

pub(in crate::app) fn cached_render_method_definition(
    source: &TagSource,
    reference: &str,
    cache: &mut RenderMethodDefinitionCache,
) -> Option<Arc<RenderMethodDefinition>> {
    // A definition that cannot be read degrades to `None`, which is the
    // raw-field fallback. It no longer needs a panic to get there: an
    // `rmop`/`rmdf` from a custom kit naming an option this build has no
    // variant for used to be caught here, because blam-tags' enum resolver
    // panicked on the name (engine E01c-02); the resolver returns `None`
    // and the reader defaults now.
    cached_render_method_tag(source, reference, "render_method_definition", *b"rmdf", cache, |tag| {
        RenderMethodDefinition::from_tag(tag).ok()
    })
}

pub(in crate::app) fn cached_render_method_option(
    source: &TagSource,
    reference: &str,
    cache: &mut RenderMethodOptionCache,
) -> Option<Arc<RenderMethodOption>> {
    // As for the definition above: an rmop naming an option this build has
    // no variant for reads with that field defaulted, so "section omitted"
    // comes from `ok()`, not from a caught panic.
    cached_render_method_tag(source, reference, "render_method_option", *b"rmop", cache, |tag| {
        RenderMethodOption::from_tag(tag).ok()
    })
}

/// The tag `reference` names in `group`, parsed once by `parse` and cached
/// under `"{fourcc}:{reference}"`; a tag that cannot be read or parsed is
/// cached as `None`.
fn cached_render_method_tag<T>(
    source: &TagSource,
    reference: &str,
    group: &str,
    fourcc: [u8; 4],
    cache: &mut HashMap<String, Option<Arc<T>>>,
    parse: impl FnOnce(&TagFile) -> Option<T>,
) -> Option<Arc<T>> {
    if reference.is_empty() {
        return None;
    }
    let key = format!("{}:{reference}", String::from_utf8_lossy(&fourcc));
    if let Some(cached) = cache.get(&key) {
        return cached.clone();
    }
    let parsed = load_referenced_tag_from_source(source, reference, group, fourcc)
        .ok()
        .and_then(|tag| parse(&tag).map(Arc::new));
    cache.insert(key, parsed.clone());
    parsed
}

/// Why the shader grid built nothing for `tag`, for the raw-field fallback's
/// note. The grid's loaders keep only "it did not load", so this reads the
/// chain again, once, to name the step that failed and its error: the
/// shader's own render method, the definition it names, or neither.
pub(in crate::app) fn shader_editor_model_failure(tag: &TagFile, source: Option<&TagSource>) -> String {
    let Some(source) = source else {
        return "there is no editing kit to read its render method definition from".to_owned();
    };
    let method = match RenderMethod::from_tag(tag) {
        Ok(method) => method,
        Err(error) => return format!("the shader's own render method did not read ({error})"),
    };
    let path = &method.definition_path;
    if path.is_empty() {
        return "the shader names no render method definition".to_owned();
    }
    match load_referenced_tag_from_source(source, path, "render_method_definition", *b"rmdf") {
        Err(error) => format!("its render method definition {path} did not load ({error})"),
        Ok(definition) => match RenderMethodDefinition::from_tag(&definition) {
            Err(error) => format!("its render method definition {path} did not parse ({error})"),
            Ok(_) => format!("the shader grid could not be built from {path}"),
        },
    }
}

pub(in crate::app) fn render_method_edit_prefix(tag: &TagFile) -> String {
    if tag.root().field("render_method").is_some() {
        "render_method".to_owned()
    } else {
        String::new()
    }
}

pub(in crate::app) fn render_method_existing_field_path(
    tag: &TagFile,
    edit_prefix: &str,
    candidates: &[&str],
) -> String {
    for candidate in candidates {
        let path = append_field_path(edit_prefix, candidate);
        if tag.root().field_path(&path).is_some() {
            return path;
        }
    }
    candidates
        .first()
        .map(|candidate| append_field_path(edit_prefix, candidate))
        .unwrap_or_default()
}

/// One global material type a shader carries: its label, current value and
/// the field path that edits it.
pub(in crate::app) struct ShaderMaterialName {
    pub(in crate::app) label: String,
    pub(in crate::app) value: String,
    pub(in crate::app) edit_path: String,
    /// Whether the shader names a material itself, rather than leaving it
    /// unset (shown as `default_material`).
    pub(in crate::app) set: bool,
    /// The material a shader that leaves its own unset takes from its
    /// template.
    pub(in crate::app) inherited: Option<String>,
}

/// The shader's global material types: the root's `material name` string-id
/// (`material name 0`…`3` on a terrain shader, one per channel, up to 7 on
/// Reach's mux shader).
///
/// They live on the shader's own root struct, not in its render method. This
/// used to read `render_method/global material type`, which no Halo 3, ODST,
/// Reach, Halo 4 or H2A shader has, so the row always showed
/// `default_material` and an edit failed to resolve.
pub(in crate::app) fn read_shader_material_names(tag: &TagFile) -> Vec<ShaderMaterialName> {
    let root = tag.root();
    root.fields()
        .filter(|field| field.clean_name().starts_with("material name"))
        .filter_map(|field| {
            let value = match field.value()? {
                TagFieldData::StringId(id) | TagFieldData::OldStringId(id) => id.string,
                _ => return None,
            };
            Some(ShaderMaterialName {
                label: field.clean_name().into_owned(),
                set: !value.is_empty(),
                inherited: None,
                value: if value.is_empty() {
                    "default_material".to_owned()
                } else {
                    value
                },
                edit_path: append_field_path_for("", &field),
            })
        })
        .collect()
}

/// Build the tag field paths for the `animated_index`-th animated
/// parameter of `param_index`-th render-method parameter. Relies on the
/// parsed `parameters` / `animated parameters` Vecs being 1:1 with their
/// schema blocks (both `from_struct` readers are infallible, so no
/// elements are skipped).
pub(in crate::app) fn animated_param_paths(
    prefix: &str,
    param_index: usize,
    animated_index: usize,
) -> FunctionEditPaths {
    let block_path = append_field_path(
        prefix,
        &format!("parameters[{param_index}]/animated parameters"),
    );
    let base = format!("{block_path}[{animated_index}]");
    FunctionEditPaths {
        data: FunctionDataStorage::DataField(append_field_path(&base, "function/data")),
        input_name: append_field_path(&base, "input name"),
        range_name: append_field_path(&base, "range name"),
        time_period: append_field_path(&base, "time period"),
        block_path,
        block_index: animated_index,
    }
}

pub(in crate::app) fn existing_shader_function_target(
    edit_prefix: &str,
    param_index: usize,
    output: RenderMethodAnimatedParameterType,
) -> ShaderFunctionCreateTarget {
    ShaderFunctionCreateTarget::ExistingParameter {
        animated_block_path: append_field_path(
            edit_prefix,
            &format!("parameters[{param_index}]/animated parameters"),
        ),
        output: FunctionOutput::RenderMethod(output),
    }
}

pub(in crate::app) fn new_shader_function_target(
    edit_prefix: &str,
    parameter_name: &str,
    parameter_type: ShaderParameterKind,
    output: RenderMethodAnimatedParameterType,
) -> ShaderFunctionCreateTarget {
    ShaderFunctionCreateTarget::NewParameter {
        parameters_block_path: append_field_path(edit_prefix, "parameters"),
        parameter_name: parameter_name.to_owned(),
        parameter_type,
        output: FunctionOutput::RenderMethod(output),
        seed: Vec::new(),
    }
}

/// The `parameter type` a new element for `parameter` gets: the option's
/// own, else `real` (an option whose type did not read). Written by name.
pub(in crate::app) fn shader_parameter_kind(parameter: &RenderMethodOptionParameter) -> ShaderParameterKind {
    ShaderParameterKind::RenderMethod(
        parameter
            .parameter_type
            .map_or(RenderMethodParameterType::Real, |kind| kind.get()),
    )
}

/// The op that creates a function from `target`: on the parameter that
/// exists, or on a new parameter made with it.
pub(in crate::app) enum ShaderFunctionCreateOp {
    Existing(ShaderOp),
    New(ShaderParamOp),
}

/// [`ShaderFunctionCreateOp`] for `target`, starting at `initial_function`.
pub(in crate::app) fn shader_function_create_op(
    target: &ShaderFunctionCreateTarget,
    initial_function: Vec<u8>,
) -> ShaderFunctionCreateOp {
    match target {
        ShaderFunctionCreateTarget::ExistingParameter {
            animated_block_path,
            output,
        } => ShaderFunctionCreateOp::Existing(ShaderOp {
            animated_block_path: animated_block_path.clone(),
            output: *output,
            initial_function,
            wrapper_fields: Vec::new(),
        }),
        ShaderFunctionCreateTarget::NewParameter {
            parameters_block_path,
            parameter_name,
            parameter_type,
            output,
            seed,
        } => ShaderFunctionCreateOp::New(ShaderParamOp {
            parameters_block_path: parameters_block_path.clone(),
            parameter_name: parameter_name.clone(),
            parameter_type: Some(*parameter_type),
            initial_fields: seed.clone(),
            animated_parameters: vec![ShaderParamInitialAnimated {
                output: *output,
                initial_function,
                wrapper_fields: Vec::new(),
            }],
        }),
    }
}

/// [`shader_function_create_op`] as the grid's context action.
pub(in crate::app) fn shader_function_action(
    target: &ShaderFunctionCreateTarget,
    initial_function: Vec<u8>,
) -> ShaderContextAction {
    match shader_function_create_op(target, initial_function) {
        ShaderFunctionCreateOp::Existing(op) => ShaderContextAction::AnimatedParameter(op),
        ShaderFunctionCreateOp::New(op) => ShaderContextAction::ParameterOp(op),
    }
}

pub(in crate::app) fn push_shader_context_action(
    edit: &mut FieldEditContext<'_>,
    action: &ShaderContextAction,
) {
    edit.push_ops(shader_context_action_ops(action));
}

/// The edits `action` makes.
pub(in crate::app) fn shader_context_action_ops(action: &ShaderContextAction) -> DeferredOps {
    let mut ops = DeferredOps::default();
    match action {
        ShaderContextAction::AnimatedParameter(op) => ops.shader_ops.push(op.clone()),
        ShaderContextAction::FieldEdits(edits) => ops.pending.extend(edits.iter().cloned()),
        ShaderContextAction::BlockOps(edits) => ops.block_ops.extend(edits.iter().cloned()),
        ShaderContextAction::ParameterOp(op) => ops.shader_param_ops.push(op.clone()),
        ShaderContextAction::H2ParameterOp(op) => ops.h2_shader_param_ops.push(op.clone()),
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Forgetting the render methods drops the definitions, options and
    /// Reach templates; forgetting the templates drops only those.
    #[test]
    fn forgetting_render_methods_drops_what_the_grid_was_built_from() {
        let mut caches = RenderMethodCaches::default();
        let fill = |caches: &mut RenderMethodCaches| {
            caches.rmdf.insert("rmdf".to_owned(), None);
            caches.rmop.insert("rmop".to_owned(), None);
            caches.templates.insert("template".to_owned(), None);
        };
        fill(&mut caches);
        caches.forget_shader_templates();
        assert!(caches.templates.is_empty());
        assert_eq!((caches.rmdf.len(), caches.rmop.len()), (1, 1));
        fill(&mut caches);
        caches.forget_render_methods();
        assert!(caches.rmdf.is_empty() && caches.rmop.is_empty() && caches.templates.is_empty());
    }


    /// Reach's flags row offers its shield bits, and toggling a bit keeps one
    /// no option names.
    #[test]
    fn the_flags_row_offers_the_games_bits_and_keeps_unknown_ones() {
        let defs = crate::core::test_kits::definitions();
        let mut tag = TagFile::new(defs.join("haloreach_mcc/shader.json")).unwrap();
        let prefix = render_method_edit_prefix(&tag);
        let path = render_method_existing_field_path(&tag, &prefix, &["shader flags", "shader flags*"]);
        crate::core::document::apply::apply_field_edit(&mut tag, &path, &((1u64 << 3) | (1 << 9)).to_string()).unwrap();
        let (raw, options) = render_method_flags_schema(&tag, &path).unwrap();
        let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
        assert!(labels.contains(&"never render for shields") && labels.contains(&"only render for shields"), "{labels:?}");
        assert_eq!(raw, (1 << 3) | (1 << 9), "the unnamed bit 9 is part of the mask a toggle writes back");

        // Find matches the flags field's options by bit at the field tree's
        // path, with the labels this row paints: the row lights them there.
        let find_path = render_method_find_path(&tag, &path);
        let names = TagNameIndex::default();
        let found = crate::app::search::collect_find_occurrences(
            crate::app::search::FindSource { tag: &tag, tag_key: "k", names: &names, docs: None, labels: None },
            &crate::app::search::FindSearch {
                query: "only render for shields",
                look_in: crate::app::search::FindLookIn { field_names: false, field_values: true, blocks: false },
                match_case: true,
                whole_word: false,
                expert_mode: true,
                limit: None,
            },
        );
        let shields = options.iter().find(|option| option.label == "only render for shields").unwrap();
        assert!(
            found.iter().any(|hit| hit.field_path == find_path
                && hit.kind == crate::app::search::FindTargetKind::FlagOption(shields.bit)
                && *hit.text == *shields.label),
            "{find_path}: {found:?}"
        );

        let sort = render_method_existing_field_path(&tag, &prefix, &["sort layer", "sort layer*"]);
        crate::core::document::apply::apply_field_edit(&mut tag, &sort, "3").unwrap();
        let (index, names) = render_method_sort_layer_schema(&tag, &sort).unwrap();
        assert_eq!(names[index], "post-pass");
    }

    /// The raw-field fallback names the step that failed, not always the
    /// definition.
    #[test]
    fn the_fallback_note_names_why_the_grid_did_not_build() {
        let defs = crate::core::test_kits::definitions();
        let mut tag = TagFile::new(defs.join("haloreach_mcc/shader.json")).unwrap();
        assert!(shader_editor_model_failure(&tag, None).contains("no editing kit"));
        let root = crate::core::test_kits::unique_temp_path("shader-fallback");
        let source = TagSource::LooseFolder {
            root,
            game: Some(crate::core::game::GameId::HaloReach),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        };
        assert!(shader_editor_model_failure(&tag, Some(&source)).contains("names no render method definition"));
        let path = append_field_path(&render_method_edit_prefix(&tag), "definition");
        crate::core::document::apply::apply_field_edit_in_game(
            &mut tag,
            &path,
            "shaders\\missing.render_method_definition",
            Some(crate::core::game::GameId::HaloReach),
        )
        .unwrap();
        let why = shader_editor_model_failure(&tag, Some(&source));
        assert!(why.contains("shaders\\missing") && why.contains("did not load"), "{why}");
    }

    /// End to end against the shipped H3 tags: create a bool parameter the way the
    /// grid's "Override Default" does, and read back what landed.
    #[test]
    fn enabling_a_bool_shader_parameter_writes_it() {
        let path = std::path::Path::new(crate::core::test_kits::tag_path(
            "halo3_mcc",
            "objects/characters/brute/shaders/armor_lights.shader",
        ));
        if !path.exists() {
            eprintln!("skipping: no H3 editing kit");
            return;
        }
        let bytes = std::fs::read(path).expect("read shader");
        let mut tag = blam_tags::TagFile::read_from_bytes(&bytes).expect("parse shader");
        let prefix = render_method_edit_prefix(&tag);
        let block = append_field_path(&prefix, "parameters");

        for name in [
            "no_dynamic_lights",
            "use_material_texture",
            "order3_area_specular",
        ] {
            let op = ShaderParamOp {
                parameters_block_path: block.clone(),
                parameter_name: name.to_owned(),
                parameter_type: Some(ShaderParameterKind::RenderMethod(RenderMethodParameterType::Bool)),
                initial_fields: vec![
                    ShaderParamInitialField {
                        field: "int/bool".to_owned(),
                        input: "1".to_owned(),
                    },
                ],
                animated_parameters: Vec::new(),
            };
            let message = apply_one_shader_param_op(&mut tag, &op)
                .unwrap_or_else(|error| panic!("enabling {name} failed: {error}"));
            eprintln!("{message}");
        }

        // The values have to survive a save, not just the in-memory write.
        let saved = tag.write_to_bytes().expect("serialize");
        let reopened = blam_tags::TagFile::read_from_bytes(&saved).expect("reparse");
        let root = reopened.root();
        let parameters = root
            .field_path(&block)
            .and_then(|field| field.as_block())
            .expect("parameters block");
        let mut enabled = Vec::new();
        for index in 0..parameters.len() {
            let Some(element) = parameters.element(index) else {
                continue;
            };
            let name = element
                .field("parameter name")
                .and_then(|field| field.value())
                .and_then(|value| match value {
                    blam_tags::TagFieldData::StringId(s)
                    | blam_tags::TagFieldData::OldStringId(s) => Some(s.string),
                    _ => None,
                })
                .unwrap_or_default();
            let value = element
                .field_path("int\\bool")
                .and_then(|field| field.value())
                .and_then(|value| match value {
                    blam_tags::TagFieldData::LongInteger(v) => Some(v),
                    _ => None,
                });
            if value == Some(1) {
                enabled.push(name);
            }
        }
        for expected in [
            "no_dynamic_lights",
            "use_material_texture",
            "order3_area_specular",
        ] {
            assert!(
                enabled.iter().any(|name| name == expected),
                "{expected} is not enabled in the saved tag; enabled: {enabled:?}"
            );
        }
    }

    /// The two structural references — `definition` and `shader template` — were
    /// drawn as painted text with editing switched off, so a shader's render
    /// method definition could be read but never changed, unlike Foundation's
    /// expert mode. Guards the part that is easy to get wrong: the tag field paths
    /// the editor commits through. `definition` sits on the render_method block,
    /// but the template reference hangs off `postprocess[0]`, not the root.
    ///
    /// Ignored by default — it needs a loose Halo 3 tag tree.
    ///
    /// Run with:
    ///   BLAM_TEST_H3EK=~/Halo/halo3_mcc/tags \
    ///     cargo test structural_shader_references -- --ignored --nocapture
    #[test]
    #[ignore = "requires a loose Halo 3 tag tree; set BLAM_TEST_H3EK"]
    fn structural_shader_references_resolve_to_editable_reference_fields() {
        let root = crate::core::test_kits::h3ek_tags();
        if !root.is_dir() {
            eprintln!("skipping: set BLAM_TEST_H3EK to a Halo 3 kit's tags ({})", root.display());
            return;
        }
        let source = crate::core::source::TagSource::LooseFolder {
            root: root.clone(),
            game: Some(GameId::Halo3),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        };

        // Any shader that resolves its render-method chain will do; walk until one
        // builds a grid, so this does not hinge on one hand-picked tag.
        let mut caches = RenderMethodCaches::default();
        let mut checked = 0usize;
        for entry in walkdir_shaders(&root) {
            let Ok(tag) = blam_tags::TagFile::read(&entry) else {
                continue;
            };
            let Some(model) = super::build_shader_editor_model(
                &tag,
                u32::from_be_bytes(*b"rmsh"),
                Some(&source),
                &mut caches,
                None,
            ) else {
                continue;
            };

            assert!(
                !model.definition_edit_path.is_empty(),
                "{}: no edit path for `definition`",
                entry.display()
            );
            let field = tag
                .root()
                .field_path(&model.definition_edit_path)
                .unwrap_or_else(|| panic!("{}: definition path does not resolve", entry.display()));
            let Some(blam_tags::TagFieldData::TagReference(reference)) = field.value() else {
                panic!("{}: `definition` is not a tag reference", entry.display());
            };
            assert_eq!(
                reference.group_tag_and_name.map(|(_, name)| name),
                Some(model.definition_path.clone()),
                "{}: the edit path addresses a different reference than the row shows",
                entry.display()
            );

            // The template only exists once a postprocess block does.
            if let Some(template) = model.shader_template_path.as_deref() {
                assert!(
                    !model.shader_template_edit_path.is_empty(),
                    "{}: no edit path for `shader template`",
                    entry.display()
                );
                let field = tag
                    .root()
                    .field_path(&model.shader_template_edit_path)
                    .unwrap_or_else(|| {
                        panic!("{}: shader template path does not resolve", entry.display())
                    });
                let Some(blam_tags::TagFieldData::TagReference(reference)) = field.value() else {
                    panic!(
                        "{}: `shader template` is not a tag reference",
                        entry.display()
                    );
                };
                assert_eq!(
                    reference.group_tag_and_name.map(|(_, name)| name),
                    Some(template.to_owned()),
                    "{}: template edit path addresses a different reference",
                    entry.display()
                );
            }
            checked += 1;
            if checked >= 5 {
                break;
            }
        }
        assert!(
            checked > 0,
            "no shader in this tag tree built a grid to check"
        );
        println!("checked {checked} shader(s)");
    }

    /// Up to 401 `.shader` files under `root`: enough to cover the kit's
    /// kinds without reading every one.
    fn walkdir_shaders(root: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "shader") {
                    out.push(path);
                    if out.len() > 400 {
                        return out;
                    }
                }
            }
        }
        out
    }

    /// The row being drawn is only half of "editable" — the commit has to land.
    /// This drives the same path the widget pushes (`apply_pending_edits` at the
    /// resolved edit path) and checks the reference actually changes on the tag.
    ///
    /// Ignored by default — it needs a loose Halo 3 tag tree.
    ///
    /// Run with:
    ///   BLAM_TEST_H3EK=~/Halo/halo3_mcc/tags \
    ///     cargo test committing_a_structural_reference -- --ignored --nocapture
    #[test]
    #[ignore = "requires a loose Halo 3 tag tree; set BLAM_TEST_H3EK"]
    fn committing_a_structural_reference_rewrites_the_tag() {
        let root = crate::core::test_kits::h3ek_tags();
        if !root.is_dir() {
            eprintln!("skipping: set BLAM_TEST_H3EK to a Halo 3 kit's tags ({})", root.display());
            return;
        }
        let source = crate::core::source::TagSource::LooseFolder {
            root: root.clone(),
            game: Some(GameId::Halo3),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        };
        let mut caches = RenderMethodCaches::default();

        for entry in walkdir_shaders(&root) {
            let Ok(mut tag) = blam_tags::TagFile::read(&entry) else {
                continue;
            };
            let Some(model) = super::build_shader_editor_model(
                &tag,
                u32::from_be_bytes(*b"rmsh"),
                Some(&source),
                &mut caches,
                None,
            ) else {
                continue;
            };
            if model.definition_edit_path.is_empty() {
                continue;
            }

            let before = model.definition_path.clone();
            let after = "shaders\\custom_definition";
            assert_ne!(before, after, "pick a value that is actually a change");

            let mut dirty = crate::app::Dirty::default();
            let applied = crate::core::document::apply::apply_pending_edits(
                &mut tag,
                vec![crate::app::PendingFieldEdit {
                    path: model.definition_edit_path.clone(),
                    input: format!("{after}.render_method_definition"),
                }],
                &mut dirty,
                // `render_method_definition` is in no hand-written table: only
                // this game's own definitions answer it, and this commit is what
                // used to be refused as an unknown tag group.
                source.game(),
            );
            assert!(
                applied
                    .outcomes
                    .iter()
                    .all(|outcome| outcome.result.is_ok()),
                "{}: commit failed: {:?}",
                entry.display(),
                applied.status
            );
            assert!(dirty.is_set(), "a committed edit marks the document dirty");

            let field = tag
                .root()
                .field_path(&model.definition_edit_path)
                .expect("definition still resolves");
            let Some(blam_tags::TagFieldData::TagReference(reference)) = field.value() else {
                panic!("definition stopped being a tag reference");
            };
            assert_eq!(
                reference
                    .group_tag_and_name
                    .map(|(_, name)| name)
                    .as_deref(),
                Some(after),
                "{}: the reference did not take the committed value",
                entry.display()
            );
            println!("{}: {before:?} -> {after:?}", entry.display());
            return;
        }
        panic!("no shader in this tag tree built a grid to commit against");
    }
}

//! Shaders a tag embeds rather than references, drawn as the shader grid in place of
//! their fields: a Halo 2 particle's `shader template` and `shader parameters`, and the
//! render method (`actual shader?`) a Halo 3 to Reach particle, beam, contrail, light
//! volume or decal system carries, and the material (`actual material?`) a Halo 4 or Halo
//! 2 Anniversary one does. The grid is the shader pages' Simplified view, and its rows
//! edit the tag's own fields.

use super::*;

/// A shader a tag embeds.
#[derive(Clone, Copy)]
pub(in crate::app) enum EmbeddedShader {
    /// A Halo 2 particle's shader: its `shader template` and `shader parameters`.
    Halo2Particle,
    /// A render method, drawn as a shader tag of this group (`rmp `, `rmb `...).
    RenderMethod { group: u32 },
    /// A material, drawn as a material tag.
    Material,
}

/// The shader a struct holds, read from its definition: each effect system keeps a whole
/// render method for its own shader type, or from Halo 4 on a material. Halo 4 and Halo 2
/// Anniversary draw with the material, so a render method kept beside it there stays
/// fields. `None` for any other struct.
pub(in crate::app) fn embedded_shader_in(tag_struct: TagStruct<'_>, game: Option<GameId>) -> Option<EmbeddedShader> {
    let group = match tag_struct.definition().name() {
        "material_struct" => return Some(EmbeddedShader::Material),
        _ if matches!(game, Some(GameId::Halo4 | GameId::Halo2Amp)) => return None,
        "shader_particle_struct_definition" => b"rmp ",
        "shader_beam_struct_definition" => b"rmb ",
        "shader_contrail_struct_definition" => b"rmc ",
        "shader_light_volume_struct_definition" => b"rmlv",
        "shader_decal_struct_definition" => b"rmd ",
        _ => return None,
    };
    Some(EmbeddedShader::RenderMethod { group: u32::from_be_bytes(*group) })
}

/// Whether `tag_struct` is a render method Halo 4 or Halo 2 Anniversary keeps beside its
/// material: the game draws with the material, so the field page hides it outside Expert
/// mode, as it does a hidden field. Some tags carry one their definition no longer lists
/// (an older light volume's `actual shader?`).
pub(in crate::app) fn is_unused_render_method(tag_struct: TagStruct<'_>, game: Option<GameId>) -> bool {
    matches!(game, Some(GameId::Halo4 | GameId::Halo2Amp))
        && embedded_shader_in(tag_struct, Some(GameId::Halo3)).is_some_and(|shader| {
            matches!(shader, EmbeddedShader::RenderMethod { .. })
        })
}

/// Which of a Halo 2 particle's shader fields `field` is, on the particle's root: the
/// template reference the grid is drawn at (`true`), or the parameters it shows (`false`).
pub(in crate::app) fn halo2_particle_shader_field(edit: &FieldEditContext<'_>, field: &TagField<'_>) -> Option<bool> {
    if edit.game != Some(GameId::Halo2) || edit.group_tag != u32::from_be_bytes(*b"prt3") {
        return None;
    }
    let name = field.name();
    if name.eq_ignore_ascii_case(H2ShaderFields::PARTICLE.template) {
        Some(true)
    } else if name.eq_ignore_ascii_case(H2ShaderFields::PARTICLE.parameters) {
        Some(false)
    } else {
        None
    }
}

/// The grid of the shader embedded at `path`, built once per revision of the tag (and
/// what it reads against) as it is first asked for. `None` outside a tag pane, and where
/// no grid can be built (a definition or template that does not load), which leaves the
/// shader's fields to show as they are.
pub(in crate::app) fn embedded_shader_model(
    edit: &mut FieldEditContext<'_>,
    path: &str,
    shader: EmbeddedShader,
) -> Option<Arc<ShaderEditorModel>> {
    let names = edit.names();
    let open_tags = edit.open_tags;
    let tag_key = edit.tag_key;
    let docs = edit.docs;
    let EmbeddedShaders { state, source, revision, tag } = edit.shaders.as_mut()?;
    let build = GridBuild {
        models: state.shader_models,
        render_methods: state.render_methods,
        tag_key,
        revision: *revision,
        tag,
        source: *source,
        names,
        open_tags,
        docs,
    };
    embedded_grid_model(build, path, shader)
}

/// What a shader grid is built from: the kit's grid memos and render-method caches (the
/// ones its pages draw from, so a grid is built once for drawing and Find both), the tag
/// at its draw revision, and what the grid reads against.
pub(in crate::app) struct GridBuild<'a> {
    pub(in crate::app) models: &'a mut ShaderModelCache,
    pub(in crate::app) render_methods: &'a mut RenderMethodCaches,
    pub(in crate::app) tag_key: &'a str,
    pub(in crate::app) revision: DrawRevision,
    pub(in crate::app) tag: &'a TagFile,
    pub(in crate::app) source: Option<&'a TagSource>,
    pub(in crate::app) names: &'a TagNameIndex,
    pub(in crate::app) open_tags: Option<&'a dyn OpenTags>,
    pub(in crate::app) docs: Option<&'a DefDocs>,
}

/// [`embedded_shader_model`] for whoever holds the caches: the grid of the shader
/// embedded at `path`, remembered for the tag's revision.
pub(in crate::app) fn embedded_grid_model(
    build: GridBuild<'_>,
    path: &str,
    shader: EmbeddedShader,
) -> Option<Arc<ShaderEditorModel>> {
    let GridBuild { models, render_methods, tag_key, revision, tag, source, names, open_tags, docs } = build;
    if !models.get(tag_key).is_some_and(|memo| memo.revision == revision) {
        // A tag that is not a shader keeps no grid of its own, only those it embeds.
        let memo = ShaderModelMemo { revision, model: None, failure: None, embedded: Vec::new() };
        models.insert(tag_key.to_owned(), memo);
    }
    let memo = models.get_mut(tag_key)?;
    if let Some((_, model)) = memo.embedded.iter().find(|(at, _)| at == path) {
        return model.clone();
    }
    let model = match shader {
        EmbeddedShader::Halo2Particle => build_h2_shader_grid(
            tag.root(),
            H2ShaderFields::PARTICLE,
            names,
            source,
            &mut render_methods.h2_templates,
        ),
        EmbeddedShader::RenderMethod { group } => {
            build_embedded_shader_editor_model(tag, path, group, source, render_methods, open_tags)
        }
        // The effect system's definition holds the material struct's markup too, which
        // keeps the properties a material page hides hidden here.
        EmbeddedShader::Material => {
            build_embedded_material_editor_model(tag, path, source, &mut render_methods.h2_templates, docs)
        }
    }
    .map(Arc::new);
    memo.embedded.push((path.to_owned(), model.clone()));
    model
}

/// Draw the shader embedded at `path` as the Simplified shader grid. `false`, drawing
/// nothing, where there is no grid for it.
pub(in crate::app) fn draw_embedded_shader(
    ui: &mut Ui,
    path: &str,
    shader: EmbeddedShader,
    edit: &mut FieldEditContext<'_>,
) -> bool {
    let Some(model) = embedded_shader_model(edit, path, shader) else {
        return false;
    };
    let Some(shaders) = edit.shaders.take() else {
        return false;
    };
    // Always Simplified, as in the Material Editor: one Value column, defaults dimmed.
    let classic = std::mem::replace(&mut edit.shader_grid_classic, false);
    let expert_mode = edit.expert_mode;
    ui.push_id(("embedded_shader", path), |ui| {
        ui.vertical(|ui| {
            draw_shader_editor_model(
                ui,
                &model,
                shaders.state.color_popup,
                shaders.state.function_popup,
                edit,
                (expert_mode, path),
            );
        });
    });
    edit.shader_grid_classic = classic;
    edit.shaders = Some(shaders);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::game::GameId;

    /// A kit tag at `relative` (`/`-separated) and its kit as a source, or `None`
    /// (skipping) where the kit isn't installed.
    fn kit_tag(game: GameId, relative: &str, group: [u8; 4]) -> Option<(TagFile, TagSource)> {
        let root = crate::core::test_kits::kit_tags(game);
        let path = relative.split('/').fold(root.clone(), |path, segment| path.join(segment));
        if !path.exists() {
            crate::core::test_kits::skip_missing_kit_file(game.as_str(), &path);
            return None;
        }
        let definitions = crate::core::test_kits::definitions();
        let tag = crate::core::source::read_tag_at_path(&path, Some(game), Some(definitions), u32::from_be_bytes(group))
            .expect("the kit tag reads");
        let source = TagSource::LooseFolder { root, game: Some(game), definitions_root: definitions.to_path_buf() };
        Some((tag, source))
    }

    /// Every embedded shader in `tag_struct` and the first element of each block below
    /// it, with the path the field page would draw it at.
    fn embedded_shaders(
        tag_struct: TagStruct<'_>,
        prefix: &str,
        game: GameId,
        found: &mut Vec<(String, EmbeddedShader)>,
    ) {
        for field in tag_struct.fields_all() {
            let path = append_field_path_for(prefix, &field);
            if let Some(nested) = field.as_struct() {
                match embedded_shader_in(nested, Some(game)) {
                    Some(shader) => found.push((path, shader)),
                    None => embedded_shaders(nested, &path, game, found),
                }
            } else if let Some(element) = field.as_block().and_then(|block| block.element(0)) {
                embedded_shaders(element, &format!("{path}[0]"), game, found);
            }
        }
    }

    /// The paths the grid's rows edit, besides the keys of overrides a first edit makes
    /// (`parameters/<name>/...`, `h2-create-function:...`).
    fn edit_paths(model: &ShaderEditorModel) -> Vec<&str> {
        model
            .top_rows
            .iter()
            .chain(model.sections.iter().flat_map(|section| &section.rows))
            .filter_map(|row| row.edit.as_ref()?.path.as_deref())
            .filter(|path| !path.contains('<') && !path.starts_with("h2-create"))
            .collect()
    }

    /// Asserts that every row of `model` edits a field of `tag` under `prefix`.
    fn assert_edits_under(tag: &TagFile, model: &ShaderEditorModel, prefix: &str) {
        let paths = edit_paths(model);
        assert!(!paths.is_empty(), "the grid edits something");
        for path in paths {
            assert!(path.starts_with(prefix), "{path} is not under {prefix}");
            assert!(tag.root().field_path(path).is_some(), "{path} is not a field of the tag");
        }
    }

    /// A Halo 2 particle's shader is its template and parameters, as Guerilla shows it:
    /// the template's sections over the particle's `shader parameters`, with no standard
    /// parameters (the particle's own `flags` are not the shader's).
    #[test]
    fn a_halo2_particles_shader_is_its_templates_grid() {
        let Some((tag, source)) =
            kit_tag(GameId::Halo2, "effects/objects/weapons/pistol/magnum/magnum_casings.particle", *b"prt3")
        else {
            return;
        };
        let model = build_h2_shader_grid(
            tag.root(),
            H2ShaderFields::PARTICLE,
            &TagNameIndex::default(),
            Some(&source),
            &mut H2TemplateCache::default(),
        )
        .expect("the particle's grid builds");
        let titles: Vec<&str> = model.sections.iter().map(|section| section.title.as_str()).collect();
        assert_eq!(titles, ["TRANSPARENT", "RAW PARAMETERS"]);
        assert_edits_under(&tag, &model, "shader ");
        let paths = edit_paths(&model);
        assert!(paths.contains(&"shader template"), "{paths:?}");
        assert!(paths.contains(&"shader parameters[0]/bitmap"), "{paths:?}");
    }

    /// Halo 3 to Reach effect systems embed a whole render method, at the top of a
    /// particle and in each beam or decal: each builds the grid its shader type would,
    /// editing the struct in place.
    #[test]
    fn embedded_render_methods_build_grids_that_edit_them() {
        let cases = [
            (GameId::Halo3, "objects/weapons/rifle/assault_rifle/fx/particles/muzzle_flash_long.particle", b"prt3", b"rmp "),
            (GameId::Halo3, "objects/weapons/support_high/spartan_laser/fx/firing_1p.beam_system", b"beam", b"rmb "),
            (GameId::HaloReach, "objects/weapons/grenade/plasma_grenade/fx/detonation.decal_system", b"decs", b"rmd "),
        ];
        for (game, relative, group, shader_group) in cases {
            let Some((tag, source)) = kit_tag(game, relative, *group) else {
                continue;
            };
            let mut found = Vec::new();
            embedded_shaders(tag.root(), "", game, &mut found);
            let [(path, EmbeddedShader::RenderMethod { group })] = found.as_slice() else {
                panic!("{relative} embeds one render method: {:?}", found.iter().map(|(path, _)| path).collect::<Vec<_>>());
            };
            assert_eq!(*group, u32::from_be_bytes(*shader_group), "{relative}");
            let model = build_embedded_shader_editor_model(
                &tag,
                path,
                *group,
                Some(&source),
                &mut RenderMethodCaches::default(),
                None,
            )
            .unwrap_or_else(|| panic!("{relative}'s grid builds"));
            assert!(!model.categories.is_empty(), "{relative} has its categories");
            assert_edits_under(&tag, &model, path);
        }
    }

    /// Halo 2 Anniversary (and Halo 4) particles embed a material, which draws as a
    /// material tag's grid, editing the struct in place. The render method kept beside it,
    /// which the game doesn't draw with, is no grid.
    #[test]
    fn an_embedded_material_builds_a_material_grid() {
        let Some((tag, source)) = kit_tag(
            GameId::Halo2Amp,
            "objects/weapons/grenade/last_gasp_grenade/fx/particles/fireball.particle",
            *b"prt3",
        ) else {
            return;
        };
        let mut found = Vec::new();
        embedded_shaders(tag.root(), "", GameId::Halo2Amp, &mut found);
        let [(path, EmbeddedShader::Material)] = found.as_slice() else {
            panic!("the particle's one grid is its material: {:?}", found.iter().map(|(path, _)| path).collect::<Vec<_>>());
        };
        let model = build_embedded_material_editor_model(&tag, path, Some(&source), &mut H2TemplateCache::default(), None)
            .expect("the material's grid builds");
        assert!(model.sections.iter().any(|section| section.title == "MATERIAL PROPERTIES"));
        assert_edits_under(&tag, &model, path);
    }

    /// On the field page, an embedded render method is its grid, built once for the
    /// tag's revision rather than every frame; with no grid to build (no source to read
    /// the definition from), its fields show as before.
    #[test]
    fn the_field_page_draws_an_embedded_shader_as_its_grid() {
        let Some((tag, source)) = kit_tag(
            GameId::Halo3,
            "objects/weapons/rifle/assault_rifle/fx/particles/muzzle_flash_long.particle",
            *b"prt3",
        ) else {
            return;
        };
        let draw = |source: Option<&TagSource>, frames: usize| {
            let (mut models, mut render_methods) = (ShaderModelCache::new(), RenderMethodCaches::default());
            let (mut color_popup, mut function_popup) = (None, None);
            let mut sinks = crate::app::editor::state::EditSinks::default();
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::app::foundation_fonts());
            let mut texts = Vec::new();
            {
                let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
                edit.game = Some(GameId::Halo3);
                edit.group_tag = u32::from_be_bytes(*b"prt3");
                edit.shaders = Some(EmbeddedShaders {
                    state: ShaderPageState {
                        shader_models: &mut models,
                        render_methods: &mut render_methods,
                        color_popup: &mut color_popup,
                        function_popup: &mut function_popup,
                    },
                    source,
                    revision: DrawRevision::default(),
                    tag: &tag,
                });
                for _ in 0..frames {
                    let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            crate::app::editor::fields::draw_struct_fields(ui, tag.root(), 0, "", &mut edit);
                        });
                    });
                    texts = crate::app::painted_texts(&output).into_iter().map(|(text, _)| text).collect::<Vec<_>>();
                }
            }
            let built = models.get("test").map_or(0, |memo| memo.embedded.len());
            (texts, built)
        };
        let (texts, built) = draw(Some(&source), 3);
        assert!(texts.iter().any(|text| text == "CATEGORIES"), "the grid is drawn: {texts:?}");
        assert!(texts.iter().any(|text| text == "Shader"), "under a shader group");
        assert_eq!(built, 1, "built once over three frames");
        let (texts, _) = draw(None, 1);
        assert!(!texts.iter().any(|text| text == "CATEGORIES"));
        assert!(texts.iter().any(|text| text.starts_with("actual shader")), "its fields show: {texts:?}");
    }

    /// Halo 2 Anniversary draws a light volume with its material, so the render method an
    /// older one still carries (`actual shader?`, gone from the definition) is hidden
    /// beside the Material group, as a hidden field is, and shown in Expert mode.
    #[test]
    fn a_render_method_kept_beside_a_material_shows_only_in_expert_mode() {
        let Some((tag, source)) = kit_tag(
            GameId::Halo2Amp,
            "fx/reach/material_effects/vehicles/rolling/warthog/test.light_volume_system",
            *b"ltvl",
        ) else {
            return;
        };
        let draw = |expert_mode: bool| {
            let (mut models, mut render_methods) = (ShaderModelCache::new(), RenderMethodCaches::default());
            let (mut color_popup, mut function_popup) = (None, None);
            let mut sinks = crate::app::editor::state::EditSinks::default();
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::app::foundation_fonts());
            let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
            edit.game = Some(GameId::Halo2Amp);
            edit.group_tag = u32::from_be_bytes(*b"ltvl");
            edit.expert_mode = expert_mode;
            edit.shaders = Some(EmbeddedShaders {
                state: ShaderPageState {
                    shader_models: &mut models,
                    render_methods: &mut render_methods,
                    color_popup: &mut color_popup,
                    function_popup: &mut function_popup,
                },
                source: Some(&source),
                revision: DrawRevision::default(),
                tag: &tag,
            });
            let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    crate::app::editor::fields::draw_struct_fields(ui, tag.root(), 0, "", &mut edit);
                });
            });
            crate::app::painted_texts(&output).into_iter().map(|(text, _)| text).collect::<Vec<_>>()
        };
        let texts = draw(false);
        assert!(texts.iter().any(|text| text == "Material"), "the material's group: {texts:?}");
        assert!(!texts.iter().any(|text| text.starts_with("actual shader")), "no leftover: {texts:?}");
        let texts = draw(true);
        assert!(texts.iter().any(|text| text.starts_with("actual shader")), "Expert mode shows it: {texts:?}");
    }
}

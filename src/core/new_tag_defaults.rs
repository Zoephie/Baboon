//! The values a game's tools give a new tag beyond the zero-filled defaults.
//!
//! The tools fill these at creation through struct "new procs": placement-new
//! of a struct calls its vtable's `new_proc`. The only ones Baboon applies are
//! the render-method subclass procs, which name the shader's render method
//! definition so the shader grid can show its options straight away (Halo 3
//! Guerilla 0x140636770.., ODST Guerilla 0x140682C50.., Reach ManagedBlam
//! 0x1808053D0.., Halo 4 tag_test 0x14087CAF0.., H2AMP tag_test
//! 0x14087A5D0..). Each sets `definition` to `rmdf` `shaders\<name>` without
//! checking that the tag exists: Halo 4's kit ships only `shaders\particle`,
//! and its tool sets the others anyway.
//!
//! The procs run wherever the struct is placed, so a new `particle` tag's
//! inline `actual shader?` gets the particle defaults too.

use blam_tags::math::RealRgbColor;
use blam_tags::{TagFieldData, TagFieldType, TagFile, TagReferenceData, TagStructMut};

use crate::core::game::GameId;

/// What a render-method subclass struct's new proc writes.
struct RenderMethodNewProc {
    /// The render method definition it names, under `shaders\`.
    definition: &'static str,
    /// The `version!` Reach's, Halo 4's and H2AMP's procs write; `None` where
    /// they leave it.
    version: Option<i8>,
}

/// The new proc of the render-method subclass struct named `structure`, in
/// any game. A game's tool has a proc for exactly the subclass structs its
/// definitions carry, so the struct name alone picks it once
/// [`writes_render_method_defaults`] has passed the game.
fn render_method_new_proc(structure: &str) -> Option<RenderMethodNewProc> {
    let (definition, version) = match structure {
        "shader_struct_definition" => ("shader", Some(8)),
        "shader_black_struct_definition" => ("black", None),
        "shader_custom_struct_definition" => ("custom", Some(8)),
        "shader_halogram_struct_definition" => ("halogram", Some(8)),
        "shader_fur_struct_definition" => ("fur", Some(8)),
        "shader_fur_stencil_struct_definition" => ("fur_stencil", Some(8)),
        "shader_foliage_struct_definition" => ("foliage", Some(8)),
        "shader_glass_struct_definition" => ("glass", Some(8)),
        "shader_skin_struct_definition" => ("skin", Some(8)),
        "shader_cortana_struct_definition" => ("cortana", Some(8)),
        "shader_terrain_struct_definition" => ("terrain", Some(1)),
        "shader_mux_material_struct_definition" => ("mux_material", Some(8)),
        "shader_mux_struct_definition" => ("mux", Some(1)),
        "shader_particle_struct_definition" => ("particle", None),
        "shader_contrail_struct_definition" => ("contrail", None),
        "shader_light_volume_struct_definition" => ("light_volume", None),
        "shader_beam_struct_definition" => ("beam", None),
        "shader_decal_struct_definition" => ("decal", None),
        "shader_waterfall_struct_definition" => ("waterfall", None),
        "shader_water_struct_definition" => ("water", None),
        "shader_screen_struct_definition" => ("screen", None),
        _ => return None,
    };
    Some(RenderMethodNewProc {
        definition,
        version,
    })
}

/// The games whose tools have render-method new procs. Campaign Evolved has
/// render-method groups too, but no tool of its own to follow.
fn writes_render_method_defaults(game: GameId) -> bool {
    matches!(
        game,
        GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp
    )
}

/// Reach's, Halo 4's and H2AMP's procs, which also write `version!` and the
/// particle struct's tints and weights. Halo 3's render_method has no
/// `version!`; ODST's has one, which no ODST proc writes.
fn writes_versions(game: GameId) -> bool {
    matches!(game, GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp)
}

/// Give a tag `TagFile::new` just built the values `game`'s tools give a new
/// tag of its group. Every other game and group is left as it is.
pub(crate) fn apply_new_tag_defaults(tag: &mut TagFile, game: GameId) {
    if writes_render_method_defaults(game) {
        apply_struct_new_procs(tag.root_mut(), game);
    }
}

fn apply_struct_new_procs(mut element: TagStructMut<'_>, game: GameId) {
    if let Some(proc) = render_method_new_proc(element.as_ref().name()) {
        apply_render_method_new_proc(&mut element, &proc, game);
    }
    element.for_each_field_mut(|mut field| match field.as_ref().field_type() {
        TagFieldType::Struct => {
            if let Some(sub) = field.as_struct_mut() {
                apply_struct_new_procs(sub, game);
            }
        }
        TagFieldType::Array => {
            if let Some(mut array) = field.as_array_mut() {
                array.for_each_element_mut(|element| apply_struct_new_procs(element, game));
            }
        }
        _ => {}
    });
}

fn apply_render_method_new_proc(
    subclass: &mut TagStructMut<'_>,
    proc: &RenderMethodNewProc,
    game: GameId,
) {
    // A standalone shader tag embeds `render_method` as a struct; the inline
    // copies in `particle` and the effect systems have its fields flattened
    // into the subclass struct.
    let embedded = subclass
        .as_ref()
        .field("render_method")
        .is_some_and(|field| field.as_struct().is_some());
    if embedded {
        if let Some(mut field) = subclass.field_mut("render_method")
            && let Some(mut render_method) = field.as_struct_mut()
        {
            write_render_method_fields(&mut render_method, proc, game);
        }
    } else {
        write_render_method_fields(subclass, proc, game);
    }
    if writes_versions(game) && proc.definition == "particle" {
        let white = RealRgbColor {
            red: 1.0,
            green: 1.0,
            blue: 1.0,
        };
        set_field(subclass, "bright tint", TagFieldData::RealRgbColor(white));
        set_field(subclass, "ambient tint", TagFieldData::RealRgbColor(white));
        set_field(subclass, "contrast", TagFieldData::Real(0.5));
        set_field(subclass, "blur weight", TagFieldData::Real(2.0));
        set_field(subclass, "intensity scale", TagFieldData::Real(1.0));
    }
}

fn write_render_method_fields(
    render_method: &mut TagStructMut<'_>,
    proc: &RenderMethodNewProc,
    game: GameId,
) {
    set_field(
        render_method,
        "definition",
        TagFieldData::TagReference(TagReferenceData {
            group_tag_and_name: Some((
                u32::from_be_bytes(*b"rmdf"),
                format!("shaders\\{}", proc.definition),
            )),
        }),
    );
    if writes_versions(game)
        && let Some(version) = proc.version
    {
        set_field(render_method, "version", TagFieldData::CharInteger(version));
    }
    // Reach's render_method postprocess (ManagedBlam 0x1807F1480) turns an
    // `invalid` sort layer into `normal`, so a shader Foundation creates
    // saves as `normal`. Halo 4's kit keeps `invalid` on 1,259 of its 2,889
    // particles, so its tools don't.
    if game == GameId::HaloReach
        && let Some(mut sort_layer) = render_method.field_mut("sort layer")
        && sort_layer.as_ref().enum_is("invalid")
    {
        let _ = sort_layer.set_option("normal");
    }
}

/// Write `value` to `name` when the struct has that field. A field this
/// game's struct lacks is skipped, as the tools' procs only write their own.
fn set_field(element: &mut TagStructMut<'_>, name: &str, value: TagFieldData) {
    if let Some(mut field) = element.field_mut(name) {
        let _ = field.set(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::bundled::locate_definitions_root;
    use crate::core::test_kits::{kit_tags, kit_var};

    const RMDF: u32 = u32::from_be_bytes(*b"rmdf");

    /// The render-method groups each game's tool has a new proc for, by the
    /// definition they name, from the tools' procs.
    fn render_method_groups(game: GameId) -> &'static [&'static str] {
        match game {
            GameId::Halo3 => &[
                "shader",
                "custom",
                "halogram",
                "foliage",
                "skin",
                "cortana",
                "terrain",
                "particle",
                "contrail",
                "light_volume",
                "beam",
                "decal",
                "water",
            ],
            GameId::Halo3Odst => &[
                "shader",
                "black",
                "custom",
                "halogram",
                "foliage",
                "skin",
                "cortana",
                "terrain",
                "particle",
                "contrail",
                "light_volume",
                "beam",
                "decal",
                "water",
                "screen",
            ],
            GameId::HaloReach => &[
                "shader",
                "custom",
                "halogram",
                "fur",
                "fur_stencil",
                "foliage",
                "glass",
                "skin",
                "cortana",
                "terrain",
                "mux_material",
                "mux",
                "particle",
                "contrail",
                "light_volume",
                "beam",
                "decal",
                "water",
                "screen",
            ],
            GameId::Halo4 | GameId::Halo2Amp => &[
                "shader",
                "custom",
                "halogram",
                "fur",
                "fur_stencil",
                "foliage",
                "glass",
                "skin",
                "cortana",
                "terrain",
                "mux_material",
                "mux",
                "particle",
                "light_volume",
                "decal",
                "waterfall",
                "water",
                "screen",
            ],
            _ => &[],
        }
    }

    const GAMES: [GameId; 5] = [
        GameId::Halo3,
        GameId::Halo3Odst,
        GameId::HaloReach,
        GameId::Halo4,
        GameId::Halo2Amp,
    ];

    /// The group a render method definition's shader tags are, by its file.
    fn group_of(definition: &str) -> String {
        if definition == "shader" {
            "shader".to_owned()
        } else {
            format!("shader_{definition}")
        }
    }

    /// `TagFile::new` for `game`'s `group`, before and after the defaults.
    fn created(game: GameId, group: &str) -> (TagFile, TagFile) {
        let schema = locate_definitions_root()
            .join(game.as_str())
            .join(format!("{group}.json"));
        let bare =
            TagFile::new(&schema).unwrap_or_else(|error| panic!("{}: {error}", schema.display()));
        let mut tag = bare.clone();
        apply_new_tag_defaults(&mut tag, game);
        (bare, tag)
    }

    fn bytes(tag: &TagFile) -> Vec<u8> {
        tag.write_to_bytes().expect("write the tag")
    }

    /// Every render-method group gets the definition its tool names, and
    /// Reach, Halo 4 and H2AMP the version their tools write. Control: the
    /// same tag straight from `TagFile::new` names none.
    #[test]
    fn a_new_shader_names_its_tools_render_method_definition() {
        for game in GAMES {
            for definition in render_method_groups(game) {
                let group = group_of(definition);
                let (bare, tag) = created(game, &group);
                let render_method = |tag: &TagFile| {
                    let root = tag.root();
                    let render_method = root.descend("render_method").expect("render_method");
                    (
                        render_method.read_tag_ref_with_group("definition"),
                        render_method.read_int_any("version"),
                    )
                };
                let (bare_definition, bare_version) = render_method(&bare);
                assert_eq!(bare_definition, None, "{game:?} {group}");
                let (definition_ref, version) = render_method(&tag);
                assert_eq!(
                    definition_ref,
                    Some((RMDF, format!("shaders\\{definition}"))),
                    "{game:?} {group}"
                );
                let expected_version = match (game, *definition) {
                    (GameId::Halo3, _) => None,
                    (GameId::Halo3Odst, _) => Some(0),
                    (_, "terrain" | "mux") => Some(1),
                    (
                        _,
                        "shader" | "custom" | "halogram" | "fur" | "fur_stencil" | "foliage"
                        | "glass" | "skin" | "cortana" | "mux_material",
                    ) => Some(8),
                    _ => Some(0),
                };
                assert_eq!(
                    bare_version,
                    expected_version.map(|_| 0),
                    "{game:?} {group}"
                );
                assert_eq!(version, expected_version, "{game:?} {group}");
            }
        }
    }

    /// Foundation's postprocess turns a Reach shader's `invalid` sort layer
    /// into `normal`. Control: Halo 4's tools keep `invalid`, and so does a
    /// Halo 3 shader.
    #[test]
    fn only_a_new_reach_shader_sorts_as_normal() {
        for (game, layer) in [
            (GameId::HaloReach, "normal"),
            (GameId::Halo4, "invalid"),
            (GameId::Halo3, "invalid"),
        ] {
            let (bare, tag) = created(game, "shader");
            let sort_layer = |tag: &TagFile| {
                tag.root()
                    .descend("render_method")
                    .unwrap()
                    .read_enum_name("sort layer")
            };
            assert_eq!(sort_layer(&bare).as_deref(), Some("invalid"), "{game:?}");
            assert_eq!(sort_layer(&tag).as_deref(), Some(layer), "{game:?}");
        }
    }

    /// A new `particle`'s inline shader gets the particle proc's defaults:
    /// the definition, and in Reach, Halo 4 and H2AMP the tints and weights. Control: Halo 3's and ODST's particle
    /// struct has no tints, and their version stays as it was.
    #[test]
    fn a_new_particle_carries_the_particle_shader_defaults() {
        for game in GAMES {
            let (bare, tag) = created(game, "particle");
            let root = tag.root();
            let shader = root
                .descend("actual shader?")
                .expect("particle has its shader inline");
            assert_eq!(
                shader.read_tag_ref_with_group("definition"),
                Some((RMDF, "shaders\\particle".to_owned())),
                "{game:?}"
            );
            let reals =
                ["contrast", "blur weight", "intensity scale"].map(|name| shader.read_real(name));
            if writes_versions(game) {
                assert_eq!(reals, [Some(0.5), Some(2.0), Some(1.0)], "{game:?}");
                for tint in ["bright tint", "ambient tint"] {
                    let color = shader.read_rgb(tint);
                    assert_eq!(
                        (color.red, color.green, color.blue),
                        (1.0, 1.0, 1.0),
                        "{game:?} {tint}"
                    );
                }
            } else {
                assert_eq!(reals, [None, None, None], "{game:?}");
                let bare_root = bare.root();
                let bare_shader = bare_root.descend("actual shader?").unwrap();
                assert_eq!(
                    shader.read_int_any("version"),
                    bare_shader.read_int_any("version"),
                    "{game:?}"
                );
            }
        }
    }

    /// Nothing else changes: every other group of every game, Halo 4's
    /// `material` (whose struct has no new proc) included, writes the same
    /// bytes as `TagFile::new` gave it, and so does every group of Campaign
    /// Evolved, which has no procs. Control: the render-method groups do
    /// change. (Halo CE and Halo 2 tags are made by `TagFile::new_classic`.)
    #[test]
    fn every_other_group_is_left_as_created() {
        for game in GameId::ALL.into_iter().filter(|game| !game.is_classic()) {
            let folder = locate_definitions_root().join(game.as_str());
            let mut built = 0;
            let mut changed = Vec::new();
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                let Some(group) = path.file_stem().and_then(|stem| stem.to_str()) else {
                    continue;
                };
                if path.extension().is_none_or(|extension| extension != "json")
                    || group.starts_with('_')
                {
                    continue;
                }
                let Ok(bare) = TagFile::new(&path) else {
                    continue;
                };
                let mut tag = bare.clone();
                apply_new_tag_defaults(&mut tag, game);
                built += 1;
                if bytes(&bare) != bytes(&tag) {
                    changed.push(group.to_owned());
                }
            }
            assert!(built > 50, "{game:?}: only {built} groups built");
            changed.sort();
            let mut expected: Vec<String> = render_method_groups(game)
                .iter()
                .map(|name| group_of(name))
                .collect();
            if writes_render_method_defaults(game) {
                expected.push("particle".to_owned());
            }
            expected.sort();
            assert_eq!(changed, expected, "{game:?}");
        }
        let (_, material) = created(GameId::Halo4, "material");
        assert_eq!(
            material.root().read_tag_ref_with_group("material shader"),
            None
        );
    }

    /// Every default a kit's tool names is a definition the kit ships, but
    /// Halo 4's: its kit has only `shaders\particle`, and the tool names the
    /// rest anyway.
    #[test]
    fn the_kits_ship_the_definitions_their_new_shaders_name() {
        for game in [
            GameId::Halo3,
            GameId::Halo3Odst,
            GameId::HaloReach,
            GameId::Halo4,
        ] {
            let tags = kit_tags(game);
            let var = kit_var(game).unwrap();
            if !tags.exists() {
                eprintln!("skip {game:?}: set {var}");
                continue;
            }
            let shipped = |name: &str| {
                tags.join("shaders")
                    .join(format!("{name}.render_method_definition"))
                    .exists()
            };
            if game == GameId::Halo4 {
                assert!(shipped("particle"));
                continue;
            }
            for definition in render_method_groups(game) {
                assert!(shipped(definition), "{game:?} {definition}");
            }
        }
    }
}

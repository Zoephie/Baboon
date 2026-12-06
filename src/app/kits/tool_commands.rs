//! Editing-kit command parsing, argument state, and command-line construction.

use super::*;
use super::kit_tool_options::crt_quoted;

/// One command of an embedded `tool_commands/*.json` catalog. A missing
/// description, example or argument list reads as empty; a missing name or
/// category refuses the catalog.
#[derive(Clone, Debug, serde::Deserialize)]
pub(in crate::app) struct ToolCommand {
    pub(in crate::app) name: String,
    pub(in crate::app) category: String,
    #[serde(default)]
    pub(in crate::app) description: String,
    #[serde(default)]
    pub(in crate::app) example: String,
    #[serde(default)]
    pub(in crate::app) args: Vec<ToolCommandArg>,
}

/// An argument of a [`ToolCommand`]: required unless the catalog says not,
/// positional unless it says `keyword`.
#[derive(Clone, Debug, serde::Deserialize)]
pub(in crate::app) struct ToolCommandArg {
    pub(in crate::app) name: String,
    #[serde(rename = "type")]
    pub(in crate::app) kind: ToolCommandArgKind,
    #[serde(default)]
    pub(in crate::app) description: String,
    #[serde(default = "argument_required_by_default")]
    pub(in crate::app) required: bool,
    #[serde(default)]
    pub(in crate::app) values: Vec<String>,
    /// The tool recognises the argument by its value wherever it stands
    /// (a platform name, `dedicated-server`, `-debug`), rather than by its
    /// position, so leaving it out moves nothing after it. The MCC Halo 3
    /// tool scans every argument for these by value (its dispatcher
    /// `sub_1400C3B10`; `shaders` takes `-debug` and `-pdb-path=` by prefix
    /// in `sub_14009DC40`), and each command parses the rest by position.
    #[serde(default)]
    pub(in crate::app) keyword: bool,
    /// Written before the value on the command line (`-pdb-path=`).
    #[serde(default)]
    pub(in crate::app) prefix: String,
}

fn argument_required_by_default() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::app) enum ToolCommandArgKind {
    PathData,
    PathTag,
    PathFile,
    String,
    Enum,
    OptionalString,
}

#[derive(Default)]
pub(in crate::app) struct ToolCommandsUiState {
    pub(in crate::app) catalog_game: Option<GameId>,
    pub(in crate::app) commands: Vec<ToolCommand>,
    pub(in crate::app) error: Option<String>,
    pub(in crate::app) selected: Option<String>,
    pub(in crate::app) values: HashMap<String, String>,
    /// The kit `values` were entered for. The window follows the focused kit,
    /// and two kits of one game share a catalog, so the game alone does not
    /// say when paths picked under one kit's folders stop meaning anything.
    pub(in crate::app) values_kit: Option<KitId>,
    /// The catalog's categories in list order, each with the indices of its
    /// commands in `commands`. Worked out once per catalog, not per frame.
    pub(in crate::app) categories: Vec<(String, Vec<usize>)>,
}

/// `commands` grouped by category: categories in name order with "Advanced /
/// Unknown" last, each holding its commands' indices in catalog order.
pub(in crate::app) fn tool_command_categories(commands: &[ToolCommand]) -> Vec<(String, Vec<usize>)> {
    let mut categories: Vec<(String, Vec<usize>)> = Vec::new();
    let mut by_name: HashMap<&str, usize> = HashMap::new();
    for (index, command) in commands.iter().enumerate() {
        let slot = *by_name.entry(command.category.as_str()).or_insert_with(|| {
            categories.push((command.category.clone(), Vec::new()));
            categories.len() - 1
        });
        categories[slot].1.push(index);
    }
    categories.sort_by(|(a, _), (b, _)| {
        (a.eq_ignore_ascii_case("Advanced / Unknown"), a)
            .cmp(&(b.eq_ignore_ascii_case("Advanced / Unknown"), b))
    });
    categories
}

pub(in crate::app) fn load_tool_commands(game: GameId) -> Result<Vec<ToolCommand>, String> {
    let text = crate::core::tool_commands::get_tool_commands_json(game)
        .ok_or_else(|| format!("No tool command catalog is embedded for {game}"))?;
    parse_tool_commands_json(text).map_err(|error| {
        format!("Could not parse embedded tool command catalog for {game}: {error}")
    })
}

fn parse_tool_commands_json(text: &str) -> Result<Vec<ToolCommand>, String> {
    #[derive(serde::Deserialize)]
    struct Catalog {
        commands: Vec<ToolCommand>,
    }
    serde_json::from_str::<Catalog>(text)
        .map(|catalog| catalog.commands)
        .map_err(|error| error.to_string())
}

pub(in crate::app) fn tool_command_preview(
    command: &ToolCommand,
    values: &HashMap<String, String>,
) -> String {
    let mut parts = vec!["tool".to_owned(), command.name.clone()];
    for arg in &command.args {
        let value = effective_arg_value(arg, values);
        if value.is_empty() {
            continue;
        }
        let value = if arg.prefix.is_empty() || value.starts_with(&arg.prefix) {
            value
        } else {
            format!("{}{value}", arg.prefix)
        };
        // This line is what runs, and the C runtime splits an argument at
        // spaces, so a value holding one (a path outside the kit, a folder
        // name with a space) is quoted to stay one argument.
        if value.chars().any(char::is_whitespace) && !value.starts_with('"') {
            parts.push(crt_quoted(&value));
        } else {
            parts.push(value);
        }
    }
    parts.join(" ")
}

/// An optional argument the tool reads by position, left empty, with one
/// after it filled: `(empty, later)`. Left out, every value after it would
/// move one place left into the wrong argument (`export-windows-font <dir>
/// [font-file] <typeface> <size>` with no font file reads the typeface as
/// the font file), so the command is refused instead. Arguments the tool
/// finds by value ([`ToolCommandArg::keyword`]) can be left out anywhere.
pub(in crate::app) fn tool_command_gap(
    command: &ToolCommand,
    values: &HashMap<String, String>,
) -> Option<(String, String)> {
    let mut empty: Option<&ToolCommandArg> = None;
    for arg in command.args.iter().filter(|arg| !arg.keyword) {
        let filled = !effective_arg_value(arg, values).is_empty();
        match empty {
            Some(gap) if filled => return Some((gap.name.clone(), arg.name.clone())),
            None if !filled && !arg.required => empty = Some(arg),
            _ => {}
        }
    }
    None
}

pub(in crate::app) fn tool_command_missing_required(
    command: &ToolCommand,
    values: &HashMap<String, String>,
) -> Option<String> {
    command
        .args
        .iter()
        .find(|arg| arg.required && effective_arg_value(arg, values).trim().is_empty())
        .map(|arg| arg.name.clone())
}

pub(in crate::app) fn effective_arg_value(
    arg: &ToolCommandArg,
    values: &HashMap<String, String>,
) -> String {
    // Values are keyed by the argument's name.
    let value = values.get(&arg.name).map(String::as_str).unwrap_or("").trim();
    if value.is_empty() {
        return default_arg_value(arg);
    }
    value.to_owned()
}

/// What an argument holds before anything is picked: a required enum starts
/// on its first value, and everything else, an optional enum included, starts
/// empty so it is left off the command. An optional enum used to default to
/// its first value too, which passed flags like `skip-coarse-optimization`
/// that the user never chose.
pub(in crate::app) fn default_arg_value(arg: &ToolCommandArg) -> String {
    if arg.required && arg.kind == ToolCommandArgKind::Enum {
        arg.values.first().cloned().unwrap_or_default()
    } else {
        String::new()
    }
}

pub(in crate::app) fn path_arg_from_picker(
    path: &Path,
    base: Option<&Path>,
    strip_extension: bool,
) -> String {
    let strip = |path: &Path| {
        if strip_extension {
            path.with_extension("")
        } else {
            path.to_path_buf()
        }
    };
    // Beneath the kit folder, the tag or data path the tool expects; anywhere
    // else, the file on disk as it is.
    match base.and_then(|base| path.strip_prefix(base).ok()) {
        Some(rel) => tag_path::relative_tag_path(&strip(rel)),
        None => strip(path).display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str, category: &str) -> ToolCommand {
        ToolCommand {
            name: name.to_owned(),
            category: category.to_owned(),
            description: String::new(),
            example: String::new(),
            args: Vec::new(),
        }
    }

    /// The list's grouping: categories in name order with "Advanced /
    /// Unknown" last, each command under its own category in catalog order.
    #[test]
    fn commands_are_grouped_by_category_with_advanced_last() {
        let commands = [
            named("lightmaps", "Lighting"),
            named("mystery", "Advanced / Unknown"),
            named("bitmaps", "Bitmaps"),
            named("lightmaps-farm", "Lighting"),
            named("bitmap", "Bitmaps"),
        ];
        let categories = tool_command_categories(&commands);
        let names: Vec<(&str, Vec<&str>)> = categories
            .iter()
            .map(|(category, indices)| {
                (category.as_str(), indices.iter().map(|&index| commands[index].name.as_str()).collect())
            })
            .collect();
        assert_eq!(
            names,
            [
                ("Bitmaps", vec!["bitmaps", "bitmap"]),
                ("Lighting", vec!["lightmaps", "lightmaps-farm"]),
                ("Advanced / Unknown", vec!["mystery"]),
            ]
        );
    }

    /// Run is refused in the window for what the terminal would refuse it
    /// for, so a click never closes the window on a run that cannot start.
    #[test]
    fn the_tool_commands_window_refuses_run_for_what_the_terminal_refuses() {
        let app = crate::app::loose_fixture::app();
        assert_eq!(
            terminal_run_refusal(&app.model, false, false),
            Some("Run requires a loaded editing-kit folder")
        );
        assert_eq!(
            terminal_run_refusal(&app.model, true, true),
            Some("A command is already running")
        );
        assert_eq!(terminal_run_refusal(&app.model, false, true), None);
    }

    /// Values entered for one kit are not carried to another of the same game.
    #[test]
    fn values_entered_for_one_kit_are_dropped_for_another() {
        let mut state = ToolCommandsUiState::default();
        state.follow_kit(KitId(0));
        state.values.insert("source".to_owned(), "D:/H3EK/data/a".to_owned());
        state.follow_kit(KitId(0));
        assert_eq!(state.values.len(), 1, "kept while the kit stays");
        state.follow_kit(KitId(1));
        assert!(state.values.is_empty());
    }

    fn arg(name: &str, kind: ToolCommandArgKind, required: bool, values: &[&str]) -> ToolCommandArg {
        ToolCommandArg {
            name: name.to_owned(),
            kind,
            description: String::new(),
            required,
            values: values.iter().map(|value| (*value).to_owned()).collect(),
            keyword: false,
            prefix: String::new(),
        }
    }

    /// An optional argument read by position and left empty, with a later
    /// one filled, refuses the command rather than shifting the later one
    /// into its place; one the tool finds by value is simply left out, with
    /// its prefix written when it is given.
    #[test]
    fn an_empty_positional_optional_before_a_filled_argument_is_refused() {
        let font = ToolCommand {
            name: "export-windows-font".to_owned(),
            category: String::new(),
            description: String::new(),
            example: String::new(),
            args: vec![
                arg("output-directory", ToolCommandArgKind::String, true, &[]),
                arg("font-file", ToolCommandArgKind::OptionalString, false, &[]),
                arg("typeface-name", ToolCommandArgKind::String, true, &[]),
            ],
        };
        let mut values = HashMap::new();
        values.insert("output-directory".to_owned(), "out".to_owned());
        assert_eq!(tool_command_gap(&font, &values), None, "nothing filled after it");
        values.insert("typeface-name".to_owned(), "Arial".to_owned());
        assert_eq!(
            tool_command_gap(&font, &values),
            Some(("font-file".to_owned(), "typeface-name".to_owned()))
        );
        values.insert("font-file".to_owned(), "a.ttf".to_owned());
        assert_eq!(tool_command_gap(&font, &values), None);

        let keyword = |name: &str, kind, prefix: &str| ToolCommandArg {
            keyword: true,
            prefix: prefix.to_owned(),
            ..arg(name, kind, false, &["-debug"])
        };
        let shaders = ToolCommand {
            name: "shaders".to_owned(),
            category: String::new(),
            description: String::new(),
            example: String::new(),
            args: vec![
                keyword("debug", ToolCommandArgKind::Enum, ""),
                keyword("pdb-path", ToolCommandArgKind::String, "-pdb-path="),
                ToolCommandArg { keyword: true, ..arg("platform", ToolCommandArgKind::String, true, &[]) },
            ],
        };
        let mut values = HashMap::new();
        values.insert("platform".to_owned(), "pc".to_owned());
        assert_eq!(tool_command_gap(&shaders, &values), None);
        assert_eq!(tool_command_preview(&shaders, &values), "tool shaders pc");
        values.insert("pdb-path".to_owned(), "symbols".to_owned());
        assert_eq!(tool_command_preview(&shaders, &values), "tool shaders -pdb-path=symbols pc");
    }

    /// The shipped Halo 3 catalog marks `shaders`' flags as found by value
    /// and writes `-pdb-path=` before its path.
    #[test]
    fn the_h3_catalog_marks_the_shaders_flags_as_keywords() {
        let commands = load_tool_commands(GameId::Halo3).unwrap();
        let shaders = commands.iter().find(|command| command.name == "shaders").unwrap();
        assert!(shaders.args.iter().all(|arg| arg.keyword), "{:?}", shaders.args);
        let pdb = shaders.args.iter().find(|arg| arg.name == "pdb-path").unwrap();
        assert_eq!(pdb.prefix, "-pdb-path=");
        let font = commands.iter().find(|command| command.name == "export-windows-font").unwrap();
        assert!(font.args.iter().all(|arg| !arg.keyword), "positional throughout");
    }

    #[test]
    fn an_optional_enum_left_empty_is_left_off_the_command() {
        let command = ToolCommand {
            name: "bulk-import-model-folder".to_owned(),
            category: "Models".to_owned(),
            description: String::new(),
            example: String::new(),
            args: vec![
                arg("source-directory", ToolCommandArgKind::PathData, true, &[]),
                arg("skip-coarse-optimization|-s", ToolCommandArgKind::Enum, false, &["skip-coarse-optimization"]),
                arg("platform", ToolCommandArgKind::Enum, true, &["pc"]),
            ],
        };
        let mut values = HashMap::new();
        values.insert("source-directory".to_owned(), "objects\\a".to_owned());
        assert_eq!(
            tool_command_preview(&command, &values),
            "tool bulk-import-model-folder objects\\a pc"
        );
        values.insert(
            "skip-coarse-optimization|-s".to_owned(),
            "skip-coarse-optimization".to_owned(),
        );
        assert_eq!(
            tool_command_preview(&command, &values),
            "tool bulk-import-model-folder objects\\a skip-coarse-optimization pc"
        );
    }

    #[test]
    fn a_value_with_a_space_is_quoted_to_stay_one_argument() {
        let command = ToolCommand {
            name: "bitmaps".to_owned(),
            category: "Bitmaps".to_owned(),
            description: String::new(),
            example: String::new(),
            args: vec![arg("source-directory", ToolCommandArgKind::PathData, true, &[])],
        };
        let mut values = HashMap::new();
        values.insert("source-directory".to_owned(), "levels\\my map\\".to_owned());
        // The trailing backslash is doubled so it does not escape the quote.
        assert_eq!(
            tool_command_preview(&command, &values),
            "tool bitmaps \"levels\\my map\\\\\""
        );
    }

    #[test]
    fn tool_command_preview_leaves_path_arguments_unquoted() {
        let command = ToolCommand {
            name: "bitmaps".to_owned(),
            category: "Bitmaps".to_owned(),
            description: String::new(),
            example: String::new(),
            args: vec![ToolCommandArg {
                name: "source-directory".to_owned(),
                kind: ToolCommandArgKind::PathData,
                description: String::new(),
                required: true,
                values: Vec::new(),
                keyword: false,
                prefix: String::new(),
            }],
        };
        let mut values = HashMap::new();
        values.insert(
            "source-directory".to_owned(),
            "levels\\multi\\chill\\bitmaps".to_owned(),
        );

        assert_eq!(
            tool_command_preview(&command, &values),
            "tool bitmaps levels\\multi\\chill\\bitmaps"
        );
    }

    #[test]
    fn parses_generated_tool_command_json_shape() {
        let commands = parse_tool_commands_json(
            r#"{"commands":[{"name":"build-cache-file","category":"Cache Files","description":"Builds a map.","example":"tool build-cache-file test pc","args":[{"name":"platform","type":"enum","description":"The platform.","required":false,"values":["pc"]}]}]}"#,
        )
        .unwrap();

        assert_eq!(commands[0].name, "build-cache-file");
        assert_eq!(commands[0].args[0].kind, ToolCommandArgKind::Enum);
    }

    /// What the catalog leaves out reads as the hand parser read it:
    /// required, positional, no prefix, no values, no description; an
    /// unknown argument type or a command with no name refuses the catalog.
    #[test]
    fn a_catalog_entry_leaving_fields_out_takes_their_defaults() {
        let commands = parse_tool_commands_json(
            r#"{"commands":[{"name":"lightmaps","category":"Lighting","args":[{"name":"scenario","type":"path_tag"},{"name":"quality","type":"optional_string","extra":1}]}]}"#,
        )
        .unwrap();
        let command = &commands[0];
        assert!(command.description.is_empty() && command.example.is_empty());
        let scenario = &command.args[0];
        assert_eq!(scenario.kind, ToolCommandArgKind::PathTag);
        assert!(scenario.required && !scenario.keyword);
        assert!(scenario.prefix.is_empty() && scenario.values.is_empty() && scenario.description.is_empty());
        assert_eq!(command.args[1].kind, ToolCommandArgKind::OptionalString);
        assert!(parse_tool_commands_json(r#"{"commands":[{"name":"x","category":"y","args":[{"name":"a","type":"path"}]}]}"#).is_err());
        assert!(parse_tool_commands_json(r#"{"commands":[{"category":"y"}]}"#).is_err());
        assert!(parse_tool_commands_json(r#"{}"#).is_err());
    }

    /// Every embedded catalog parses.
    #[test]
    fn every_embedded_catalog_parses() {
        for game in [GameId::HaloCe, GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4] {
            load_tool_commands(game).unwrap_or_else(|error| panic!("{game}: {error}"));
        }
    }

    #[test]
    fn loads_generated_h3_tool_commands() {
        let commands = load_tool_commands(GameId::Halo3).unwrap();
        let bitmaps = commands
            .iter()
            .find(|command| command.name == "bitmaps")
            .unwrap();

        assert_eq!(bitmaps.category, "Bitmaps");
        assert_eq!(bitmaps.args[0].kind, ToolCommandArgKind::PathData);
    }

    #[test]
    fn h3odst_reuses_h3_tool_commands() {
        let h3 = crate::core::tool_commands::get_tool_commands_json(GameId::Halo3).unwrap();
        let odst = crate::core::tool_commands::get_tool_commands_json(GameId::Halo3Odst).unwrap();

        assert_eq!(h3, odst);
    }

    #[test]
    fn halo4_has_empty_embedded_catalog() {
        let commands = load_tool_commands(GameId::Halo4).unwrap();

        assert!(commands.is_empty());
    }
}

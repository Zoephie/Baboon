#[path = "../../core/artifacts.rs"]
#[allow(dead_code, reason = "each tool writes one artifact and uses only its constants")]
mod artifacts;
#[path = "../common/sqlite_artifact.rs"]
mod sqlite_artifact;
mod tag_compat_build;

use std::path::PathBuf;

/// What `--suggest-drops` asked for.
enum SuggestDrops {
    /// Every group's drops.
    All,
    /// One group's.
    Group(String),
}

impl SuggestDrops {
    fn group(&self) -> Option<&str> {
        match self {
            Self::All => None,
            Self::Group(group) => Some(group),
        }
    }
}

fn main() {
    let (mut definitions, mut output, mut csv) = tag_compat_build::default_paths();
    let mut mappings: Option<PathBuf> = None;
    let mut pairs: Vec<(String, String)> = tag_compat_build::DEFAULT_PAIRS
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
    let mut suggest: Option<SuggestDrops> = None;

    // Hand-rolled rather than clap: this is a build helper with six flags and
    // no dependency budget worth spending on it.
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < argv.len() {
        let flag = argv[index].clone();
        index += 1;
        let mut value = || {
            let Some(value) = argv.get(index).cloned().filter(|v| !v.starts_with("--")) else {
                eprintln!("{flag} needs a value");
                std::process::exit(2);
            };
            index += 1;
            value
        };
        match flag.as_str() {
            "--definitions" => definitions = PathBuf::from(value()),
            "--mappings" => mappings = Some(PathBuf::from(value())),
            "--out" => output = PathBuf::from(value()),
            "--csv" => csv = PathBuf::from(value()),
            "--pairs" => {
                // A malformed item is an error, not silently one pair fewer.
                let mut parsed = Vec::new();
                for item in value().split(',') {
                    match item.split_once(':') {
                        Some((a, b)) if !a.trim().is_empty() && !b.trim().is_empty() => {
                            parsed.push((a.trim().to_owned(), b.trim().to_owned()));
                        }
                        _ => {
                            eprintln!("--pairs item {item:?} is not source:target");
                            std::process::exit(2);
                        }
                    }
                }
                pairs = parsed;
            }
            // The group name is optional, so a reviewer working one group at a
            // time is not handed the whole corpus.
            "--suggest-drops" => {
                let group = argv.get(index).cloned().filter(|v| !v.starts_with("--"));
                if group.is_some() {
                    index += 1;
                }
                suggest = Some(group.map_or(SuggestDrops::All, SuggestDrops::Group));
            }
            "--help" | "-h" => {
                eprintln!(
                    "usage: build_tag_compat [--definitions DIR] [--mappings FILE] \
                     [--out SQLITE] [--csv FILE] [--pairs a:b,c:d] [--suggest-drops [GROUP]]"
                );
                return;
            }
            other => {
                eprintln!("unknown flag {other}");
                std::process::exit(2);
            }
        }
    }

    if pairs.is_empty() {
        eprintln!("no profile pairs to compare");
        std::process::exit(2);
    }

    // Suggestions only read the analysis: a draft catalog passed with
    // `--mappings` must not overwrite the committed database.
    if let Some(suggest) = suggest {
        match tag_compat_build::analyze(&definitions, mappings.as_deref(), &pairs) {
            Ok(reports) => match tag_compat_build::suggest_drops(&reports, suggest.group()) {
                Ok(suggestion) => print!("{suggestion}"),
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            },
            Err(error) => {
                eprintln!("tag compatibility analysis failed: {error}");
                std::process::exit(1);
            }
        }
        return;
    }

    let reports = match tag_compat_build::build_database(&definitions, mappings.as_deref(), &pairs, &output) {
        Ok(reports) => reports,
        Err(error) => {
            eprintln!("tag compatibility build failed: {error}");
            std::process::exit(1);
        }
    };

    if let Err(error) = tag_compat_build::write_csv(&reports, &csv) {
        eprintln!("csv export failed: {error}");
        std::process::exit(1);
    }
    println!("wrote {} and {}", output.display(), csv.display());
}

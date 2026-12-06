#[path = "../../core/artifacts.rs"]
#[allow(dead_code, reason = "each tool writes one artifact and uses only its constants")]
mod artifacts;
#[path = "../common/sqlite_artifact.rs"]
mod sqlite_artifact;
mod script_docs_import;

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let source = args.next().map(PathBuf::from).unwrap_or_else(|| {
        eprintln!("usage: build_script_docs <script_test directory> [output sqlite3]");
        std::process::exit(2);
    });
    let output = args
        .next()
        .map(PathBuf::from)
        // Beside the manifest, wherever the tool is run from.
        .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/script_docs.sqlite3")));
    if let Err(error) = script_docs_import::build_database(&source, &output) {
        eprintln!("script documentation import failed: {error}");
        std::process::exit(1);
    }
    println!("wrote {}", output.display());
}

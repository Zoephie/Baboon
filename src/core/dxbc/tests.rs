//! The translator against the real blobs.
//!
//! The blobs are Bungie's compiled code and are never checked in. They come
//! from the study's local folder (todo/scenario-preview/h2/dxbc, one file per
//! copy, named by address) when it is there, else from the Halo 2 kit's
//! `halo2_tag_test.exe` (the kit root is the parent of `BLAM_TEST_H2EK`).
//! With neither, the corpus tests print a skip.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::bytecode::Stage;
use super::container::{self, Checksum};
use super::interp::{self, Filter, Run};
use super::manifest::{self, Entry, Match, Role};
use super::scan::{self, KIT_EXECUTABLES, Library};
use super::wgsl::Bindings;
use super::{Shader, formulas};
use crate::core::test_kits;

fn study_dir(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("todo/scenario-preview").join(relative)
}

/// The kit root when `BLAM_TEST_H2EK` names a kit whose executables are
/// there.
fn kit_root() -> Option<PathBuf> {
    let root = test_kits::h2ek_tags().parent()?.to_path_buf();
    root.join(KIT_EXECUTABLES[0]).is_file().then_some(root)
}

/// The study folder's files: (address from the name, bytes), by name.
fn folder_blobs() -> Option<Vec<(u32, Vec<u8>)>> {
    let dir = study_dir("h2/dxbc");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "dxbc"))
        .collect();
    paths.sort();
    let blobs = paths
        .iter()
        .map(|path| {
            let stem = path.file_stem().unwrap().to_string_lossy();
            (u32::from_str_radix(&stem, 16).expect("blob files are named by address"), std::fs::read(path).unwrap())
        })
        .collect();
    Some(blobs)
}

/// The 51 unique blobs with their manifest entries, or `None` (printed)
/// when neither source is here.
pub(super) fn corpus() -> Option<Vec<(&'static Entry, Vec<u8>)>> {
    let mut unique: BTreeMap<Checksum, Vec<u8>> = BTreeMap::new();
    if let Some(blobs) = folder_blobs() {
        for (_, bytes) in blobs {
            unique.entry(container::stored_checksum(&bytes).unwrap()).or_insert(bytes);
        }
        eprintln!("corpus: {} unique blobs from the study folder", unique.len());
    } else if let Some(root) = kit_root() {
        let library = Library::from_kit(&root);
        for role in Role::ALL {
            if let Some(found) = library.get(role) {
                unique.insert(container::stored_checksum(&found.bytes).unwrap(), found.bytes.clone());
            }
        }
        eprintln!("corpus: {} unique blobs from {}", unique.len(), root.display());
    } else {
        test_kits::skip_missing("BLAM_TEST_H2EK", &test_kits::h2ek_tags());
        eprintln!("skip: no Halo 2 blobs (no study folder, no kit)");
        return None;
    }
    let corpus = unique
        .into_iter()
        .map(|(checksum, bytes)| {
            let entry = manifest::by_checksum(&checksum)
                .unwrap_or_else(|| panic!("{} is not in the manifest", container::checksum_hex(&checksum)));
            (entry, bytes)
        })
        .collect::<Vec<_>>();
    assert_eq!(corpus.len(), 51, "the corpus is the manifest's 51");
    Some(corpus)
}

pub(super) fn blob_for(corpus: &[(&'static Entry, Vec<u8>)], role: Role) -> Vec<u8> {
    corpus.iter().find(|(entry, _)| entry.role == role).map(|(_, bytes)| bytes.clone()).expect("role in the corpus")
}

#[test]
fn every_copy_in_the_study_folder_verifies_and_the_first_copy_is_where_the_manifest_says() {
    let Some(blobs) = folder_blobs() else {
        eprintln!("skip: no study folder (todo/scenario-preview/h2/dxbc)");
        return;
    };
    eprintln!("study folder: {} copies", blobs.len());
    assert_eq!(blobs.len(), 113);
    let mut first: BTreeMap<Checksum, u32> = BTreeMap::new();
    for (address, bytes) in &blobs {
        assert!(container::verifies(bytes), "{address:x} does not verify");
        let checksum = container::stored_checksum(bytes).unwrap();
        let lowest = first.entry(checksum).or_insert(*address);
        *lowest = (*lowest).min(*address);
    }
    assert_eq!(first.len(), 51);
    for (checksum, address) in &first {
        let entry = manifest::by_checksum(checksum).expect("every unique blob is in the manifest");
        assert_eq!(entry.address, *address, "{}", entry.role.name());
    }
    // Must disagree: one byte changed and the container no longer verifies.
    let mut damaged = blobs[0].1.clone();
    damaged[100] ^= 0x10;
    assert!(!container::verifies(&damaged));
    assert!(Shader::parse(&damaged).is_err());
}

#[test]
fn the_kit_executables_carry_the_51_by_checksum_and_a_damaged_copy_is_not_found() {
    let Some(root) = kit_root() else {
        test_kits::skip_missing("BLAM_TEST_H2EK", &test_kits::h2ek_tags());
        return;
    };
    for name in KIT_EXECUTABLES {
        let path = root.join(name);
        if !path.is_file() {
            eprintln!("{name}: not in this kit");
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let found = scan::find_containers(&bytes);
        let library = Library::from_executable(&path, &bytes);
        eprintln!(
            "{name}: {} containers ({} rejected magics), {} roles",
            found.containers.len(),
            found.rejected,
            library.len()
        );
        assert!(library.unrecognised.is_empty(), "{name}: {:?}", library.report());
        assert!(Role::ALL.iter().all(|&role| library.get(role).is_none_or(|f| f.matched == Match::Exact(role))));
        if name == "tool_fast.exe" {
            assert_eq!((found.containers.len(), library.len()), (50, 46));
            let decals = [Role::DecalAdd, Role::DecalError, Role::DecalLitAlphaBlend, Role::DecalMax, Role::DecalMultiply];
            assert_eq!(library.missing(), decals);
        } else {
            assert_eq!((found.containers.len(), library.len()), (113, 51), "{name}");
        }
    }
    let library = Library::from_kit(&root);
    assert_eq!(library.len(), 51);
    // All 51 were in the first executable, so no other was read.
    assert_eq!(library.sources, [root.join(KIT_EXECUTABLES[0])]);
    assert!(library.report().is_empty(), "{:?}", library.report());
    assert!(std::sync::Arc::ptr_eq(&scan::cached(&root), &scan::cached(&root)));

    // Must disagree: the first container's last byte changed.
    let mut bytes = std::fs::read(root.join(KIT_EXECUTABLES[0])).unwrap();
    let (offset, len) = scan::find_containers(&bytes).containers[0];
    bytes[offset + len - 1] ^= 1;
    assert_eq!(scan::find_containers(&bytes).containers.len(), 112);
}

#[test]
fn a_kit_missing_roles_in_one_executable_fills_them_from_the_next() {
    let Some(corpus) = corpus() else { return };
    let dir = test_kits::unique_temp_path("h2-dxbc-kit");
    std::fs::create_dir_all(&dir).unwrap();
    let is_decal = |role: Role| role.table().0 == manifest::Table::Decals;
    // sapien.exe (read second) holds only the decals; tool_fast.exe (read
    // last) everything else, as the real tool_fast lacks the decals.
    let mut decals = b"padding".to_vec();
    let mut rest = b"padding".to_vec();
    for (entry, bytes) in &corpus {
        let file = if is_decal(entry.role) { &mut decals } else { &mut rest };
        file.extend_from_slice(bytes);
    }
    std::fs::write(dir.join("sapien.exe"), &decals).unwrap();
    std::fs::write(dir.join("tool_fast.exe"), &rest).unwrap();
    let library = Library::from_kit(&dir);
    assert_eq!(library.len(), 51);
    assert_eq!(library.sources, [dir.join("sapien.exe"), dir.join("tool_fast.exe")]);
    assert_eq!(library.get(Role::DecalMax).unwrap().source, dir.join("sapien.exe"));
    assert_eq!(library.get(Role::ScreenGamma).unwrap().source, dir.join("tool_fast.exe"));

    // The cache sees a changed file.
    let first = scan::cached(&dir);
    assert!(std::sync::Arc::ptr_eq(&first, &scan::cached(&dir)));
    std::fs::write(dir.join("sapien.exe"), b"no shaders here at all").unwrap();
    let changed = scan::cached(&dir);
    assert!(!std::sync::Arc::ptr_eq(&first, &changed));
    assert_eq!(changed.len(), 46);
    assert!(changed.report().iter().any(|line| line.contains("decal.multiply") && line.contains("stand-in")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The blob with one byte of its `STAT` chunk changed and the checksum
/// rewritten: the code and reflection are the same, the checksum is not.
fn restamped(bytes: &[u8]) -> Vec<u8> {
    let parsed = container::Container::parse(bytes).unwrap();
    let stat = parsed.chunk(*b"STAT").expect("every blob has STAT");
    let at = stat.as_ptr() as usize - bytes.as_ptr() as usize;
    let mut changed = bytes.to_vec();
    changed[at] ^= 0x01;
    container::reseal(&mut changed);
    changed
}

#[test]
fn an_unknown_checksum_falls_back_to_structure_then_to_the_stand_in() {
    let Some(corpus) = corpus() else { return };
    let gamma = blob_for(&corpus, Role::ScreenGamma);
    let decal = blob_for(&corpus, Role::DecalAdd);
    let (new_gamma, new_decal) = (restamped(&gamma), restamped(&decal));
    assert_eq!(manifest::identify(&Shader::parse(&gamma).unwrap()), Match::Exact(Role::ScreenGamma));
    assert_eq!(manifest::identify(&Shader::parse(&new_gamma).unwrap()), Match::Structural(Role::ScreenGamma));
    // A decal has no constants to recognise it by.
    assert_eq!(manifest::identify(&Shader::parse(&new_decal).unwrap()), Match::Unknown);

    let mut exe = new_gamma.clone();
    exe.extend_from_slice(&new_decal);
    let library = Library::from_executable(Path::new("new_build.exe"), &exe);
    assert_eq!(library.get(Role::ScreenGamma).unwrap().matched, Match::Structural(Role::ScreenGamma));
    assert!(library.get(Role::DecalAdd).is_none());
    let report = library.report();
    assert!(report.iter().any(|line| line.contains("screen.gamma") && line.contains("matched by its constants")));
    assert!(report.iter().any(|line| line.contains("decal.add") && line.contains("stand-in")));
    assert!(library.translate(Role::ScreenGamma, &Bindings::default()).is_ok());

    // Beside the real one, the restamped blob is not used.
    let mut both = gamma;
    both.extend_from_slice(&new_gamma);
    let library = Library::from_executable(Path::new("both.exe"), &both);
    assert_eq!(library.get(Role::ScreenGamma).unwrap().matched, Match::Exact(Role::ScreenGamma));
    assert!(library.unrecognised.iter().any(|u| u.reason.contains("found exactly")));
}

#[test]
fn every_blob_decodes_with_the_opcodes_the_study_counted() {
    let Some(corpus) = corpus() else { return };
    let mut blobs_using: BTreeMap<String, usize> = BTreeMap::new();
    let mut opcodes = BTreeSet::new();
    for (entry, bytes) in &corpus {
        let shader = Shader::parse(bytes).unwrap_or_else(|error| panic!("{}: {error}", entry.role.name()));
        assert_eq!(shader.program.stage, entry.stage, "{}", entry.role.name());
        assert_eq!((shader.program.major, shader.program.minor), (5, 0));
        let names: BTreeSet<String> = shader.program.ops().map(|op| op.mnemonic()).collect();
        for name in names {
            *blobs_using.entry(name).or_default() += 1;
        }
        opcodes.extend(shader.program.ops().map(|op| op.opcode));
    }
    // From the study's listings (h2-dxbc/proof/listings): blobs using each.
    let expected: BTreeMap<String, usize> = [
        ("add", 22),
        ("add_sat", 2),
        ("breakc_nz", 2),
        ("div", 2),
        ("dp2", 2),
        ("dp3", 4),
        ("dp3_sat", 5),
        ("dp4", 3),
        ("else", 1),
        ("endif", 1),
        ("endloop", 2),
        ("exp", 1),
        ("frc", 1),
        ("iadd", 2),
        ("if_nz", 1),
        ("ige", 2),
        ("log", 1),
        ("loop", 2),
        ("lt", 2),
        ("mad", 20),
        ("mad_sat", 2),
        ("max", 7),
        ("mov", 34),
        ("movc", 1),
        ("mul", 40),
        ("mul_sat", 2),
        ("ret", 51),
        ("round_ni", 1),
        ("sample", 41),
    ]
    .into_iter()
    .map(|(name, count)| (name.to_owned(), count))
    .collect();
    assert_eq!(blobs_using, expected);
    // All 25 accepted opcodes are used, so none is accepted untested.
    assert_eq!(opcodes.len(), 25);
}

/// The instruction names of a study listing (`sm4dis.py`'s), declarations
/// skipped.
fn listing_mnemonics(text: &str) -> Vec<String> {
    let body = text.split_once("\nSHDR").map_or("", |(_, body)| body);
    body.lines()
        .skip(1)
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("dcl_"))
        .map(|line| line.split_whitespace().next().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn decoded_programs_match_the_study_s_listings() {
    let dir = study_dir("h2-dxbc/proof/listings");
    let Some(corpus) = corpus().filter(|_| dir.is_dir()) else {
        eprintln!("skip: no study listings ({})", dir.display());
        return;
    };
    let listing = |entry: &Entry| {
        listing_mnemonics(&std::fs::read_to_string(dir.join(format!("{:x}.dis", entry.address))).unwrap())
    };
    for (entry, bytes) in &corpus {
        let ours: Vec<String> = Shader::parse(bytes).unwrap().program.ops().map(|op| op.mnemonic()).collect();
        assert!(!ours.is_empty());
        assert_eq!(ours, listing(entry), "{}", entry.role.name());
    }
    eprintln!("{} programs match the study's independent decoder", corpus.len());
    // Must disagree: another blob's listing.
    let threshold = Shader::parse(&blob_for(&corpus, Role::BloomThreshold)).unwrap();
    let ours: Vec<String> = threshold.program.ops().map(|op| op.mnemonic()).collect();
    assert_ne!(ours, listing(manifest::entry_for(Role::BloomBlur4)));
}

#[test]
fn reflection_reads_the_names_constants_bind_by() {
    let Some(corpus) = corpus() else { return };
    for (entry, bytes) in &corpus {
        let shader = Shader::parse(bytes).unwrap();
        assert_eq!(shader.reflection.constants_signature(), entry.constants, "{}", entry.role.name());
        let stage = if entry.stage == Stage::Pixel { "ps_5_0" } else { "vs_5_0" };
        assert_eq!(shader.reflection.target, stage);
    }
    let shader = |role| Shader::parse(&blob_for(&corpus, role)).unwrap();
    let gamma = shader(Role::ScreenGamma);
    let globals = gamma.reflection.constant_buffer_at(0).unwrap();
    assert_eq!(globals.name, "$Globals");
    let bright = globals.variable("gamma_bright").unwrap();
    assert_eq!((bright.offset, bright.columns, bright.used), (0, 4, true));
    let packed = globals.pack(16, &[("gamma_bright", &[0.714, 0.1])]).unwrap();
    assert_eq!(f32::from_le_bytes(packed[4..8].try_into().unwrap()), 0.1);

    let blur4 = shader(Role::BloomBlur4);
    let blur16 = shader(Role::BloomBlur16);
    let kernel = |s: &Shader| s.reflection.constant_buffer_at(0).unwrap().variable("filter_kernel").unwrap().elements;
    assert_eq!((kernel(&blur4), kernel(&blur16)), (4, 16));
    let threshold = shader(Role::BloomThreshold);
    assert_eq!(threshold.reflection.constant_buffer_at(0).unwrap().variable("tex_size").unwrap().offset, 16);
    let depth = shader(Role::DefaultDepth);
    assert_eq!(depth.reflection.constant_buffer_at(0).unwrap().variable("zwriteout").unwrap().offset, 256);
    // Must fail: a name this blob does not have.
    assert!(globals.pack(16, &[("filter_kernel", &[1.0])]).is_err());

    let rows = |s: &Shader| s.translate(&Bindings::default()).unwrap().constant_buffers[0].rows;
    assert_eq!((rows(&gamma), rows(&threshold), rows(&depth), rows(&shader(Role::VertexShader0))), (1, 2, 17, 182));
}

/// naga as wgpu 30 reads WGSL, then the writers wgpu uses on Windows
/// (HLSL) and Linux (SPIR-V).
fn naga_check(source: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default())
        .validate(&module)
        .map_err(|e| e.emit_to_string(source))?;
    naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), None).map_err(|e| format!("spv: {e}"))?;
    let mut hlsl = String::new();
    naga::back::hlsl::Writer::new(&mut hlsl, &naga::back::hlsl::Options::default(), &Default::default())
        .write(&module, &info, None)
        .map_err(|e| format!("hlsl: {e}"))?;
    Ok(())
}

#[test]
fn every_blob_translates_and_validates_in_naga() {
    let Some(corpus) = corpus() else { return };
    let mut pixel = 0;
    for (entry, bytes) in &corpus {
        let shader = Shader::parse(bytes).unwrap();
        let t = shader
            .translate(&Bindings::default())
            .unwrap_or_else(|error| panic!("{}: {error}", entry.role.name()));
        if let Err(error) = naga_check(&t.wgsl) {
            panic!("{} does not validate:\n{error}\n{}", entry.role.name(), t.wgsl);
        }
        assert_eq!(t.stage, entry.stage);
        if t.stage == Stage::Pixel {
            pixel += 1;
            assert_eq!(t.entry, "ps_main");
            assert_eq!(t.color_outputs, [0], "{}", entry.role.name());
        } else {
            assert_eq!(t.entry, "vs_main");
        }
        for texture in &t.textures {
            assert!(t.wgsl.contains(&format!("@binding({}) var t{}: texture_2d<f32>;", texture.binding, texture.slot)));
        }
    }
    eprintln!("{} blobs translate and validate ({pixel} pixel, {} vertex)", corpus.len(), corpus.len() - pixel);
    assert_eq!(pixel, 49);

    // Other bindings validate too, and land where asked.
    let fog = Shader::parse(&blob_for(&corpus, Role::FogAtmospheric)).unwrap();
    let bindings = Bindings { group: 1, constant_buffer_base: 2, texture_base: 20, sampler_base: 40 };
    let t = fog.translate(&bindings).unwrap();
    naga_check(&t.wgsl).unwrap();
    assert!(t.wgsl.contains("@group(1) @binding(22) var t2: texture_2d<f32>;"));
    assert!(t.wgsl.contains("@group(1) @binding(2) var<uniform> cb0: Cb0;"));
    assert_eq!(t.varyings.iter().map(|v| v.location).collect::<Vec<_>>(), [3, 4, 5]);

    // Must fail: naga refuses a broken translation (the output's type changed).
    let broken = t.wgsl.replace("return Out(bitcast<vec4<f32>>(o0));", "return Out(o0);");
    assert_ne!(broken, t.wgsl);
    assert!(naga_check(&broken).is_err());
}

#[test]
fn the_decoded_programs_compute_the_engine_formulas() {
    let Some(corpus) = corpus() else { return };
    let mut runs = 0;
    for (role, constants) in formulas::COMPARED {
        let shader = Shader::parse(&blob_for(&corpus, role)).unwrap();
        let t = shader.translate(&Bindings::default()).unwrap();
        for seed in 0..4 {
            for filter in [Filter::Nearest, Filter::Linear] {
                let run = Run::random(&t, 7000 + seed, constants, filter);
                let got = interp::render(&shader, &t, &run);
                let (want, channels) = formulas::render(role, &run);
                let lanes: Vec<usize> = (0..channels).collect();
                let (worst, over) = interp::compare(&want, &got, &lanes, 1e-4);
                assert_eq!(over, 0, "{} seed {seed} {filter:?}: worst {worst:e}", role.name());
                runs += 1;
            }
        }
    }
    eprintln!("{runs} runs of {} pixels: the interpreter agrees with the engine formulas", interp::W * interp::H);

    // Must disagree: a gamma one step off, and the decal formula against the
    // "add" decal's program, which takes the same inputs.
    let gamma = Shader::parse(&blob_for(&corpus, Role::ScreenGamma)).unwrap();
    let t = gamma.translate(&Bindings::default()).unwrap();
    let run = Run::random(&t, 1, Some(&[0.714, 0.1]), Filter::Nearest);
    let off = Run::random(&t, 1, Some(&[0.8, 0.1]), Filter::Nearest);
    let (want, _) = formulas::render(Role::ScreenGamma, &off);
    let (_, over) = interp::compare(&want, &interp::render(&gamma, &t, &run), &[0, 1, 2], 1e-4);
    assert!(over > 512, "{over}");
    let add = Shader::parse(&blob_for(&corpus, Role::DecalAdd)).unwrap();
    let t = add.translate(&Bindings::default()).unwrap();
    let run = Run::random(&t, 2, None, Filter::Nearest);
    let (want, _) = formulas::render(Role::DecalLitAlphaBlend, &run);
    let (_, over) = interp::compare(&want, &interp::render(&add, &t, &run), &[0, 1, 2, 3], 1e-4);
    assert!(over > 512, "{over}");
}

#[test]
fn the_interpreter_runs_every_pixel_shader() {
    let Some(corpus) = corpus() else { return };
    for (entry, bytes) in corpus.iter().filter(|(entry, _)| entry.stage == Stage::Pixel) {
        let shader = Shader::parse(bytes).unwrap();
        let t = shader.translate(&Bindings::default()).unwrap();
        let run = Run::random(&t, 11, None, Filter::Linear);
        let pixels = interp::render(&shader, &t, &run);
        assert_eq!(pixels.len(), (interp::W * interp::H) as usize, "{}", entry.role.name());
    }
}

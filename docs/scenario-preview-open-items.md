# Scenario preview: remaining work, open issues and questions

State on 2026-12-13. Branch `scenario-preview` on Zoephie/Baboon (pushed); the
engine is camden-smallwood/blam-tags branch `scenario-preview` at `b82d067`
(definitions `558b6af`, now `main` on camden-smallwood/definitions). The plan
and build docs are `docs/scenario-preview-plan.md` and
`docs/scenario-preview-build.md`; the research is in
`docs/scenario-preview-research/`. Working notes that are not in git live in
`todo/scenario-preview/` (excluded by `.git/info/exclude`).

---

## 1. Rendering differences from the game (bugs)

### 1.1 Reach pine foliage: black undersides and see-through patches (parked)

Level `forge_halo`, `forge_pine_tree_foliage` (render method `_1_1_2_0`:
albedo default, alpha test from albedo alpha, material model translucent,
two-pass). Parked by the owner on 2026-12-12 ("good enough for now, revisit
another time").

- **Undersides draw black.** Sapien lights them olive, warmed by the sun.
- **See-through patches.** Inside a card's transparent area, straight-edged
  lighter or darker patches show, and they move as the limb moves in the
  wind. **The game's picture is clean** (owner, 2026-12-12); treat that as the
  fact, whatever a code reading says.
- **Our mechanism, proven:** the albedo pass clips at alpha 0.5. The lit pass
  then tests depth ≥ without writing, and clips on the albedo target's alpha.
  So where a card's albedo pass clips, its lit pass still shades the surface
  behind it with the card's own light. An EQUAL-depth diagnostic changed 19%
  of the frame (225,701 of 1,183,840 pixels), and the change mask ends in the
  straight triangle edge the owner marked. Camera `63.20,86.31,10.56,3.02,-0.6`
  at 1510×784.
- **The contradiction to resolve:** the game's own depth modes (360
  `c_rasterizer_states::set_z_buffer_mode`) are mode 0 ≥ with write and mode 1
  ≥ without write, used by structure and object `render_static_lighting`.
  Mode 10, EQUAL, is used only by fur and first-person single pass. So EQUAL
  is not the game's rule, yet the game shows no artefact.
- **Ruled out:** draw order (the cluster two-pass order matches the game's);
  a wind mismatch between passes (one clock, uniforms rebuilt per draw); the
  BSP material `lightmap flags` and translucency tint (written by tool's
  importer, read only by the bake, never by Sapien's renderer); and many
  static checks (probe packing, diffuse table, normals, lightmap validity,
  single-pass distance, shader blobs, projection). Details:
  memory note `reach-foliage-black-needles`.
- **Undersides lead:** turning Baboon's `ddy` turn off (`BABOON_F17_OFF=ddy`)
  lights the undersides like Sapien (about 10× vs a predicted 13×), yet that
  turn was added in `fcc7a787` to *fix* black pines. Unexplained.
- **Next steps:** build `fcc7a787` with engine `5eb380e` and compare the
  camera `-78.55,-106.58,4.23,3.134,0.969` at 1124×534 against HEAD; or take a
  RenderDoc/PIX capture of one pine draw in Sapien on Windows.

### 1.2 forge_halo waterfall mist flickers (banked)

The mist near the top of the close falls flickers on and off with the camera
held still (owner's shots at cameras `-40.35,181.98,186.16` and
`-25.64,173.23,145.49`). Banked on 2026-12-12.

- **Ruled out:** the visibility walk (8 walks from the still camera keep the
  same start cluster, 3 clusters, all 22 effect instances); the particle
  feeds (360 frames at 1/60 s: no set's particles or drawn quads ever drop to
  zero).
- **Lead:** in 90 rendered frames at 1/30 s the mean brightness dips by about
  0.5 (of 765) on scattered frames and recovers the next; only about 6 pixels
  change by more than 40. Next: diff a dipping frame pair to find where on
  screen it changes.
- **Unchecked suspects:** cheap particles (`level_cheap.rs`, truncated at
  `CHEAP_CORNERS`), effect parts and light volumes, transparent sort order, the
  per-frame step the app actually uses.

### 1.3 Pine wind: slower and less varied than Sapien (open)

The owner reports Sapien's pines sway faster and with more variety.

- **Done:** the tree animation timer (Reach: a 1.6 s saw from the 16.16
  render clock; Halo 3/ODST: `frac(game time × 0.6)`) and per-tree phase from
  each instance's `unique_id` (2026-12-12).
- **Unverified:**
  - whether `evaluate_function`'s global time (360 `flt_854B0430`), which
    drives the `animation_amplitude_horizontal` curve (period 40), counts game
    ticks rather than seconds. Ticks would make Sapien's amplitude cycle up
    to 60× faster than ours;
  - the real rate of Sapien's tree timer clock (MCC Sapien `0x140B593D0`
    case 29, `0x140B87330`).

### 1.4 Halo 2 Anniversary (H2AMP)

Ported on the Halo 4 paths; status in `todo/scenario-preview/h2amp/status.md`.

- **Forge skyboxes** (`ca_forge_skybox01`/`02`): a black box surrounds the
  start camera. It is instance `tempcubeshape` (`render only` + `cinema
  only`). Baboon draws `cinema only` instances; the game's rule for that bit
  is unread.
- **ca_sanctuary's blue-grey base** (owner's shots 393–396): see the end of
  `status.md`. Not the lit clear and not imposters; still open.
- **New shader families unchecked against the game:** `srf_pbr*` and 12 new
  sky shaders (`srf_ca_skybox_*`). Reconcile the PBR counts against the same
  kit and filename filter: `status.md` reports 59, while
  `docs/scenario-preview-research/3-h2a-delta.md` reports 64.
- **Water (implemented; verify against the game):** `water_io` and
  `water_io_relic` draw as ordinary alpha-blended transparents. See
  `src/app/model_preview/next/games/halo4/h2a_water.rs` and the underwater
  pass (explicit 58, `ca_under_water`) in `next/level/halo4_compose.rs`.
  Check the near-shore sea on `ca_relic` and the transition into a water volume.
- `effect.lightprobe height`: no reader found in Sapien; left unread.

### 1.5 Shader and material gaps

- **Reach `custom` `single_pass_per_pixel` COLOR0 (24 pairs): decision
  needed.** In MCC's own data the shared vertex shader writes no COLOR0 while
  the template's pixel shader reads `COLOR0@7`: a D3D11 linkage mismatch with
  an undefined read. The options are to zero-fill the read or to skip the
  draw; neither has been guessed.
- **Material `shadow_generate` for Halo 3, ODST and Reach: not done.** Done for
  Halo 4 and H2AMP. The Halo 3 family's casters are built in a separate layer
  with layer-local material and mesh ids, so the scene materials'
  `shadow_generate` pass has to be reached from that layer.

### 1.6 Game-accuracy items agreed on both sides but not gated

Found during the switch to wgpu; both renderers agreed, so no test fails, but
each may differ from the game:
- the distortion target is half size in the game;
- the shimmer DXN unpack on DX11 is unchecked;
- Reach's attached light age runs on game time;
- Halo 2's fog `TEXCOORD3` v turn;
- screen shaders' pixel-space transforms are unverified, and duplicates are
  drawn once.

---

## 2. Tests

### 2.1 Failing before this work (8)

These fail at the committed state too, on macOS with kits. None are run on CI
without kits except where noted.
- `an_untranslated_material_binds_what_the_reflection_bound` (program memo)
- `placed_flags_flap_on_the_level_clock_and_hold_when_it_stands` (cloth flags)
- `halo2_bloom_matches_the_games_chain`
- `h2amp_relic_scorpion_is_lit_like_sapien`
- `a_kit_reach_set_builds_its_object_draw` (Reach object decorators)
- `sword_slayer_imposters_stand_in_for_far_instances`
- `m35_composes_through_reachs_frame` (decals' control: "none changed its own
  view")
- `forge_halo_479_ground_lights_before_the_card_over_it`

(`the_bloom_chain_follows_the_games_order` was the ninth; it was stale after
the exposure pass was added and is fixed in `5fb24423`.)

### 2.2 Object picture tests (wgpu)

The OpenGL renderer was removed on 2026-12-12. The object tests now compare
against recorded wgpu pictures. The manifest in
`src/app/model_preview/next/harness/goldens/objects.json` lists 95 cases
across 35 distinct test names (181 cases across 62 names before the removal
below). Many functions are still named `…matches_the_gl_preview`; the old
names alone do not indicate a failure.

Run with the kits and the matching adapter's pictures outside the repo
(`BABOON_OBJECT_GOLDENS_DIR`; see `next/harness/object_goldens.rs`).
Record missing fixtures separately from pixel differences and failed
controls. Verify against the existing pictures before re-recording any.

**Result, 2026-12-13 (fix round 16):** with `BABOON_OBJECT_GOLDENS_DIR=~/Source/baboon-gates/scenario-preview`
on apple-m5-metal, 35 of 62 object gates passed and 27 failed, identically at `f1a28844` with the
pinned engine and with round 16's changes, so the failures predated round 16.

**Removed, 2026-12-16 (owner's request):** the 27 failing object picture gates were deleted, with
their helpers that nothing else used and their 86 manifest cases (the pictures under
`~/Source/baboon-gates` are left in place). Match percentages noted before: Reach spartans 35.04% and
warthog 45.10% (`reach_objects_match_the_gl_preview`), Halo 3 chief 93.47%
(`halo3_objects_match_the_gl_preview`), Halo 4 storm_warthog 92.11%
(`halo4_objects_match_the_gl_preview`); none was noted for the others. Removed (paths under
`app::model_preview::`):
- `tests::engine_b::features_gate::halo3_object_bloom_matches_the_gl_preview`
- `tests::engine_b::features_gate::halo3_object_self_shadow_matches_the_gl_preview`
- `tests::engine_b::object_view_gate::halo3_objects_match_the_gl_preview` (chief 93.47%)
- `tests::engine_b::features_gate::halo3_object_prt_matches_the_gl_preview`
- `tests::engine_b::features_gate::halo3_object_shield_matches_the_gl_preview`
- `tests::engine_a::halo3_object_flares_gate::halo3_object_flares_match_the_gl_preview`
- `tests::engine_a::halo4_object_flares_kit::halo4_object_flares_match_the_gl_preview`
- `next::games::halo4::object_frame::gate::halo4_object_holograms_match_the_gl_preview`
- `next::games::halo4::object_frame::gate::halo4_object_strips_match_the_gl_preview`
- `next::games::halo4::object_frame::gate::halo4_object_shield_matches_the_gl_preview`
- `next::games::halo4::object_frame::gate::halo4_object_self_shadow_matches_the_gl_preview`
- `next::games::halo4::object_frame::gate::halo4_object_lights_match_the_gl_preview`
- `next::games::halo4::object_frame::gate::halo4_objects_match_the_gl_preview` (storm_warthog 92.11%)
- `tests::engine_b::object_view_reach_features_gate::reach_object_particles_match_the_gl_preview`
- `tests::engine_b::object_view_reach_features_gate::reach_object_lights_match_the_gl_preview`
- `tests::engine_b::object_view_reach_features_gate::reach_object_bloom_matches_the_gl_preview`
- `tests::engine_b::object_view_reach_features_gate::reach_object_camo_matches_the_gl_preview`
- `tests::engine_b::object_view_reach_features_gate::reach_object_prt_matches_the_gl_preview`
- `tests::engine_b::object_view_reach_features_gate::reach_object_screen_effects_match_the_gl_preview`
- `tests::engine_a::reach_object_flares_gate::reach_object_flares_match_the_gl_preview`
- `tests::engine_b::object_view_reach_features_gate::reach_object_shield_matches_the_gl_preview`
- `tests::engine_b::object_view_reach_features_gate::reach_object_shadow_matches_the_gl_preview`
- `tests::engine_a::reach_object_post_gate::reach_object_blur_matches_the_gl_preview`
- `tests::engine_a::reach_object_post_gate::reach_object_camo_bloom_source_matches_the_gl_preview`
- `tests::engine_b::object_view_reach_gate::reach_objects_match_the_gl_preview` (spartans 35.04%, warthog 45.10%)
- `tests::engine_d::reach_sprite_gate::reach_object_antennas_match_the_gl_preview`
- `tests::engine_d::reach_sprite_gate::reach_object_light_volumes_match_the_gl_preview`

After the removal, `cargo test --release --lib -- gl_preview` with the kits and the pictures above:
36 passed, 0 failed (the 35 remaining object gates and `the_occlusion_twin_is_the_gl_previews_draws`).

### 2.3 Flaky under load (2)

`valhalla_keeps_no_capped_copies_of_its_maps` and
`the_program_memo_changes_no_shader` fail under four parallel test threads and
pass alone.

### 2.4 Engine

- blam-sim: `the_tracker_fades_casters_past_four` fails at the baseline too.
- blam-tags: 9 library tests fail, the same with and without this work
  (collision BSP routing, Halo 3 shader includes as text, Halo 2 layout pad,
  string list write-back for four kits, HCEEK HUD corpus).

### 2.5 Leftover diagnostics

- `next::level::debug_frame::zz_docks_probe` is a manual probe (driven by
  `ZZ_SCEN`, `ZZ_CAM`, `ZZ_PX`). It now skips without a kit; decide whether it
  stays.

---

## 3. CI and release

- **CI on the branch:** `.github/workflows/ci.yml` runs on pushes to
  `scenario-preview`. Clippy is green on Linux, macOS and Windows at
  `5fb24423`; the test jobs are being fixed as they report (four Linux test
  failures fixed in `5fb24423`).
- **Rolling pre-release:** `.github/workflows/release.yml` on `main` publishes
  a `scenario-preview` pre-release, "Scenario Preview Build", from each
  commit on the branch whose CI passed. It never touches `dev` or Latest, and
  has its own concurrency group. **Temporary:** remove the
  `scenario-preview` branch and case from `release.yml` (and delete the
  release and tag) once the branch merges.
- **In-app updater:** deliberately not changed. A preview build on the
  Development channel will offer `main`'s `dev` build (owner: disregard for
  this temporary build).
- **GPU tests run only on macOS.** The wgpu GPU tests are gated to macOS
  (and some to macOS + Windows); on Linux and Windows CI they compile but do
  not run. Earlier renderer CI (in the private `baboon-ci-test` repo) ran
  them on Windows WARP and Linux lavapipe, but only single-threaded on
  Windows (parallel GPU tests crashed WARP). **A real-GPU Windows run has
  never been done.**
- **Platform gates:** the shot harness and object goldens are now compiled on
  every OS. Helpers used only by the macOS-only (or macOS + Windows) tests are
  allowed as dead elsewhere, each with its reason.

---

## 4. Merging into `main`

What has to happen before the branch can merge:
1. **Engine:** merge blam-tags `scenario-preview` (blam-sim, the definitions
   crates, the level readers) into blam-tags `master`, and push it.
2. **Definitions:** blam-tags `master`'s `definitions` submodule moves to
   `558b6af` with that merge. Owner, 2026-12-13: leave `master` alone until
   the scenario preview has proven itself; the engine branch already has it.
3. **Baboon's pin:** point `Cargo.toml`'s blam-tags, blam-sim and
   blam-tags-definitions at the `master` commit instead of the branch commit.
   After any re-lock, check the hand edit that pins `gpu-allocator` to
   `windows 0.62.2` survived (it did for the branch pin).
4. **Baboon's own `definitions` submodule** is at `558b6af` on the branch
   (`e7657d75`), matching the engine; it comes to `main` with the branch.
5. **Release workflow:** remove the preview release (section 3).
6. **Tests:** resolve or account for the failures in section 2.1 and check
   CI separately (the section 2.2 object gates pass with kits).

---

## 5. Not started or optional

- **Child windows:** drag tabs out into real OS windows (eframe 0.37
  multi-viewport, one shared egui context, each window with its own tab tree).
  Agreed in principle; to be built after the OpenGL removal, which is done.
  See memory note `child-windows-plan`.
- **Sapien parity, further phases:** the census of each game's Sapien UI is in
  `todo/scenario-preview/sapien-ui/` (one report per game, with "Baboon card
  candidates" tables). Phases 1 and 2 (toolbar, sidebar cards, overlays,
  selection) are built. The 2026-12-13 inventory found Sapien `.i64` files
  under `~/Halo` for all seven MCC kits, including ODST, Reach, Halo 4 and
  H2AMP.
- **More simulation code into blam-sim (optional):** gen3 light volumes, Halo 4
  tracers and effect particles, decorators, weapons, animation decoding. They
  read through render-method resolution or the load pipeline, so each needs a
  material-side abstraction first. See memory note
  `model-preview-to-blam-sim-extraction`.

---

## 6. Deliberately left out (owner's decisions)

- Script-placed objects: no script support; levels show what exists with no
  scripts run (2026-12-10).
- First-person flares.
- Forward and directional light shadows: no kit case.
- Forge.
- Vehicle overlays over a base clip.
- The in-app updater for preview builds (section 3).

---

## 7. Questions for the owner

1. **Pine transparency:** keep parked, or take the old-commit compare or a
   Sapien GPU capture next?
2. **Wind speed:** check the amplitude clock (ticks vs seconds) and Sapien's
   tree timer rate in the binaries?
3. **Reach `single_pass_per_pixel` COLOR0:** zero-fill the read or skip the
   draw?
4. **H2AMP Forge skyboxes:** hide `cinema only` instances, which would need
   the game's rule read first?
5. **`zz_docks_probe`:** keep the manual probe test or remove it?
6. **GPU tests on CI (kept as they are for now, owner 2026-12-13):** the
   Windows tests run one at a time (WARP deadlocks the wgpu tests in
   parallel). Later option: keep the build-and-run checks (pipeline creation,
   shader compilation, uploads) on CI, the only place the DX12 path runs,
   and skip pixel-exact comparisons on software or virtual adapters (WARP,
   Apple's paravirtual GPU), which test the emulators rather than users'
   hardware.

## Banked: Halo 3 cyberdyne airlift haze is fainter than Sapien (2026-12-13, round 16)

Owner shots (Sapien vs Baboon, top-down at z 4.07/2.73/1.12/0.38 and side at 15.90,10.86,-0.04) show the
airlift haze fainter and narrower in Baboon, and missing at z 1.12 where Sapien keeps a faint one. Checked and
matching the game: near-fade formula (MCC Sapien `c_particle_emitter_gpu::render` 0x140831250); smoke system
emitter functions, size/scale, alpha curve (peak 0.142 vs ours 0.141), old-layout enums/flags by name, sprite
corners (0x1405C21C0), shader options and draw steps; the stale constant gravity/air-friction values are
recomputed at load in MCC Sapien (0x1405BDFC0), so the plume rises as ours does (effect-tag load flags not
traced). Not checked: MCC GPU emitter spawn location/orientation, the location LOD used, exposure at these
views. Resume with Sapien shots at a known yaw/pitch, or the same view with the effect hidden. Notes:
`todo/scenario-preview/briefs/notes-f16-haze.md`.

# AI Objectives editor: handoff

A Sapien-style editor for scenario AI objectives (task trees), for Halo 3,
ODST, Reach and Halo 4. This file is where the work stands and what was
learned along the way; read it before changing anything below.

## Where the code is

Two repos, side by side under `G:\Halo Modding\Baboon-BlamTags\`, each on
an `objectives-ui` branch (Baboon's from upstream `main` b0a7ea57, blam-tags'
from `master` bdbd57b7):

- **blam-tags** (`..\blam-tags`, fork TheGrimDealer/blam-tags): the tree model.
  - `blam-tags/src/objectives/mod.rs`: `TaskTree` and the tag glue
    (`read_task_tree`, `write_task_tree`, `edit_task_tree`, `add_task`,
    `delete_task`, `set_activation_script`, `activation_script`).
  - `blam-tags/src/objectives/tests.rs`: 21 tests, unit plus kit corpus.
  - `blam-tags-py/bindings.toml` marks the module "not bound yet";
    `COVERAGE.md` was regenerated to match (CI checks it).
- **Baboon** (this repo, fork TheGrimDealer/Baboon):
  - `src/app/editor/objectives.rs`: the AI Objectives page and its UI tests.
  - `src/core/document/ops.rs`: `ObjectiveOp` / `ObjectiveEdit`.
  - `src/core/document/apply.rs`: `objective_ops` in `DeferredOps`,
    `apply_objective_ops`, `mark_edited_activation_scripts`, and the
    `objective_op_tests` module at the end of the file.
  - Wiring: `editor/mod.rs` (`GroupPages`, the Tag Fields | AI Objectives
    toggle in `draw_tag`, `EditorCaches.objectives`), `editor/pane.rs`,
    `editor/state.rs` (`push_ops`), `editor/apply_doc.rs` (index targets
    for task deletes), `kits/view.rs` (forget on close),
    `tag_ops/rename_in_place.rs` (carried on rename).
  - `Cargo.toml` has a development `[patch]` pointing blam-tags at
    `../blam-tags/blam-tags`. Before release: get the blam-tags module
    merged upstream, bump the pinned rev and drop the `[patch]`.

## How the task tree is stored (verified)

Checked on about 1,890 stock tasks: 030_outskirts (H3), sc100 (ODST), m10
(Reach), and Halo 4's m10_crash and m40_invasion design children plus
firefight scenarios.

- An objective's `tasks` block is in creation order; block order means
  nothing.
- The tree is `parent` / `first_child` / `next_sibling` on each task, plus
  the objective's `first task index` (the head of the top-level chain).
- Every sibling chain runs from the highest `priority` down, ties allowed.
  Priority only ranks siblings (stock values are about 90 to 100); a child
  can be above or below its parent.
- Every task is reachable from `first task index`. No exceptions in the
  corpus.
- Halo 4 campaign scenarios keep their objectives in child scenarios
  (`m40_invasion` → `m40_design` → `m40_chopper_design` and so on). Each
  child holds its own zones, squads and objectives.

## Sapien's behaviour (checked against Reach Sapien saving m10)

- Sapien draws each run of equal-priority siblings as one coloured block (a
  priority level); a block broken into pieces means different priorities.
  Baboon draws the same blocks (`paint_priority_blocks`).
- **Ctrl+Up**: a task sharing its level is split into its own level just
  above the rest; a task alone in its level joins the level above, after the
  tasks there. Never lifts a task out of its parent.
- **Ctrl+Down**: the same, downwards (split below, or join the level below,
  after its tasks).
- After either, the siblings are renumbered: the top level keeps the old top
  priority, each level below is one less. Checked against m10_keys_up,
  m10_keys_childup, m10_keys_down (one press) and ff_echoes, where the user
  split three tied tasks to 100/99/98 in Sapien. The earlier "swap on a tie"
  reading could not produce that.
- **Ctrl+Right**: becomes the last child of the sibling above; priority ties
  the last child already there, or 100 when it is the only one.
- **Ctrl+Left**: becomes the sibling just below its parent, at the parent's
  priority.
- **Add**: appends `tasks_<n>` (n = block index) at the end of the top
  level, priority one below the last task there. All fields are defaults
  except the runtime flag `area connectivity valid`. The library's
  `add_task` produces a field-for-field identical task.
- **Activation scripts**: Sapien saves an edited script with `compile state`
  = edited (0), the task's `script index` = NONE, and the old compiled
  script left in `scripts`. Sapien compiles it when saving as a new
  scenario; Tool compiles it when building the cache file. Baboon writes
  exactly that state (`set_activation_script`), including when the source
  is edited as a plain field in Tag Fields.
- Every Sapien load recompiles all of the scenario's scripts, so whole-file
  diffs against a Sapien save are noisy: compare the objectives instead.

Drag and drop (Baboon only, not in Sapien): a drop places a task by
position first. Dropped between rows (`TaskTree::drop_between`), it takes a
priority level of its own there, splitting a shared level it lands inside;
dropped onto a row (`drop_into`), it becomes the last child in a level of its
own. The list is renumbered as Sapien numbers levels, from the list's top
priority before the move. Drop zones: top 30% of a row (before), bottom 30%
(after; below an expanded parent, that is its first child), middle (onto).
The whole row is the drag handle, except its controls; nothing in the table
is selectable text.

Tie toggle (Baboon only): clicking the seam where a task's block meets its
next sibling's (`TaskTree::toggle_tie`) splits a shared level there or joins
two levels, renumbering the list. Hovering the seam previews it: a gap cut
through a shared block, or a bridge joining two.

Table layout: every cell is placed in its column's rectangle
(`column_rects`), so rows line up under the header at any depth. The priority
number shows beside the blocks.

Script source pop-out (all Tag Fields, not just objectives): clicking a
`script source` box opens a larger editor below it (`draw_script_source_row`
in `fields/value_rows.rs`). Enter or a click outside commits; Shift+Enter is
a new line; Escape reverts. While it is open, the small box never keeps
focus. egui's `consume_key` ignores Shift, so bare Enter and Escape are taken
with `consume_bare_key`.

## Building and testing (Windows)

```
$env:CMAKE_POLICY_VERSION_MINIMUM = "3.5"   # CMake 4 vs audiopus_sys' Opus
cargo build --release
```

Kit tests need the kits' **tags** folders for Baboon. For blam-tags, a
folder holding a `tags` folder also works:

```
$env:BLAM_TEST_H3EK   = "G:\SteamLibrary\steamapps\common\H3EK\tags"
$env:BLAM_TEST_ODSTEK = "G:\SteamLibrary\steamapps\common\H3ODSTEK\tags"
$env:BLAM_TEST_HREK   = "G:\SteamLibrary\steamapps\common\HREK\tags"
$env:BLAM_TEST_H4EK   = "G:\SteamLibrary\steamapps\common\H4EK\tags"
cargo test --lib objective                                   # in Baboon
cargo test --release -p blam-tags --lib objectives           # in blam-tags
```

State when handed off (2026-12-14, after the move to `main`): all objective
tests pass in both repos against the four kits. With no kit variables set,
6,843 of Baboon's lib tests pass; two file-permission tests failed only
because that build ran as root on Linux. CI's clippy check
(`cargo clippy --locked --all-targets -- -A clippy::all -D clippy::disallowed_methods`)
passes, and default clippy shows nothing in the files this work touches.

Since `main` b0a7ea57, a kit test **fails** (rather than skips) when its kit
variable is set but a tag it needs is missing. So with all four variables
set, the full suite needs complete kits; for a partial copy, set them only
for `cargo test --lib objective`.

## Moved onto `main` (2026-12-14)

The work was first written against Baboon ff373dd8 / blam-tags 2e45a3e and
moved onto Baboon `main` b0a7ea57 (0.5.0 plus the scenario-preview overhaul:
multi-window, blam-tags bdbd57b7) and blam-tags `master` bdbd57b7. What had to
change in the move:

- `draw_tag` no longer takes the shader state; upstream lends it through
  `edit.shaders` (`EmbeddedShaders`). Our `GroupPages` parameter sits where
  the old model-preview arguments were.
- `apply_objective_ops` returns `OpsStatus` (`report.failed(...)` on a
  refused edit) like every other op kind, instead of `Option<String>`.
- `merge_ops` in `model_preview/next/host/sidebar/properties.rs` destructures
  `DeferredOps` without `..`, so it now carries `objective_ops` too. Any new
  op list in `DeferredOps` must be added there.
- In `pane.rs` the page's game is `source.and_then(|source| source.game)`.
- blam-tags-py's bindgen refuses to run at bdbd57b7 because upstream's
  `layout_cache` module has no `bindings.toml` entry. `COVERAGE.md` was
  regenerated with a temporary entry for it and then only the 17
  `objectives::` lines were kept, so the diff stays ours alone.
- `Cargo.lock` changed because of the `[patch]`. Baboon's CI on the fork will
  fail to resolve `../blam-tags` until the module is merged upstream and the
  pinned rev is bumped.
- blam-tags-definitions (new in bdbd57b7) needs a lot of memory to compile:
  it was killed on a 7 GB machine until swap was added.

Test scenarios saved by Sapien are in `HREK\tags\levels\solo\m10\`:
`m10_objtest`, `m10_keys_up`, `m10_keys_childup`, `m10_keys_down`,
`m10_keys_right`, `m10_keys_left`, `m10_newtask`, `m10_script_sapien`.
The objective they exercise is `obj_airsupport_cov` (index 2).

## Folders, new objectives, one-line Conditions (done 2026-12-15)

The four items the user queued on 2026-12-14, done and checked on screen
(Reach m10_objtest; every test edit undone, nothing saved):

1. **Editor folders.** Found in the tag: the scenario's `editor folders`
   block (`parent folder`, `name` long string; H4 adds `offset`), and each
   objective's `editor folder` index. Halo 3's objectives have no
   `editor folder`: no folders there, a flat list. The block serves every
   tree in Sapien's scenario window, and a folder records no tree of its
   own: in m10 each of the 110 folders is used by exactly one kind of thing
   (squads, crates, trigger volumes, objectives, ...), and Sapien made a
   separate folder per tree (`3kiva01` 9 for squads, 12 for objectives).
   All m10's folders are top level. So the objectives tree's folders are
   the ones objectives point at (`objective_folders`), in block order, which
   matches Sapien's order; Baboon also shows the folders it made this session
   while they are empty (`new_folders`). Baboon makes only top-level folders
   (`add_editor_folder`); there is no way to make one inside another.
   Each objective's header has a folder box to move it (`set_objective_folder`).
   Not known: whether Sapien keeps or shows an empty objectives folder after
   a reload. One Baboon made and left empty is in the tag but, after a
   reload, shows in no tree here.
2. **New objectives.** New objective asks for a name (default
   `ai_objectives_<index>`), a zone (from `zones`) and a folder; refuses an
   empty name, a space, a name in use, or a scenario with no zones; disabled
   at the block's maximum (64 in Reach). `add_objective` appends it with the
   block's defaults otherwise: no flags, no opposing objectives,
   `first task index` none. Checked against Reach Sapien (2026-12-15,
   `m10_newobj.scenario` in the kit): Sapien's New Instance on Objectives
   makes `ai_objectives_28` at once, no prompt, with zone, folder and first
   task index all none, flags 0, no tasks or opposing objectives, and changes
   nothing else in the scenario (the rest of the diff is load noise: script
   syntax datums and firing positions' runtime data). `add_objective` with
   no zone and no folder writes exactly that, field for field. Baboon's
   dialog asking for the name, zone and folder up front is its own
   improvement; Sapien leaves them to be set afterwards.
3. **Conditions box: one line.** `conditions_box` draws one row: the first
   line, cut with `…` when longer, and ` …` after it when there are more
   lines.
4. **Click places the cursor.** The click's character (from the box's
   galley) is where the pop-out's cursor starts (`draw_script_popout`'s
   `start_at`); past the shown text is the end of the script. The Tag Fields
   `script source` pop-out does the same, from where the click put its own
   box's cursor.

Note for on-screen checks on this machine: a window outside Baboon,
invisible in screenshots, covers part of the fields panel's top
(about x > 1130 at y 213 in 1456-wide screenshot coordinates). Clicks there
never reach Baboon, and the first one can take the OS focus away.

`blam-tags-py/COVERAGE.md` is stale (it predates the copy/paste and folder
functions), and `cargo run -p blam-tags-bindgen` refuses to regenerate it
until `layout_cache`, a module unrelated to this work, gets a `[module.*]`
entry in `bindings.toml`.

## Rename, zone, row boxes (done 2026-12-15)

The user's three notes from the end of the last session.

1. **Rename an objective and change its zone**, in the header line above
   the task table (`draw_objective`):
   - Click the name to edit it in place (`objective_name`, state
     `renaming_objective`). Enter or clicking away keeps it, Escape cancels;
     a name that `obj::objective_name_problem` refuses (empty, spaces,
     another objective's) shows why and is not kept. The New objective
     dialog uses the same check now. Scripts that name the old objective
     are not changed. Op `ObjectiveEdit::Rename` → `obj::rename_objective`.
   - A zone box (`ObjectiveEdit::SetZone` → `obj::set_objective_zone`).
     **Checked against Reach Sapien** (`m10_zonechange.scenario` in the
     kit: obj_3kiva01c_cov's zone 6 → 4, saved by Sapien): Sapien changes
     the zone index and **empties every task's `areas` block** (15 areas
     there), nothing else. `set_objective_zone` does exactly that, and its
     output on m10 equals Sapien's save field for field. The box's tooltip
     says a change empties N areas; Undo brings them back. In m10 every
     task area is in its objective's zone (807 of 807).
2. **Each task row in its own box** (`paint_row_box`): a faint rounded
   panel (`faint_bg_color`, the theme's noninteractive stroke) from just
   right of the task's own priority block to the row's end, so a child's
   box is indented under its parent's. Selected and hovered rows tint it.
3. **More space between rows**: `ROW_GAP` 4 → 8 (rows 30 px apart, as in
   the user's mock-up). Not yet checked on screen against the mock-up.

Sapien UI notes: clicking the Objectives folder itself makes Sapien's
property view vanish; select objectives in the tree under their folders
instead. Don't use View → Reset window prefs: it shrinks every panel.

## Not done yet

- On-screen review (2026-12-14, Reach m10_objtest, 1440p), all fixed and
  checked on screen: Reach's long-string `script source` read as empty
  (Conditions blank); one tab row `Tag Fields | Scenario Geometry | AI
  Objectives` (`draw_scenario_tabs` in `editor/mod.rs`); the drop line
  starts, with a dot, at the depth the task lands at; no row tooltip and
  the seam's hint on the hint line under the toolbar, so nothing covers
  the rows; `Excl` column; headers left-aligned with tooltips; the table
  only as wide as its rows, the fields panel takes the rest; 4 px between
  rows (`ROW_GAP`).
- Multi-select and duplication (requested by a user, 2026-12-14): Ctrl+click
  and Shift+click select several tasks; Add (and Ctrl+D) duplicates the
  selection, each copy just below its original at the same priority, a
  selected child under its parent's copy; Ctrl+C / Ctrl+V copy tasks into
  any objective of the same scenario, pasted below the selected task as
  levels of their own (top level end with nothing selected); Delete removes
  all selected; Escape or a click below the rows selects nothing (so Add
  adds). Library: `copy_tasks`, `paste_tasks` (`PastePlace`),
  `duplicate_tasks`, `delete_tasks`, `TaskTree::remove_subtrees`.
  These choices are deliberately Baboon's own, not Sapien's, and the user
  approved them as improvements (2026-12-14): each copy just below its
  original at the same priority; names `<name>_copy`, `_copy2`, ... (a pasted
  task keeps its name when the objective has none like it); the element
  copied as is, activation script fragment and `script index` included. Pasting into another scenario is not offered: a task's
  areas, squad filters and so on index that scenario's blocks.
- Conditions pop-out (requested 2026-12-14): a click on the Conditions box
  pops out the same larger editor as a `script source` in Tag Fields
  (`draw_script_popout`, shared, in `fields/value_rows.rs`). Enter or a
  click outside saves (uncompiled, as before), Shift+Enter starts a new
  line, Escape cancels; Apply/Revert are gone. Fixed on the way: a quick
  click (pressed and let go in one frame) outside either pop-out was missed
  (`pressed_at` reads the frame's events); Escape in any text box on the
  page also cleared the task selection (`typing` remembers that a box had
  the keyboard last frame); the box showed a stale draft after an undo.
- User feedback so far (2026-12-13): wanted Sapien's priority blocks instead
  of a "(100)" number, in-row renaming (click the selected task's name, or
  double-click), and the task fields to the right of the table. All three
  done; the blocks' colours and spacing still need the user's eye.
- The priority-block colours in `objectives.rs` are raw RGB marked
  `// fixed:` (they match Sapien's), which Baboon's palette test requires
  of any colour outside `ui_kit/style.rs`. Run `cargo test --lib palette_gate`
  after touching colours.
- blam-tags' `deleting_a_task_repairs_squads` needs the `definitions`
  submodule (`git submodule update --init` in blam-tags).
  Its layout has only been tested headlessly.
- Objective-level editing on the page: add, rename or delete an objective,
  and its default zone (still in Tag Fields).
- Areas: picking them from Baboon's 3D scenario view and drawing them over
  the level (`model_preview/load/scenario.rs` already renders a scenario's
  BSPs).
- Halo 4 scripts: H4 fragments use another syntax (`ai_task_count (...) < 1`)
  and their `script index` points outside the scenario's own structure.
  Check how Sapien and Tool compile them before trusting
  `set_activation_script` on H4.
- A brand-new activation script gets an empty fragment name. Confirm Sapien
  or Tool fills it in on compile (stock ones are like `obj_ameado_2_0`).
- Halo 4 campaigns: optionally open the main scenario and list objectives
  grouped by child scenario.
- Sapien's live active/inactive colours need the running game; not planned.

## Task areas: zone and area pickers in Reach, default zone (done 2026-12-15)

- **Pickers.** Reach's task-area struct (`zone_set_block_struct`) marks its
  `zone` and `area` fields `*!` (read-only, hidden), so neither Reach
  Sapien nor Tag Fields showed them. `SHOWN_DESPITE_MARKUP` in
  `fields/containers/mod.rs` clears both flags for those two fields, so they
  show as drop-downs as in H3, ODST and H4 (the definitions' existing
  `index_target`, selector `zone` / child `areas`, already lists the chosen
  zone's areas). The upstream `definitions` submodule is unchanged.
- **Default zone.** A task area added or inserted (Tag Fields' + or insert,
  `BlockOpKind::Add`/`Insert` on `ai objectives[o]/tasks[t]/areas`) takes
  its objective's `zone index` (`obj::default_new_task_area`, hooked in
  `apply_block_op_reporting`), in every game; an objective with no zone
  leaves it none. Paths carry `#ordinal` per segment, which
  `obj::task_areas_block` allows.
- **Checked in Reach Sapien** (`m10_areatest.scenario` in the kit): a new
  task added to obj_3kiva01c_cov with one area set to zone 6
  (zones_3kiva01), area 14 (areas_15), its connection flags left 0. Sapien
  loads it with no error, lists the task, and its #fps column reads 17,
  which is exactly the firing positions in that area: Sapien resolves the
  hand-set zone and area. The user confirmed H3, ODST and H4 Sapien also
  leave a new area in no zone, so defaulting to the objective's zone in
  every game is right. `set_i16` now writes custom short block indices
  (an area's `area`) too.

## Delete, duplicate, copy between scenarios (done 2026-12-15)

Library (`blam-tags/src/objectives/mod.rs`, "Whole objectives"):
- `delete_objective(tag, o, targets)` deletes the element and repairs every
  index into the block with `remap_block_index_references`: squads' initial
  objective/task, squad groups, opposing objectives, patrol points, cue
  distribution tasks and performance tasks. **Checked against Reach Sapien**:
  Sapien deleted obj_3kiva02_hum (15) from a copy of m10 (`m10_deltest`);
  all 24212 objective/task reference fields equal Baboon's delete.
- `duplicate_objective` appends a copy as `<name>_copy` (`_copy2`, …), same
  folder, every task and setting kept.
- `copy_objective` → `ObjectiveCopy`; `paste_objective(.., ObjectivePaste,
  zone, folder, targets)`:
  - **Clean**: keeps the tree, names, flags, filters, attitudes, counts.
    Clears areas, directions, activation scripts (conditions), entry/command/
    exhaustion scripts, follow squad, squad group filter, opposing objectives;
    sets the zone picked in the dialog.
  - **Full**: keeps everything; indices past the end of their block in the
    target scenario become none (`clear_block_indices_past_the_end_under`).
  - Between scenarios of one game whose layout tables are in another order
    (Sapien's saves order them unlike Tool's), the snapshot paste is refused
    (`TagPasteError::Incompatible`), so the copy also carries its values by
    clean field name (`NamedStruct`) and `append_objective` rebuilds the
    objective field by field. Found on screen: copying from Sapien-saved
    `m10_deltest` into Tool-built m20 failed until this. Tests
    `paste_an_objective_across_layouts` (same values both ways) and
    `paste_an_objective_from_a_sapien_save`. Baboon refuses another game's copy.
- **Checked in Reach Sapien**: m10's obj_3kiva01c_cov pasted into m20 both ways
  (`m20_pastetest`). Both load. Clean shows the tree with filters, no
  conditions, #fps 0. Full shows the old zone index (now zones_faragate) and
  areas, and its condition in red, since it names an objective m20 lacks.

Baboon:
- `ObjectiveEdit::{DeleteObjective, DuplicateObjective, PasteObjective}`;
  `CopiedObjective` (Arc, compared by identity).
- Objective list: Duplicate / Copy / Paste… / Delete buttons for the objective
  showing, and the same on each entry's right-click menu. Delete asks first.
  Paste opens a dialog: name (free name), Clean/Full, zone (Clean), folder.
- The objective clipboard is app-wide (egui temp data,
  `objective_clipboard_id`), so it pastes into another open scenario. A copy
  from another game is refused in the dialog.
- `ObjectiveEdit::needs_index_targets` says which ops need the index
  targets; both the app (`apply_doc.rs`) and `block_edit_targets` use it (the
  app's own check missed the new ops at first: "index-target metadata was not
  supplied").
- Decided by the user (2026-12-15): a clean paste keeps clearing conditions
  (activation scripts); a full paste keeps them.

## Row insets, menus instead of buttons (done 2026-12-15)

- Task rows: `ROW_HEIGHT` 26 with `ROW_INSET` 3 above and below, so the
  controls (`CONTROL_HEIGHT` 20) sit inside the row's box; `ROW_END_PAD` 6
  after the last column. `cell_ui` caps each cell's control height and clips
  it to its column.
- Objective list: Duplicate/Copy/Paste/Delete buttons removed (user's note).
  They live in the right-click menu (`objective_menu`, with icons). Right-click
  on the list's empty space (`list_background`): Paste, New objective, New
  folder. New objective and New folder buttons stay, with the + icon.
- Task toolbar: Up/Down/Out/In removed (Ctrl+arrows do the same; the hint
  line says so). Add task and Add child have the + icon (Duplicate's icon
  when Add task duplicates).

## Next: the editor in the 3D view, and area picking (planned 2026-12-15)

**Decided by the user:**
- The whole objectives editor also goes into a floating window in the 3D
  view (Scenario Geometry), as Sapien's objectives window floats over the
  game view.
- The AI Objectives tab stays. Both show the same editor
  (`draw_objectives_page`) with shared state (per tag key, not per host): a
  task selected in one is selected in the other. Reasons: the GL fallback
  has no 3D view, and a full-width table suits big rewiring jobs.
- The existing read-only card grid (`host/sidebar/ai_objectives.rs`) is
  replaced by the editor, not kept beside it; the card keeps its render
  checks (Render Firing Points, Cues, Performances) and opens the window.

Where: the new renderer (`src/app/model_preview/next`) is what Scenario
Geometry shows under wgpu (`panel/layout.rs:105`); scenario-preview is
already merged into main (b0a7ea57) and under `objectives-ui`. The panel is
handed the tab's `FieldEditContext` (`draw_panel(.., Some(&mut *edit))`);
check the floating window can use it so the page's ops apply as now.

**Changed by the user (2026-12-16):** the compact sizing (steps 1-3) is for
the floating window only. The AI Objectives tab keeps its current widths and
layout.

Order:
1. **Compact columns** (floating window only): Filter 130 -> ~95 px, Attitude
   110 -> ~80 px, selected text elided with "…", popup lists at their
   natural width. Conditions becomes the flexible column: it shrinks first.
2. **Narrower task fields panel** (floating window only): labels above values where it saves width;
   when narrow, the panel goes below the table or folds away.
3. **Responsive layout** (floating window only): the page fits the width it
   is given.
   **No objective list in the window (user, 2026-12-16):** the Scenario
   Geometry view's Hierarchy panel already lists the objectives as Sapien's
   does (Scenario > AI > Objectives (28) > AI Objectives), so the window
   leaves the page's Objectives panel out. Which objective the window edits
   comes from that existing Hierarchy selection: selecting an objective there
   opens or retargets the window. (The window's own header can still show
   the objective's name, zone and folder.)
4. **Floating window** in the 3D view: resizable, remembers its size, hosts
   the editor; replaces the card's grid; shared state with the tab.
5. **Area picking**: make areas pickable (Reach/H4 sector prism; H3/ODST
   through their firing positions, which have no outline); with a task
   selected, clicking an area toggles it in the task's areas as one undo
   step, zone and area from what was clicked. Highlight the task's areas
   (`highlight_areas` exists).

Also, for the tab and the window alike:
6. **Collapsible Objectives panel**: the objective list on the left folds
   away (a toggle at its edge); while folded, the task fields panel takes the
   freed width.
7. **Task box colours, as Sapien's** (screenshot 2026-12-16):
   - Gates: a darker tint than ordinary tasks (Sapien draws gate rows grey).
   - Latch On (flag `latch on`): a green border round the task's box.
   - Disable (flag `DISABLE`): the box filled red.
   - Both: green border and red box together (Sapien's tasks_4 example).
   Fit Baboon's palette (`paint_row_box`), not Sapien's raw colours; keep the
   selected/hovered tints readable on top.

What exists in `next`: `overlay/ai.rs` draws zones, areas, firing positions
(pickable as subjects); `level/picking.rs`; `editor/selection.rs` (Sapien's
click rules); `editor/edit.rs` (viewport actions become `DeferredOps`
batches, one undo step, the same apply path as the page's ops).

## The editor in the 3D view, area picking, colours (built 2026-12-16)

All seven steps above are built; on-screen checks are still to do (see
"To check" below).

- **Shared state:** `ObjectivesViewState` (from `EditorCaches.objectives`)
  is passed `draw_tag` → `draw_model_preview_panel` → `next::host::draw_panel`
  → `draw_page` → `sidebar::ai_objectives::draw_window`, beside the tab's
  `FieldEditContext` (`CardCx` now borrows it with `as_deref_mut`, so it
  is still there for the window). A scenario drawn without a page state
  (tests, other hosts) keeps the old read-only grid.
- **Window:** `draw_window` with `edit` and `page` draws
  `objectives::draw_objectives_window`: the page without its objective
  list, `state.compact = true`. Header line: the objective's name, the three
  render checks, and **Pick areas**. Default size 900x460, min 420x240,
  resizable (egui remembers the size).
- **Which objective:** `ObjectivesWindow.request`, set by
  `ai_objectives::show(ctx, tab, objective, task)`. The Hierarchy calls it
  when a row of node `aiob` (`[objective]`) or `tsk0` (`[objective, task]`)
  is clicked. Those rows have no subject, so they did nothing before.
  `follow_page` applies the request through `ObjectivesViewState::show_task`.
  The card's own objective picker still works: `synced` notices a change.
- **Compact columns** (window only): `ColumnLayout { widths, kungfu }`
  replaces `column_rects` and `row_width`. `ColumnLayout::full` is the tab's.
  `ColumnLayout::compact(kungfu, room)` uses Task 190, Filter 95 and
  Attitude 80, and Conditions takes what is left, between 110 and 300.
  `enum_cell(.., compact, ..)` truncates the value, and its list opens at
  least 150 wide (`ValueComboBox::min_popup_width`, new).
- **Fields panel in the window:** 300 px beside the table while the
  narrowest table fits. Otherwise the table takes half the height and the
  fields go below it.
- **Collapsible list** (tab): a ◀ button beside "Objectives" folds the list
  away (`list_folded`), and a ▶ button brings it back. The task table and
  fields take the width.
- **Task box colours:** `paint_row_box(ui, rect, depth, RowLook)`.
  - A gate's fill is darker (`darker(faint_bg, 0.55 dark / 0.88 light)`).
  - DISABLE fills it with `invalid_value_fill` (StatusErrorBackground).
  - latch ON draws a 2 px `port_good_edge` (BannerSuccessBorder) border.
  - The selected or hovered tint is painted over the flag fill, so both
    show.
- **Area picking:**
  - `overlay::ai::area_at(shapes, picked, ray, mesh distance)` finds the
    area: a picked firing position gives its own area (H3/ODST have no
    outlines). Otherwise it is the nearest Reach/H4 prism in front of the
    meshes (`picking::ray_prism`, split out of the Polygon marker test).
    Only scenario zones count, not merged ones.
  - `panel.rs` on `Intent::Select`: while `AreaPicking.armed` (the window
    is open, a task is selected, Pick areas is on, and the tag is editable),
    a click on an area is pushed to `AreaPicking.clicks` and the selection
    is left alone. Clicks that hit no area select as usual.
  - `take_area_clicks` turns each click into
    `ObjectiveEdit::ToggleArea { task, zone, area }`, which calls
    `blam_tags::objectives::toggle_task_area`: it adds the area, or removes
    it if the task already has it, and returns `true` when it added one.
  - An area outside the objective's zone is refused with a status message,
    because Sapien's tasks take their areas from that zone.
  - The task's `runtime flags` are not changed.
- **Fixed on screen (2026-12-16):** at first, area volumes of every zone
  and kind were hit-tested, so m10's hidden aerial volumes in
  `zones_airsupport` caught clicks over the bowl. Now `area_at` tests only
  volumes of the kinds the view draws (`shown_area_kinds`) in the
  objective's zone (`AreaPicking.zone`). A firing position is still mapped
  to its area in any zone, and areas outside the objective's zone are
  refused with a note. The window also has its own egui id now, because
  reusing the grid's id brought back the grid's small remembered size.
- **Seen working on screen:**
  - The window opens from the Hierarchy's Objectives node on the tab's
    objective and task.
  - Side by side when wide.
  - Firing position click → refused for another zone, with the note.
  - Gate tint, latch border, list fold.
- **Tests:**
  - blam-tags: `toggle_a_task_area`.
  - Baboon: `compact_columns_fit_the_room` and `an_area_under_the_pointer`.

**Third run (2026-12-16):**
- Window size was never a bug: screenshots are scaled, so 510x270 there
  was the real 900x460. It is just small on a 1440p screen. It now opens at
  65% x 55% of the screen (at least 900x460, at most 95%), so the table and
  fields fit side by side. Seen working.
- Only the objective's zone's areas draw while the window is open
  (`overlay::ai::AreaZoneFilter`, a tab state the window writes; it is part
  of the overlay `CacheKey`, so the statics rebuild when it changes). It
  applies to every area kind and game, including the H3/ODST spokes. Closing
  the window draws every zone again. `area_at` still only finds the zone's
  areas, matching what is drawn. Seen in m10: the big ground area next to
  the start went away (another zone's, which is why the earlier click there
  did nothing), and a small zones_1stbowl one stayed.

- Area clicks on slopes were lost. `ray_prism` stands a volume on its
  lowest corner, so with corners at different heights (m10 areas_32 runs
  from z 0.14 to 1.66) the top sat under the ground and the ground hit came
  first. `area_at` now makes the volume tall enough to clear the highest
  corner. Test: `an_area_on_a_slope_takes_the_click` (m10, from the kit).
- Seen working in m10: with sprint selected, a click inside
  zones_1stbowl/areas_32 took sprint's #fps from 93 to 104, and Ctrl+Z took
  it back to 93.
- Getting there: Camera card, Snap camera (X 74.4, Y 76.6), the Look mode
  toolbar button, then drag down to look at the ground.

**Fourth run (2026-12-16):**
- Areas draw on their own while a task is edited. While the window is open
  with a task selected, `AreaZoneFilter.editing` turns on every area kind
  (`AreaZoneFilter::applied`), for drawing and for picking (panel.rs
  `shown_area_kinds`). The user's checkboxes are left as they are. Test:
  `editing_a_task_turns_the_areas_on`. Seen working in m10: all area
  checkboxes off, and the zones_1stbowl area shows while the window is open
  and goes away when it closes.
- Clean/Full copy is gone. blam-tags' `ObjectivePaste` is now keep flags:
  zone_and_areas, directions, squads, squad_groups, scripts, conditions and
  opposing_objectives, plus `ALL`; the default keeps none, as Clean did.
  Kept indices still have past-the-end ones cleared. Copy opens a dialog
  with a checkbox for each (`COPY_KEEPS`, with All and None buttons), and
  it starts from the last choice (`copy_keep_id`). The clipboard carries
  `keep`. The Paste dialog lists what is kept and asks for a zone only
  without zone_and_areas. Tests: blam-tags `paste_an_objective_into_another_scenario`
  (none, all, squads and conditions); Baboon `copy_keeps_what_is_ticked`.
  Seen working in m10: squads and conditions ticked, the paste kept the
  conditions, #fps was 0 and the zone was the one picked. Undo removed it.

**Fifth run (2026-12-16): area colours by task.**
- While a task is edited in the window, areas are coloured as Sapien
  colours them. They are white unless the task uses them; a used area takes
  the type the task gives it (`zone_set_type_enum`, the same in every game
  since H3): normal green, search blue, core red. The window fills
  `TaskAreaTypes` (`task_area_types`, by area block index). It is part of
  the overlay `CacheKey`, so a type change redraws at once.
  `task_area_colour` picks the colour. Test: `task_areas_colour_as_in_sapien`.
- Seen working in m10: sprint's nine areas (south of the start, around
  X 97, Y 40) are green and the rest white. Setting areas_28 to core and
  areas_39 to search turned them red and blue, and undo put them back.
- Watch out: zone names repeat. zones_1stbowl has three areas named
  areas_28 (indices 19, 24 and 26), so go by index, not by label.
- The engine's pure blue (`colour::BLUE`) is hard to read as label text on
  dark ground. Consider a lighter blue if it bothers anyone.

**Sixth run (2026-12-16): resize fix, all-games pass.**
- A floating window's resize grip reaches a few points past its edge, over
  the 3D view, and the camera took that drag too. The view now ignores the
  pointer while another widget holds the drag (`dragging_something_else`
  in `host/viewport.rs`). Checked in m10: two resizes in Look mode, and the
  camera did not move.
- H2A is out of scope: MCC has nothing that uses AI objectives (user,
  2026-12-16). H4 is not tested yet.
- Kit tests now run with H3, ODST and Reach kits. Set BLAM_TEST_ODSTEK too:
  without it the ODST tests are skipped without a word. New tests:
  `kit_task_areas_read_in_every_game` (Baboon) and
  `kit_objectives_paste_with_every_choice` (blam-tags: every objective
  pasted three ways; 63 H3, 21 ODST, 84 Reach).
- On screen: H3 030_outskirts, obj_elev_marine/injured: areas_0 green,
  others white. H3 areas have no outline, so you pick them by clicking a
  firing position. ODST sc100, training01/down_low: areas_119 and 120
  green. ODST areas have outlines, as Reach's do, and a click on bare
  ground in areas_117 added it (green); undo took it back. A click on a
  car picks the car, not the area under it.

**Seventh run (2026-12-16): H3 area picking.**
- H3 areas have no outline. You pick one by clicking one of its firing
  positions, but firing positions were off by default, so there was
  nothing to click. Now, while an H3 task is edited in the window,
  firing positions draw by themselves, as areas do
  (`AreaZoneFilter::firing_positions` and `picks_by_firing_position`).
  While the window is open, firing positions draw for the objective's
  zone only.
- Checked in 030_outskirts, obj_cav_marine/hack, around X 180, Y -171,
  with both layer checkboxes off. areas_1's firing positions showed, a
  click added the area (green), undo took it back (white), and closing
  the window hid them.

**Eighth run (2026-12-16): Halo 4.**
- Tests with BLAM_TEST_H4EK set too: blam-tags' 37 objectives tests pass
  (105 H4 pastes over m40_chopper_design, m40_citadel_ext_design and
  ff81_courtyard_e2_m1). Baboon's grid, task-area and AI-drawing kit tests
  now list m40_chopper_design: 72 tasks in 7 objectives, 61 tasks with
  areas, and every area resolves inside the design scenario itself.
- On screen in m40_chopper_design: the tab reads H4 conditions
  (`ai_task_count (...) < 1`); "1" in Flags is single use. The window opens
  with cues and performances. elite_boss's areas draw green and the rest
  white. A click in areas_12 added it, and undo took it back.
- **Gap: a design scenario has no level geometry.** Its BSPs are the main
  scenario's (m40_invasion), so the 3D view is an empty blue void
  ("Camera BSP NONE", 0 clusters) with only the AI shapes. Picking still
  works, since it hits the area prisms directly, but there is no ground
  to judge where anything is. Next: load the main scenario's structure
  under a child scenario.
- H4 conditions are still not checked against Sapien or Tool.

**Ninth run (2026-12-16): Halo 4 conditions checked with Tool.**
- H4 scenarios hold no compiled scripts. A mission's scripts are `hsc*`
  tags under `script data/source file references`. A task's `script
  index *~` (hidden in H4's definitions) points into the list compiled
  from them: m40_chopper_design's run 1322 to 1354. Stock H4 fragments
  have an empty `script name`, as Baboon leaves a new one.
- `tool compile-scripts [verbose] [validation_only] <scenario> <layer>`:
  the layer is a child scenario's name. For example
  `environments\solo\m40_invasion\m40_invasion m40_design` compiles
  cleanly in about 25 s. Task conditions compile there as
  `_ai_objective_fragments`.
- Baboon's `set_activation_script` (source set, compile state "edited",
  script index none) on m40_chopper_design's elite_boss: a valid
  condition compiled without errors. A wrong task name was caught ("not a
  valid ai squad or squad group: chopper_cov_inf_obj.no_such_task").
  A real (not validation-only) compile saves only the layer scenario and
  leaves the child's fragment as Baboon wrote it, so the compile reads
  conditions whatever their compile state. No change needed.
- Firefight scenarios (ff81) don't compile on their own: their script
  file needs the shared firefight scripts. Use a campaign mission to test.
- All kit files were backed up and restored (checksums match).
- H4 Sapien round trip, same edit: Sapien shows the condition on
  elite_boss; File > Compile scripts gives no errors and sets compile
  state "success"; saving the m40_chopper_design layer writes script
  index 1326 for elite_boss and renumbers the later tasks. Nothing else
  in the objectives changes (Sapien's re-save also reorders some
  automatically generated firing positions, unrelated to the edit).
- Earlier games' syntax also works in H4. Tool compiles
  `(< (ai_task_count chopper_cov_inf_obj/lower_mid) 1)`,
  the same with `.lower_mid`, and `(<= (ai_living_count
  chopper_cov_inf_obj) 3)` without errors. It reports a wrong task name
  in that form ("not a valid ai squad or squad group") and a missing
  bracket. Sapien compiles the `/` form to "success" and saves script
  index 1326, the same as the H4 form.
- H4 Sapien notes: launch arguments are ignored (use the Open dialog).
  Objectives belong to child layers: make the layer active in the
  Scenario Layers panel (double-click), then clicking an objective under
  AI > Objectives in the tree opens the AI Objectives window. Clicking
  the Objectives folder itself works in H4. Save scenario only writes the
  active layer, and only if it is marked changed (`*`).

**To check:**
- On screen:
  - window size and layout;
  - Hierarchy clicks;
  - picking a Reach prism;
  - the colours in light and dark themes.
- In Sapien: does it set or clear `area connectivity valid` when you add
  an area? Compare a task after Sapien adds an area with one after
  Baboon's toggle.

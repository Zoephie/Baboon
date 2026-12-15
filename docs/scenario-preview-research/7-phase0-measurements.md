# Phase 0 measurements: a level load and its shader pipelines

Phase 0, item 2 of `docs/scenario-preview-plan.md`: one zone set per game read
and parsed through the engine as it is, and the distinct shader pipelines its
structure and placed objects would compile. Measured 2026-12-09 on this Mac
(10 cores, 32 GB), release build, one thread. Sizes are MiB.

## Results

### Load: one zone set, every tag it draws, all held at once

| Game, level, zone set | BSPs | Tags | On disk | Parse | Walk refs | Peak RSS, all held | Peak RSS, decode and drop | Largest single-tag peak |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| CE `a10`, BSP 0 (`a10a`) | 1 | 1,278 | 116 | 19 ms | 12 ms | 195 | 99 | 63 (`reach_moa_statue_d` bitmap, 32 on disk) |
| CE `a10`, all BSPs | 9 | 1,349 | 227 | 66 ms | 39 ms | 494 | 164 | 63 |
| H2 `03a_oldmombasa`, BSP 0 | 1 | 3,732 | 527 | 176 ms | 89 ms | 1,207 | 426 | 163 (lightmap bitmaps, 81 on disk) |
| H2 `03a_oldmombasa`, all BSPs | 4 | 3,933 | 792 | 311 ms | 170 ms | 1,933 | 533 | 236 (cine intro lightmap) |
| H3 `040_voi`, default (`intro`) | 1 | 7,233 | 1,018 | 271 ms | 201 ms | 1,348 | 201 | 99 (`040_bsp_000` Lbsp, 53) |
| H3 `040_voi`, largest (`all`) | 8 | 7,514 | 1,496 | 345 ms | 607 ms | 1,856 | 241 | 99 |
| ODST `h100`, `set_l100` | 2 | 7,854 | 1,193 | 479 ms | 386 ms | 1,749 | 223 | 135 (`h100_050` sbsp, 59) |
| ODST `h100`, largest (`set_oni_cin`) | 3 | 7,934 | 1,189 | 476 ms | 375 ms | 1,689 | 209 | 106 |
| Reach `m50`, default (`set_panoptical_010_020`) | 5 | 9,626 | 2,898 | 695 ms | 484 ms | 4,105 | 753 | 327 (`spartans_ai` animation graph, 162) |
| Reach `m50`, largest (`all`) | 13 | 9,979 | 3,564 | 919 ms | 1,019 ms | 4,956 | 809 | 327 |
| H4 `m60_rescue`, default (`peak`) | 3 | 12,440 | 3,723 | 717 ms | 985 ms | 4,758 | 929 | 626 (`materials.material_shader_bank`, 299) |

Halo 4's largest zone set is `peak` itself: no `m60_rescue` zone set holds more
than three BSPs. Reading the files took a further 0.15–1.05 s a level with the
page cache warm (it varied run to run); a cold read of 1–3.7 GiB is slower.

### Load by category (default zone set; disk MiB / parse ms / held heap MiB)

| Category | CE | H2 | H3 | ODST | Reach | H4 |
| --- | --- | --- | --- | --- | --- | --- |
| scenario (+ resources, children) | 5: 2 / 0 / 3 | 16: 6 / 5 / 19 | 19: 17 / 8 / 22 | 21: 50 / 21 / 64 | 21: 22 / 9 / 28 | 13: 14 / 8 / 18 |
| structure (sbsp, lightmap, Lbsp, stli, prefabs, imposters) | 1: 11 / 7 / 27 | 2: 49 / 50 / 193 | 4: 90 / 17 / 88 | 8: 198 / 54 / 213 | 21: 289 / 123 / 358 | 898: 780 / 181 / 826 |
| shaders / materials | 199: 0 / 0 / 0 | 716: 20 / 3 / 24 | 1,250: 22 / 20 / 33 | 2,080: 75 / 50 / 97 | 2,819: 142 / 95 / 182 | 1,797: 59 / 30 / 74 |
| bitmaps | 347: 83 / 4 / 84 | 877: 298 / 14 / 299 | 1,526: 534 / 37 / 538 | 1,543: 459 / 31 / 463 | 2,237: 848 / 60 / 854 | 2,849: 1,857 / 110 / 1,865 |
| object definitions | 104: 0 / 0 / 1 | 264: 0 / 1 / 3 | 481: 6 / 7 / 9 | 508: 6 / 7 / 9 | 432: 9 / 11 / 13 | 559: 13 / 15 / 19 |
| models (render, collision, physics, animation) | 125: 18 / 6 / 29 | 770: 152 / 91 / 401 | 1,624: 309 / 120 / 387 | 1,602: 369 / 262 / 580 | 1,489: 1,554 / 350 / 1,755 | 1,840: 562 / 138 / 591 |
| effects, decals, lights, decorators | 422: 0 / 0 / 1 | 1,074: 3 / 12 / 33 | 2,248: 39 / 60 / 63 | 2,024: 35 / 54 / 56 | 2,137: 31 / 45 / 49 | 3,795: 85 / 130 / 132 |
| other | 75: 1 / 1 / 2 | 13: 0 / 0 / 0 | 81: 0 / 0 / 0 | 68: 1 / 1 / 1 | 470: 2 / 2 / 3 | 689: 353 / 106 / 396 |
| **total** | **1,278: 116 / 19 / 147** | **3,732: 527 / 176 / 973** | **7,233: 1,018 / 271 / 1,140** | **7,854: 1,193 / 479 / 1,483** | **9,626: 2,898 / 695 / 3,241** | **12,440: 3,723 / 717 / 3,919** |

Cells are `tags: disk / parse / held heap`. "Held heap" is the heap each tag
keeps after parsing, summed. By the path a tag was reached through, placed
objects bring most of the bytes: H3 723 of 1,018 MiB, ODST 605 of 1,193, Reach
1,410 of 2,898, H4 1,877 of 3,723; the structure path brings 208, 347, 527 and
1,199. Halo 4's "other" is almost all the one 299 MiB `material_shader_bank`.

Following every reference regardless of what draws (sound, AI, cinematics,
HUD included) reaches 3,053 / 9,722 / 16,259 / 14,592 / 17,002 / 23,508 tags
and 196 / 2,360 / 6,442 / 3,603 / 11,242 / 4,378 MiB (CE to H4); decoded and
dropped, that still peaks at 106–986 MiB RSS.

### Shader pipelines one level compiles (default zone set)

A pipeline is a distinct (template, entry point, vertex type): for Halo 3,
ODST and Reach the template is the render method definition and its resolved
option vector (the `shader_templates\_a_b_c…` name); for Halo 4 the
`material_shader`. "Core" is albedo plus the static-lighting entry each part
selects (plus water and single-pass where used); "+ shadow, dynamic" adds
`shadow_generate` and the dynamic light entry.

| Game | Structure parts / core | Objects parts / core | Level core | Level core keyed by tag | Level + shadow, dynamic | Cold, 1 thread (core / +) | Cold, 8 threads (core / +) |
| --- | --- | --- | ---: | ---: | ---: | --- | --- |
| H3 `intro` | 2,245 / 151 | 1,622 / 515 | **645** | 1,452 | 1,253 | 80 s / 155 s | 23 s / 44 s |
| ODST `set_l100` | 3,722 / 225 | 1,653 / 599 | **781** | 1,744 | 1,503 | 97 s / 186 s | 28 s / 53 s |
| Reach `set_panoptical_010_020` | 13,437 / 345 | 1,862 / 497 | **784** | 1,916 | 1,480 | 97 s / 184 s | 28 s / 52 s |
| H4 `peak` | 5,514 / 71 | 2,133 / 160 | **223** | 1,287 | 317 | 28 s / 39 s | 8 s / 11 s |
| H2 `03a`, BSP 0 | 66 shader tags | 330 shader tags | **76**–138 | 393 tags | — | 9–17 s | 3–5 s |
| CE `a10`, BSP 0 | 19 shader tags | 182 shader tags | **91**–281 | 190 tags | — | 11–35 s | 3–10 s |

Largest zone sets: H3 724 core / 1,396 with shadow and dynamic; ODST 776 /
1,496; Reach (13 BSPs) 897 / 1,663; H2 (4 BSPs) 93–165; CE (9 BSPs) 93–358.
Times are pipelines × 124 ms, and ÷ 3.5 for eight threads (3-wgpu-proof §4).

Entry mix (core, default zone sets):

| | albedo | static_per_pixel | static_per_vertex | static_sh / probe | vertex colour | other |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| H3 | 300 | 56 | 28 | 252 | 9 | |
| ODST | 358 | 68 | 42 | 309 | 4 | |
| Reach | 345 | 74 | 71 | 268 | 25 | water 1 |
| H4 | 94 | 15 (hybrid refinement) | 17 + 14 AO | 82 (static_probe) | 0 | water 1 |

Shader tags against templates: H3 576 render methods → 215 templates; ODST
727 → 257; Reach 759 → 256; H4 541 materials → 57 material shaders.

### Samplers (optional item)

Per used render method, the bitmap parameters its chosen options declare
(through the engine's `ResolvedRenderMethod`), and the distinct sampler states
among them (filter, address U, address V, anisotropy; each extern texture
counted as a state of its own).

| Game | Render methods | Textures declared: max / over 16 | Distinct states: max / over 16 | Commonest state count |
| --- | ---: | --- | --- | --- |
| H3 | 565 | 26 / 160 (28%) | 17 / 10 | 10 (163 methods) |
| ODST | 727 | 22 / 178 (24%) | 18 / 27 | 10–13 |
| Reach | 757 | 29 / 157 (21%) | 11 / 0 | 8 (507 methods) |

Halo 4 materials were not counted.

## Method

The tool is `todo/scenario-preview/measure/` (its own workspace, depending on
`blam-tags` at `/Users/camden/Source/blam-tags-objsim/blam-tags` by path).
Each run is one process. `runall.sh` and `runkeep.sh` in the scratch folder
hold the exact command lines; the JSON of every run was kept there.

- **Opening tags.** Halo 3 onwards: `TagFile::read_from_bytes`. Halo CE and
  Halo 2: `classic::read_classic_tag_file` with
  `TagLayout::from_json_shared(definitions/<game>/<group>.json)`, the group
  taken from the classic header (layout builds, 18–54 ms a level, are counted
  apart). A reference typed by a parent group (CE `shdr`, CE `mode` naming a
  `gbxmodel`) is found by its stem among the folder's files.
- **The closure.** Breadth first from the scenario over every `tag_reference`
  in structs, blocks and arrays (not resources), with these rules:
  - Zone set: the scenario's `zone sets[]` element (`default` = the first,
    `largest` = most `bsp zone flags` bits, or by name: ODST `set_l100`).
    Halo CE and Halo 2 have none: "default" is BSP 0, "largest" all BSPs.
  - In every scenario-group tag (scenario, child scenarios, `scenario_*_resource`)
    a root block element that references a structure BSP outside the zone set
    is not followed; a per-BSP layer resource whose `layer identifier` names
    such a BSP is dropped whole. In the scenario lightmap (`sLdT`), the per-BSP
    Lbsp lists keep only the zone set's indices.
  - A scenario or structure BSP referenced from anything but a scenario-group
    tag (a prefab excepted) is not followed: Halo 3's `pelican.model` names
    `030_outskirts.scenario`, which pulled a second level in.
  - Not followed because a static preview draws none of it: sound groups,
    dialogue, characters, styles, cinematics, HUD and UI, string lists, fonts,
    camera tracks, AI and squads, multiplayer and game-engine groups,
    `structure_design`, `structure_seams`, script sources.
- **Placed objects** are object-group tags referenced directly by a
  scenario-group tag: palettes and skies. They are not filtered by BSP
  membership (2-h3 §1.7 computes it from bounding spheres), so the object half
  of each zone set is the whole level's palette: an upper bound, and why the
  default and largest zone sets differ little.
- **Time.** `std::time::Instant` around `fs::read` (read), the engine's parse
  (parse) and the reference walk (walk), summed per category. Walk is real
  load work: it goes through the generic field API, and for Halo 4 it costs
  more than the parse.
- **Memory.** A counting global allocator gives each tag's heap peak during
  its parse and the heap it keeps; process peak RSS is `getrusage` /
  `/usr/bin/time -l`. "All held" keeps every parsed tag until the end;
  "decode and drop" frees each tag once its references are taken.
- **Pipelines.** For each zone-set BSP the Lbsp is checked as the game does
  (Halo 3 / ODST: import checksum, mesh count, both lightmap bitmaps; Reach:
  checksum, mesh count, bitmaps or per-vertex run-time data; Halo 4: checksum,
  per-pixel or per-vertex bitmap) and its `imported geometry` is used when
  valid. Every renderable part (`render method index` set, `part type` not 0
  or 5) of every cluster mesh and every instance mesh gets the entry its
  game's rule selects (1-h3 §2.3; 1-reach §2.3–2.5; 1-h4 §2.4, with Halo 4's
  prefab materials merged by group and name and its instances taken from the
  Lbsp records, whose count matched sbsp + prefab instances on all three
  BSPs). Halo 3 / ODST instances reach their mesh through
  `resource interface/raw_resources[0]/raw_items/instanced geometries definitions`.
  Objects: object → `model` → `render model`; every part of every mesh gets
  albedo and the object static entry (gen3: `static_prt_quadratic` narrowed
  by the mesh's PRT type and vertex-colour flag; Halo 4: `static_probe`).
  Halo 2: shader → `template` → `LODs[0]` passes; distinct `shader_pass` once
  (lower) or per pass layer × two vertex classes (upper). Halo CE: shader tags
  by group; `shader_environment` and `shader_model` pick fixed pixel sources
  by option (8 variants over the level), the transparent families compile per
  shader (83); the upper bound is tags × pass families of 4-ce-digest §4.

### What the counts leave out or overstate

- **Overstate:** a template that does not list an entry would fail to submit
  (1-h3 §2.3) and is still counted; every mesh of every placed render model is
  counted, all permutations included; objects come from the whole level's
  palettes; per-vertex lighting buffers are assumed to exist; Reach's
  single-pass entries for far instances are not counted (a preview can take
  one path).
- **Leave out:** decals, decorators, sky-only and explicit shaders (patchy
  fog, shadow apply, flares, post), transparent-pass variants beyond the entry
  rule, `dynamic_light_cinematic`, and blend or raster state variants (7 ms each
  cold, 3-wgpu-proof §4).
- **Unread:** some Halo 3 / ODST object meshes report no vertex type (shown as
  an empty name); 434 (H3), 252 (ODST), 374 (Reach), 991 (H4) referenced tags
  are not in the kits (mostly `render_method_template` names and old test
  content), and 22 Halo 4 references are `.hsc` script text files.
- **Samplers:** the declared parameters of the chosen options include ones a
  template's code may not sample, so the texture counts are upper bounds; the
  state counts depend on the rmop defaults the engine's walker applies.

## What it means for the plan's risks

**Memory.** The risk table's "7–14 times its size" no longer holds for the
engine as it is. Across these levels a tag's parse peaks at about twice its
file size (the file bytes plus the parsed copy) and keeps 1.0–1.6 times it.
Checked one tag at a time: Reach `condemned` sbsp, 184 MiB, peaks at 472 MiB
of heap and 492 MiB RSS, and today's `blam-tag-shell get … clusters` peaks at
492 MiB where 01 §A8 recorded 2.53 GiB; Halo 3 `s3d_edge` 161 MiB → 350 MiB
RSS; ODST `h100_030` 88 MiB → 202 MiB. Holding a whole zone set parsed costs
1.2–4.8 GiB (Reach `m50` with all 13 BSPs is the most, at 4.8 GiB), so on a
32 GB machine it fits, but it is not needed: decoding and dropping each tag
keeps peak RSS at 0.1–0.9 GiB, set by the largest single tag (Halo 4's 299 MiB
shader bank, Reach's 160 MiB animation graphs). The plan's "decode and drop"
stands, now as the cheap choice rather than the only one that fits. Bitmaps
are the bulk of every level (H4 1.8 GiB, Reach 0.85 GiB): their cost is GPU
upload and residency, which this does not measure, and an animation graph is
not drawn by a still preview at all (Reach's three biggest tags are graphs).

**Load time.** Parse plus reference walk is 0.03 s (CE) to 1.7 s (H4) on one
thread, warm. The walk through the generic field API is as large as the parse
(H4 985 ms against 717 ms), so a loader that reads the fields it needs instead
of walking every reference wins there. Disk reads of 1–3.7 GiB dominate a cold
load.

**Cold shader compiles.** One level needs about 650–800 core pipelines on the
Halo 3 path (H3, ODST, Reach), 1,250–1,500 with shadow and dynamic-light
entries; Halo 4 needs 223 / 317 because 541 materials share 57 material
shaders; Halo 2 and Halo CE under 100–360. Cold, that is 80–97 s on one thread
and 23–28 s on eight for the core set of a Halo 3-path level, 44–53 s on eight
with shadows and dynamic lights; Halo 4 8–11 s. The 2,800-pipeline estimate
behind "5.8 min / 1.6 min" was high by two to four times, but a first open is
still tens of seconds, so worker threads and a loading state stay required.
Three things cut it further: key pipelines by template, not by render method
(keyed by tag the same sets are 1,450–1,900, more than twice as many); compile
structure first (151–345 pipelines, 5–12 s on eight threads) and objects after,
since objects bring two thirds of the pipelines; and defer shadow and
dynamic-light entries until a light or shadow needs them. Placement filtering
by BSP membership would trim the object share for small zone sets.

**Samplers on Metal.** Grouped by state, Reach's materials fit 16 (at most 11
states). Halo 3 and ODST mostly fit (commonest 10–13) but 10 and 27 materials
need 17–18, so the renderer needs a fallback there (merge states that differ
only in anisotropy, or bind the extern textures with a shared state). The
texture count is the tighter limit: a quarter of the materials declare more
than 16 textures (max 22–29), so per-stage texture limits on wgpu's Metal
backend need checking against these counts, after narrowing them to what each
template's code samples.

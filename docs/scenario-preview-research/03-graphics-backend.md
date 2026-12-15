# 03 — Graphics backend: OpenGL through glow, or wgpu (2026-12-09)

Facts for choosing what a level-drawing preview stands on: (A) OpenGL as eframe's
glow backend gives it, (B) eframe's wgpu backend (Metal / DX12 / Vulkan). No
recommendation is made here. Read-only: no repo file was changed, no repo build
or test was run. Tree read: `742bf452` (main).

**Marks.** `[source]` read in a crate or the repo, with file:line. `[measured]`
run on this machine for this report (Apple M5, macOS 27.2.1; scripts and outputs
under `/private/tmp/claude-501/s/040677744439/scratchpad/r0-backend/`).
`[web]` from a page, named. `[spec]` OpenGL core-version history, from the
Khronos specifications as I know them, not re-read for this report.
`[inferred]` reasoned from the above.

**Versions.** `Cargo.lock`: eframe / egui / egui_glow / egui-wgpu 0.37.0 (fork
`ce0307b6`), glow 0.17.0, wgpu / wgpu-core / wgpu-hal / naga 30.0.0, wgpu-types
30.0.1, winit 0.30.13, glutin 0.32.3. Crate paths below are under
`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`; the fork is at
`~/.cargo/git/checkouts/egui-58f83bead396a1c4/ce0307b/` (`/Users/camden/Source/egui`
does not exist). The naga command-line tool used for the tests is 30.0.2; the
wgpu test program was built against the repo's own lock (wgpu 30.0.0, naga 30.0.0).

Paths without a prefix are under `src/app/model_preview/`.

## 0. Decisive facts

| # | Fact | Mark |
| --- | --- | --- |
| 1 | The games' translated shaders reach wgpu **as GLSL**, through naga's GLSL front end, after a mechanical rewrite. 2,441 of 2,464 real stages (99.1%) of the current translator's output pass naga's front end, validator and its WGSL, MSL, HLSL and SPIR-V writers once rewritten; all 2,441 SPIR-V modules pass `spirv-val`. The one class left (23 stages) is a non-void function that can end without `return` | [measured] §3.3.6 |
| 2 | On this Mac **1,151 of 1,196 rewritten passes (96.2%) became real Metal render pipelines** through wgpu 30, with no panic. Refused: the 23 above, 15 `static_per_pixel` passes whose fragment input the emitter names differently from the vertex output (`TEXCOORDn_centroid`), 7 that use more than 16 samplers in the fragment stage. Nothing was drawn | [measured] §3.3.7 |
| 3 | Compiling is the cost. Cold, those 1,151 pipelines took **149 s** on one thread (about 0.3 s when both stages are new); a second pipeline of the same shaders with another blend state, 6.6 ms median; the whole set in a later process, **0.82 s** (Metal's own cache, [inferred]). naga's share is about 2 ms a pass | [measured] §3.3.7 |
| 4 | naga's GLSL front end takes `#version 440/450/460 core` only, no combined samplers as declared types, no loose uniform without `layout(binding)`, no `bool` in a uniform, no buffer textures, no `gl_VertexID`, no `textureGather`, `modf`, `frexp`, `matrixCompMult` | [source] [measured] §3.3.2 |
| 5 | naga 30's **SPIR-V writer panics** on an `out`/`inout` argument that is a member, element or component (`f(s.a)`), from GLSL or from WGSL. 1,346 of 2,464 corpus stages hit it; copying such arguments through a local (what HLSL's copy-in copy-out means) clears every one | [measured] §3.3.2 |
| 6 | naga has no HLSL front end (front ends: GLSL, SPIR-V, WGSL). wgpu also takes a `naga::Module` built in code, and per-backend passthrough source (HLSL on DX12, MSL on Metal, SPIR-V on Vulkan) | [source] §3.3.1 |
| 7 | wgpu and naga have **no tessellation and no geometry stage**. GL 4.1 on macOS has both | [source] [measured] |
| 8 | wgpu occlusion queries are **boolean** on every backend; the preview's lens flares count samples | [source] §3.2 |
| 9 | Apple's GL here is "4.1 Metal - 91.7" with 43 extensions: **no BC6H/BC7 upload**, no `glClipControl`, no multi-draw indirect, no base instance, no compute, no storage buffers, no `KHR_debug`, 16 texture units per stage, 16 vertex attributes, 0 program binary formats. BC1–BC5, float targets, 32-bit float depth, UBOs (64 KiB), sampler objects, timer queries, tessellation: yes | [measured] §2.1 |
| 10 | The preview's GL is not behind a layer: 99 files (34,338 lines) call glow; the toolkit (`gl/`) holds 14% of the 1,535 call sites. State is imperative (`PassState`: "the calls a hand-off makes, in the order it makes them") | [source] §1.2 |
| 11 | Outside the preview the app touches GL in three places (`startup.rs:98-101`, `shell/frame/mod.rs:22`, `tests/shots.rs`); the egui fork's one commit (55 lines of `glow_integration.rs`) exists only for GL | [source] §3.7 |
| 12 | The HLSL emitter has no IR between its typed tree and GLSL text (2,521 code lines, 227 `format!`); `gen3/shaders/pass.rs` then patches that text by exact-string anchors. Emitting Vulkan-flavoured GLSL is about ten emission sites; emitting WGSL or naga IR is a new back end | [source] §1.5 |

## 1. What the current code depends on

### 1.1 Hand-written GLSL

`find src -name '*.vert' -o -name '*.frag' -o -name '*.glsl'`: **42 files, 1,408
lines** (26 `.frag` 1,070 lines, 11 `.vert` 278, 5 `.glsl` 60), all under
`model_preview`, all read by `include_str!` (43 sites). [source]

| Area | Files | Lines | What | Largest |
| --- | --- | --- | --- | --- |
| `renderer/shaders` | 5 | 263 | Shared Solid/Textured/Wireframe program, snapshot helpers and matte | `model.frag` 118, `model.vert` 93 |
| `particles/shaders`, `particles/cheap/shaders` | 4 | 230 | Particle and cheap-particle sprites | `particle.frag` 180 |
| `h3/shaders` | 5 | 208 | Bloom, composite, shadow apply, suck, VISR | `vision.frag` 53 |
| `h4/shaders`, `h4/holograms/shaders`, `h4/materials/shaders` | 7 | 188 | Bloom, composite, shadow apply/blur, window copy, screen quad | `bloom.frag` 60 |
| `reach/shaders` | 3 | 178 | Bloom, composite, shadow apply | `shadow_apply.frag` 93 |
| `dx9/stage/shaders`, `dx9/passes/shaders` | 5 | 102 | CE/H2 vertex stage skeleton, shadow mask, PRT pieces | `stage.vert` 76 |
| `ce/draw/shaders` | 2 | 69 | CE effect sprites | `effect.frag` 53 |
| `gen3/pipeline/shaders`, `gen3/shaders` | 4 | 62 | Blur, camo bloom, distortion, screen quad | `blur.frag` 31 |
| `common/shaders` | 2 | 55 | Lens flare | `flare.frag` 42 |
| `h2/shaders` | 3 | 44 | Bloom, gel mask | `bloom.frag` 31 |
| `gl/shaders` | 2 | 9 | Composite quad, `view_depth` | — |

All are utility passes; none is large. Eight are templates filled by
`gl/glsl.rs:19-48` `fill` (`${version}`, `${attribute}`, `${varying_in}`,
`${sample}`, …: 50 placeholders), which is how `model.vert/.frag` exist in five
dialects (§1.3).

Constructs in those 42 files (count of files / hits, by `grep`): combined
`uniform sampler*` 27 / 59; other loose uniforms 25 / 151; `uniform bool` 4 / 13;
`gl_FragCoord` 21 / 33; `texelFetch` 11 / 19; `textureSize` 11 / 13;
`gl_VertexID` 4 / 8; `discard` 7 / 13; `layout(location` 5 / 21; `sampler3D` 2;
`sampler2DArray` 1; `gl_FragDepth` 1; `mod(` 1; none of `inverse`, `transpose`,
`textureGather`, `textureGrad`, derivatives, `switch`, `samplerBuffer`,
`samplerCube`, shadow samplers, `gl_PointSize`. [source]

**Inline GLSL in Rust.** 16 `.rs` files hold a `#version` string (14 outside
tests). The generators are `dx9/stage/source.rs` (239 lines, assembles each
CE/H2 vertex stage), `gen3/shaders/pass.rs` (455 lines, patches translated
source), `h2/shader/decorator_stage.rs` (215), `gl/chain.rs` (397) and
`gl/screen.rs` (85) (full-screen passes), `decorators/stipple.rs`,
`decorators/halo_ce/shading.rs`, `ce/shaders/special.rs`, and the translators
(§1.5). A keyword count over string-bearing lines of non-test code finds
roughly 150–350 lines of GLSL in Rust literals; the count is a heuristic, not
a parse. [source] [inferred]

Version strings in `src` (all occurrences, tests included): `#version 410 core`
30, `#version 410` 22, `#version 330` 19, `#version 330 core` 6, `#version 100`
3, `#version 120` 2, `#version 140` 2, `#version 300 es` 1. [source]

### 1.2 Where raw GL is called

`glow::` appears in **101 files** of `src` (2,384 occurrences): 99 in
`model_preview` (of its 495), 2 outside (`src/app/shell/frame/mod.rs`,
`src/app/tests/shots.rs`); none in `src/core`. GL call sites (`gl.<fn>(`,
`cx.gl.<fn>(`): **1,535–1,556** over **133 distinct entry points**. [source]

| Directory | `.rs` files | Lines | Files using `glow::` | Lines in those | `glow::` | GL call sites |
| --- | --- | --- | --- | --- | --- | --- |
| `gl/` (toolkit) | 17 | 3,520 | 14 | 3,208 | 453 | 208 |
| `renderer/` | 7 | 3,939 | 6 | 3,802 | 272 | 279 |
| `gen3/` | 54 | 16,574 | 17 | 6,791 | 421 | 246 |
| `h4/` | 53 | 13,294 | 14 | 4,226 | 325 | 239 |
| `particles/` | 20 | 10,938 | 2 | 556 | 87 | 94 |
| `decorators/` | 25 | 6,557 | 4 | 1,671 | 91 | 90 |
| `harness/` | 10 | 4,348 | 7 | 3,945 | 161 | 85 |
| `dx9/` | 23 | 3,909 | 6 | 1,765 | 164 | 67 |
| `common/` | 26 | 6,087 | 3 | 1,017 | 103 | 56 |
| `ce/` | 64 | 18,833 | 7 | 1,789 | 81 | 48 |
| `h3/` | 16 | 3,466 | 5 | 1,022 | 65 | 46 |
| `h2/` | 33 | 10,258 | 5 | 1,472 | 68 | 40 |
| `reach/` | 19 | 3,827 | 6 | 1,276 | 37 | 27 |
| `tests/` | 5 | 2,177 | 2 | 927 | 29 | 10 |
| `viewport/` | 8 | 3,509 | 1 | — | 1 | 0 |
| animation, antennas, campaign_evolved, cloth, effects, frame, functions, gates, load, materials, panel, weapons | 108 | 38,649 | 0 | — | 0 | 0 |

- **Not concentrated.** `gl/` is 208 of 1,535 call sites (14%); `gl/` +
  `renderer/` 32%. Every game module calls glow directly (`gen3` 246, `h4` 239).
  99 files, **34,338 lines**, name `glow::`. [source]
- **What the toolkit is.** `gl/mod.rs:1-12`: "objects that clean up after
  themselves": `link.rs` (compile + link), `program.rs` (uniform locations
  looked up by name once), `target.rs` (620 lines, framebuffers), `texture.rs`
  (519), `upload.rs`, `chain.rs` (blur chains), `pass_state.rs`, `scope.rs`,
  `occlusion.rs`, `query.rs`, `blit.rs`, `buffer.rs`, `current.rs`. It wraps
  objects, not the API: `FrameCx` hands each game `gl: &glow::Context`
  (`renderer/game.rs:13-19`). [source]
- **State is imperative.** `gl/pass_state.rs:1-28`: a `PassState` is a list of
  `StateCall`s (`Enable`, `BlendFunc`, `DepthMask`, `UseProgram`, `BindTexture`,
  `Uniform1i`, …) "in the order it makes them"; it is used in 22 files
  (`dx9/draw.rs` 15, `h2/bloom.rs` 9, `common/sprites.rs` 9,
  `gen3/pipeline/blend.rs` 8, …). No value in the code names a draw's whole
  blend/depth/cull/target state. [source]
- **Uniforms by name.** 78 `get_uniform_location` sites; 263 `uniform_*` call
  sites; no uniform block anywhere (`bind_buffer_range`, `bind_buffer_base`,
  `uniform_block_binding`, `get_uniform_block_index`: 0 uses). [source]

Most-called entry points: `bind_texture` 90, `bind_framebuffer` 88,
`get_uniform_location` 78, `disable` 73, `enable` 64, `bind_vertex_array` 63,
`uniform_1_i32` 61, `uniform_1_f32` 49, `active_texture` 47,
`uniform_4_f32_slice` 43, `color_mask` 40, `use_program` 39, `depth_mask` 37,
`draw_arrays` 36. `draw_elements` 4, `draw_arrays_instanced` 3. [source]

### 1.3 GL features used, and the minimum asked for

| Feature | Used? | Where / count |
| --- | --- | --- |
| Multiple render targets | Yes, 2 | `draw_buffers` 2, `COLOR_ATTACHMENT1` 2, `color_mask_draw_buffer` 2; gen3 albedo + normal (`gen3/pipeline/targets.rs`); the corpus never declares a third output (§3.3.6) |
| Float / half-float targets | Yes | `RGBA16F` 8, `RG16F`, `RGBA32F`, `RG32F` |
| sRGB targets, sRGB write toggle | Yes | `SRGB8_ALPHA8` 10, `FRAMEBUFFER_SRGB` 13 enable/disable |
| Signed, integer textures | Yes | `RGBA8_SNORM`, `R32UI` |
| Instancing | Yes | `draw_arrays_instanced` 3 (`decorators/gpu.rs:459`, `h4/effects/gl.rs:537`), `vertex_attrib_divisor` 1 |
| Occlusion queries, **sample counts** | Yes | `SAMPLES_PASSED` (`common/sprite_gl.rs:128`, `h4/flares/pass.rs:171`), `gl/occlusion.rs`, `gl/query.rs:5` |
| Buffer textures | Yes | `TEXTURE_BUFFER` 11, `tex_buffer` 1 (`renderer/slot.rs`, `decorators/gpu.rs`, `h4/effects/gl.rs`) |
| 2D array textures | Yes | `TEXTURE_2D_ARRAY` 20, `tex_image_3d` 4 |
| 3D textures | Yes | `TEXTURE_3D` 19 |
| Cube maps, seamless | Yes | `TEXTURE_CUBE_MAP` 18, `TEXTURE_CUBE_MAP_SEAMLESS` 1 |
| 1D textures | Yes | `gl/texture.rs:224`, `gen3/pipeline/stages.rs:546` |
| `glPolygonMode(LINE)` | Yes | `polygon_mode` 10 (wireframe, overlays) |
| Stencil | Yes | `STENCIL_TEST` 12, `stencil_func` 7, `stencil_op` 6, `stencil_mask` 4, `DEPTH24_STENCIL8` |
| `invariant gl_Position` | Yes | spliced into every gen3 vertex stage (`gen3/shaders/pass.rs:156-158`) |
| Integer vertex attributes | Yes, 1 | `vertex_attrib_pointer_i32` 1; the main vertex keeps skinning as floats for GLSL 100 (`data.rs:123`, `renderer/program.rs:134`) |
| `glGetError` | Yes | 4 sites; drained before and after each paint (`renderer/mod.rs:85-102`, `:153`, `:163`) |
| Blits, copies, read-back | Yes | `blit_framebuffer` 7, `copy_tex_image_2d` 1, `copy_tex_sub_image_2d` 1, `read_pixels` 5 |
| `glGenerateMipmap` | Yes | `gl/texture.rs:271`, `h4/effects/gl.rs:666` |
| Blend equations MIN/MAX/REVERSE_SUBTRACT, constant colour, `SRC_ALPHA_SATURATE` | Yes | `MIN` 4, `MAX` 4, `FUNC_REVERSE_SUBTRACT` 4, `blend_color` 3 |
| Anisotropy, border colour, mirrored repeat | Yes | `TEXTURE_MAX_ANISOTROPY` 1, `CLAMP_TO_BORDER` 1, `MIRRORED_REPEAT` 2 |
| Line width | Only `1.0` | `renderer/core.rs:403,514,581,661` |
| Uniform buffers, sampler objects, compressed uploads, `glTexStorage`, indirect or base-vertex draws, timer queries, debug callbacks, compute, tessellation, geometry shaders, MSAA | **No** | 0 uses of `bind_buffer_range`, `create_sampler`, `compressed_tex_image_*`, `tex_storage_*`, `draw_elements_indirect_offset`, `draw_elements_base_vertex`, `query_counter`, `debug_message_callback`, `dispatch_compute`, `patch_parameter_i32`; `NativeOptions.multisampling` unset |

**Minimum asked for.** Three tiers, decided at `RenderCore::new`
(`renderer/core.rs:173-213`): [source]

| Tier | Needs | Where |
| --- | --- | --- |
| Shared program (Solid / Textured / Wireframe) | Whatever dialect `egui_glow::ShaderVersion::get` names: GLSL 100, 120, 140, 300 es or 330 | `core.rs:174-182`; `renderer/program.rs:43-98` (the non-`modern` branch writes `attribute` / `varying` / `gl_FragColor` / `texture2D`) |
| CE and H2 passes (`#version 330`) | Desktop GL ≥ 3.3 | `pass_context_supported`, `renderer/program.rs:215-217`; `PASS_GLSL_VERSION`, `dx9/passes/pass.rs:400` |
| H3 / ODST / Reach / H4 passes (`#version 410 core`) | Desktop GL ≥ 4.1 | `gen3_supported`, `core.rs:205`; `src/core/hlsl/emit.rs:333` |

The fork's one commit asks WGL/GLX/EGL for 4.6 core, then each 4.x down to
4.0, before eframe's own attempts ("NVIDIA on Windows gives 3.3 … on an RTX
3060 that supports 4.6"); CGL ignores the version. [source: fork `ce0307b6`,
`crates/eframe/src/native/glow_integration.rs`, 44 insertions, 11 deletions]

**Is the GLES / GLSL 100 fallback alive?** Yes, for the shared program only:
its source is still built for every dialect and tests pin each
(`renderer/program.rs:262-270`, `:298-299`, `:463-465`); `docs/decorator-preview-plan.md:136`
relies on it ("the shared path falls back to GLSL 1.20"). No game pass runs
below 3.3. Nothing in the preview is built for WebGL. [source]

### 1.4 The headless harness and the gates

| Piece | Binds to | Where |
| --- | --- | --- |
| macOS context | **CGL by FFI**: `CGLChoosePixelFormat` (profile `0x4100`, colour 24, depth 24), `CGLCreateContext`, entry points by `dlsym(RTLD_DEFAULT)` into `glow::Context::from_loader_function` | `harness/gl.rs:7-18`, `:65-96` |
| Windows context | **WGL by FFI** on a hidden window (`CreateWindowExW`, `ChoosePixelFormat`, `wglCreateContext`, `wglGetProcAddress`); "records no GL calls; the gates that read them run on macOS" | `harness/gl_win.rs:1-60` |
| Linux | No harness: both modules are `cfg(target_os = "macos")` / `cfg(windows)` | `harness/mod.rs:5-12` |
| G-calls | Shims over 24 GL entry points (`glBindTexture`, `glBlendFunc`, `glDrawElements`, `glUseProgram`, `glUniform1i`, …) logging each call; `glFinish` after every draw because "Apple's GL-on-Metal driver otherwise lets a frame's picture depend on how its work was scheduled" | `harness/gl.rs:83-96`, `:108`, `:283-291` |
| G-gl | `glIsEnabled` / `glGetIntegerv` of blend, depth, cull, scissor, stencil, sRGB, polygon offset state after a paint | `harness/gl_state.rs:1-40` |
| Feedback-loop check | A draw sampling a texture attached to its own framebuffer, found in the call log | `harness/gl.rs:99-104` |
| G-px | Pixel hash of `shoot`'s `RGBA8` read-back through the real `ModelGlRenderer::paint` | `harness/shot.rs`, `gates/pixels.rs` |
| `glslangValidator` | Tests compile and link GLSL offline when the tool is on `PATH` | `gl/glslang.rs` |
| `BABOON_SHADER_DUMP` | Every source `link` compiles, written by hash, to diff GLSL text across a change | `gl/glsl.rs:50-74`, `gl/link.rs:40-41` |
| App-level shots | `egui_glow::Painter` on the headless context | `src/app/tests/shots.rs:11-86` |

Scale: 1,316 `#[test]` under `model_preview`; `headless_gl` named in 21 files,
60 call sites; `shoot(` 36 call sites. CI runs `cargo test --locked
--all-targets` on `ubuntu-latest`, `macos-latest`, `windows-latest`
(`.github/workflows/ci.yml:22,58`). [source]

### 1.5 The translators' GLSL back ends

| | `src/core/hlsl` (H3, ODST, Reach, H4) | `src/core/shader_translate` (CE, H2) |
| --- | --- | --- |
| Size | `emit.rs` 3,124 (code to line 2,521), `parse.rs` 1,233, `pre.rs` 757 | `ce.rs` 1,040, `h2.rs` 503, `mod.rs` 299 |
| Shape | Preprocess → parse → **typed tree walk straight to GLSL text**. A value is `Code { text: String, ty: Type, flat }` (`emit.rs:80-86`); 87 functions, 227 `format!` in the code part; no IR between tree and text | **Text rewriting**: "the statement rewriting that turns HLSL lines into GLSL" (`mod.rs:1-6`), over helper overloads (`to1`…`to4`, `saturate`, `clip`, `DX11_tex2D(sampler2D s, …)`, `mod.rs:45-76`); CE maps registers with `#define name cN.swizzle` (`ce.rs:771`) |
| Version line | `"#version 410 core\n"` (`emit.rs:333`) | Passed in; `"#version 330\n"` (`dx9/passes/pass.rs:400`) |
| What it reports | `Translated { source, uniforms: Vec<(String, Type)>, textures: Vec<(String, TextureKind)>, attributes }` (`emit.rs:31-45`) | `glsl`, `constants`, `samplers: Vec<SamplerBinding { slot, kind }>` (`h2.rs:36`, `ce.rs:34`) |
| Stages | Vertex and pixel (`emit.rs:17-21`) | Pixel only; vertex stages are hand-written (`dx9/stage/`) |

**What the HLSL emitter leans on** (each a place the output is GLSL-specific): [source]

| Construct | Where | Note |
| --- | --- | --- |
| Loose `uniform T name;`, one per global | `emit.rs:649` | Set by name per draw (`gen3/pipeline/stages.rs:342-492` matches each name as a string) |
| `uniform bool` | via `glsl_base`, `emit.rs:155` | 3,641 in the corpus |
| Combined samplers `sampler1D/2D/2DArray/3D/Cube` as uniforms **and as function parameters** | `emit.rs:142-151`, `:619`, `:1038-1057` | HLSL's `{sampler, texture}` pair structs collapse to the texture (`:599-611`); a `sampler` argument is dropped (`:1045-1048`, `:2091-2094`), "state lives on the texture" |
| Buffer textures `usamplerBuffer` + `texelFetch(b, i).r` for `StructuredBuffer` / `ByteAddressBuffer`; the loader takes the buffer **as a parameter** | `emit.rs:186`, `:629`, `:2012-2075` | 61 corpus stages |
| `texture`, `textureLod`, `textureGrad`, `*Offset`, `texelFetch(t, p, lod)`, `textureSize`, `textureGather(Offset)` | `emit.rs:1972`, `:2125-2140`, `:2160`, `:2186-2190`, `:2215` | `SampleCmp` is spelled as a manual compare (`:2167-2170`), no shadow sampler |
| `gl_FragCoord` (as `vec4(xyz, 1/w)` and `floor(xy)`), `gl_FrontFacing`, `gl_VertexID`, `gl_InstanceID`, `gl_Position`, `gl_FragDepth` | `emit.rs:2335-2342`, `:2404`, `:2408` | |
| MRT `layout(location = N) out vec4 o_targetN` | `emit.rs:2418` | The only `layout` it writes |
| Attributes `in T a_SEMANTIC;` and varyings `in/out T v_SEMANTIC;` **without locations** | `emit.rs:2353`, `:2360`, `:2413` | Bound by name: `glBindAttribLocation` (`gl/link.rs:52-54`, `renderer/program.rs:173-210`); varyings matched by name at link |
| `flat` / `noperspective` / `centroid` | `emit.rs:2454-2464` | Integer varyings forced `flat` |
| `out` / `inout` parameters; shape-changing ones already go through a temporary | `emit.rs:1050-1056`, `:1699-1722` | 32,957 in the corpus |
| Expression forms: `?:`, comma, assignment and `++` as expressions, `mix(a, b, bvec)`, `bvecN(min(ivecN, ivecN))`, `equal`/`lessThan`…, array and struct constructors, `matRxC`, `matrixCompMult`, `roundEven`, `modf`, `frexp`, bit casts | `emit.rs:1362-1412`, `:1436-1501`, `:1754-1975` | Function overloading only in its own helpers (`hlsl_fmod`, `hlsl_clip`, `hlsl_f16tof32`, `:48-70`); user functions are renamed `f{index}_{name}` (`:1020`) |
| Statements: `for`, `while`, `do … while`, `switch` with fall-through, `discard`, hoisted temporaries | `emit.rs:1096-1278` | A `do … while` is written as such only when it carries no hoist (`:1213-1233`) |
| Mutable globals initialised in `hlsl_init_globals()` called from `main` | `emit.rs:637-680`, `:347-351`, `:2250` | |
| Nested arrays stored flat, "GLSL 4.10 has no arrays of arrays" | `emit.rs:191-222` | |

**How separable is the back end?** [source] [inferred]

- **To Vulkan-flavoured GLSL** (450, explicit locations, a uniform block, split
  samplers): separable. It is the declaration and interface sites above
  (`emit.rs:333`, `:619`, `:629`, `:649`, `:2341-2342`, `:2353`, `:2360`,
  `:2413`, the sampler parameters at `:1045-1057`, the sampling calls at
  `:1972`–`:2215`), plus four statement-level changes (§3.3.5). A 408-line
  script outside the emitter already does all of it to the finished text
  (§3.3.6).
- **To WGSL or to naga IR**: a new back end. Typing, HLSL conversion rules and
  GLSL spelling are one pass; `Code.text` is GLSL. WGSL has no `?:`, no comma
  or assignment expressions, no `++` in expressions, no `out` parameters
  (pointers instead), no swizzle assignment, no `do … while`, no fall-through.
- **Downstream anchors.** `gen3/shaders/pass.rs:52-238` rewrites the emitted
  text by exact strings (`"void main() {"`, `"out vec{n} name;"`, `Nodes[…]`,
  a Reach binormal line, a shadow-mask `texelFetch`). They survive a move to
  GLSL 450 if those lines keep their spelling; they do not survive another
  language.
- **Translation tests and dumps** read GLSL text: `glslangValidator` checks
  (`gl/glslang.rs`), `BABOON_SHADER_DUMP`, the sweeps (`harness/sweeps.rs`).

## 2. OpenGL going forward (option A)

### 2.1 Capability by capability

Column 2 is **measured on this Mac** through a headless CGL 4.1 core context
(`probe/glcaps.py`, output `probe/glcaps.txt`): `VERSION "4.1 Metal - 91.7"`,
`RENDERER "Apple M5"`, GLSL 4.10, 43 extensions. It was not measured on an
Intel or AMD Mac. Column 3 is the core version that adds the capability.

| Capability | GL 4.1 core, macOS (measured) | Windows / Linux GL 4.5–4.6 [spec] |
| --- | --- | --- |
| Uniform buffer objects | Yes (core 3.1). `MAX_UNIFORM_BLOCK_SIZE` 65,536; 16 blocks per stage; 80 bindings; offset alignment 256 | Same model |
| Loose uniforms | `MAX_VERTEX_UNIFORM_VECTORS` 1,024, fragment 1,024. The H3 vertex stages already declare `Nodes[771]` plus their own (≈ 790 `vec4`) | Usually larger; driver-dependent |
| Instanced draws | Yes (`glVertexAttribDivisor`, `glDrawElementsInstancedBaseVertex` present) | Yes |
| Base vertex | Yes (`glDrawElementsBaseVertex` present) | Yes (3.2) |
| **Base instance** | **No** (`glDrawElementsInstancedBaseVertexBaseInstance` absent) | 4.2 |
| Draw indirect (one draw) | Yes (`GL_ARB_draw_indirect`) | 4.0 |
| **Multi-draw indirect** | **No** (`glMultiDrawElementsIndirect` absent) | 4.3; with a count buffer 4.6 |
| Texture arrays | Yes; `MAX_ARRAY_TEXTURE_LAYERS` 2,048; a BC3 array uploaded | 3.0 |
| Cube map arrays | Yes (`GL_ARB_texture_cube_map_array`) | 4.0 |
| BC1–BC3 (S3TC) | Yes (`GL_EXT_texture_compression_s3tc`; DXT1/3/5 and sRGB DXT1/5 uploaded without error) | Extension everywhere, never core |
| BC4/BC5 (RGTC) | Yes (RGTC1, RGTC2, signed RGTC2 uploaded) | 3.0 |
| **BC6H / BC7 (BPTC)** | **No**: all four BPTC formats give `GL_INVALID_ENUM`; `GL_ARB_texture_compression_bptc` not listed; `COMPRESSED_TEXTURE_FORMATS` = 3 | 4.2 |
| Float / half-float textures and targets | Yes: `RGBA16F`, `RGBA32F`, `R11F_G11F_B10F`, `RG16F`, `R32F`, `RGB10_A2`, `RGBA16`, `RGBA8_SNORM` framebuffer-complete; `RGB9_E5` texture only | 3.0 |
| sRGB textures and targets | Yes (`SRGB8_ALPHA8` complete) | 2.1 / 3.0 |
| 32-bit float depth | Yes (`DEPTH_COMPONENT32F`, `DEPTH32F_STENCIL8` complete) | 3.0 |
| **`ARB_clip_control`** (0..1 clip depth, what makes reversed-Z pay) | **No** (`glClipControl` absent). Clip z stays −1..1 | 4.5 |
| Compute shaders | **No** (`glDispatchCompute` absent) | 4.3 |
| Shader storage buffers, image load/store | **No** (`glShaderStorageBlockBinding`, `glBindImageTexture` absent) | 4.3 / 4.2 |
| Tessellation shaders | Yes (`GL_ARB_tessellation_shader`; `MAX_PATCH_VERTICES` 32, `MAX_TESS_GEN_LEVEL` 64) | 4.0 |
| Geometry shaders | Yes (`MAX_GEOMETRY_OUTPUT_VERTICES` 1,024) | 3.2 |
| Persistent mapped buffers | **No** (`glBufferStorage` absent); `glMapBufferRange` present | 4.4 |
| Immutable texture storage | Yes (`GL_ARB_texture_storage`) | 4.2 |
| Timer queries | Yes (`GL_ARB_timer_query`, `glQueryCounter` present) | 3.3 |
| Occlusion queries with sample counts | Yes (in use) | 1.5 |
| Sampler objects | Yes (`GL_ARB_sampler_objects`) | 3.3 |
| Debug output | **No `KHR_debug`** (`glDebugMessageCallback`, `glObjectLabel` absent); only `GL_EXT_debug_label`, `GL_EXT_debug_marker` | 4.3 |
| Anisotropic filtering | Yes, 16× (`GL_EXT_texture_filter_anisotropic`) | Extension; core 4.6 |
| Texture units | **16 per stage**, 80 combined | Minimum 16 per stage; drivers commonly give 32 |
| Vertex attributes | 16 | Minimum 16 |
| Draw buffers | 8 | Minimum 8 |
| Texture sizes | 2D 16,384; 3D 2,048; cube 16,384; buffer texture 268,435,456 texels | Driver-dependent |
| Program binaries | `NUM_PROGRAM_BINARY_FORMATS` **0**: no saved programs | Usually ≥ 1 |
| Buffer textures | Yes (in use) | 3.1 |

Two corpus facts against those limits: 25 fragment stages declare more than 16
samplers (H4 up to 20, Reach 17), above Apple GL's 16 units per stage; H3 and
ODST vertex stages declare 16 attributes, the limit. [measured] §3.3.4

### 2.2 Risks of GL on macOS

| Risk | Evidence |
| --- | --- |
| Deprecated since macOS 10.14 (2018), kept "for compatibility purposes"; Apple's guidance is to move to Metal. No removal date is stated | [web] Apple, macOS Mojave 10.14 release notes (`developer.apple.com/documentation/macos-release-notes/macos-mojave-10_14-release-notes`); Apple's OpenGL programming guide is now a "Retired Document" |
| Frozen at 4.1; it is a layer over Metal ("4.1 Metal - 91.7") | [measured] |
| Pictures depended on scheduling until every draw was followed by `glFinish`: "Halo 4's storm lich came out in up to five variants in five processes" | [source] `harness/gl.rs:283-291` |
| Every declared sampler must have a loadable texture at each draw, read or not: "unit 0 GLD_TEXTURE_INDEX_2D is unloadable" | [source] `renderer/core.rs:864-870`, `h4/bloom.rs:170-173`, `particles/gl.rs:211-214` |
| A float target may come back wider than asked ("CI's macOS GPU gives RGBA32F") | [source] `gen3/pipeline/targets.rs:261-264` |
| Constant budget: "Beside the bone palette, twice this is more than a driver links" (H2 PRT registers) | [source] `h2/prt.rs:36-38`; 1,024 uniform vectors measured |
| Unused attributes and uniforms are dropped and renumbered "as the driver likes" | [source] `renderer/program.rs:125-128`, `:148-151`, `renderer/core.rs:244-246` |
| No error callback: the preview polls `glGetError` around each paint | [source] `renderer/mod.rs:85-102`; no `KHR_debug` measured |
| Windows asked for 3.3 until the fork | [source] `Cargo.toml` `[patch.crates-io]` comment; fork commit message |

What a level renderer cannot get from GL on macOS, from §2.1: BC6H/BC7 uploads
(HDR lightmaps and BC7 bitmaps must be decoded on the CPU to `RGBA16F` /
`RGBA8`), multi-draw indirect, base instance, compute (GPU particles and
culling stay on the CPU or in vertex shaders), storage buffers, 0..1 clip
depth, more than 16 textures in a stage.

### 2.3 A dual path (4.1 baseline + opportunistic 4.5) through glow

| Question | Fact |
| --- | --- |
| Can the app tell what it has? | Yes: `HasContext::version()` and `supported_extensions()` (`glow-0.17.0/src/lib.rs:156,160`); the preview already branches on the version (`renderer/core.rs:197-213`) |
| Does glow 0.17 wrap the 4.2+ calls? | Wrapped: `buffer_storage`, `draw_elements_instanced_base_vertex_base_instance`, `dispatch_compute`, `bind_buffer_range`, `debug_message_callback`, `compressed_tex_image_2d/3d`, `tex_storage_2d/3d`, `create_sampler`, `bind_image_texture`, `shader_storage_block_binding`, `draw_elements_indirect_offset`, `object_label`. **Not wrapped: `glClipControl`, `glMultiDrawElementsIndirect`** (no such method in `lib.rs`; the raw table that has them is a private field, `native.rs:46-52`) |
| So for clip control and MDI | The app would load the symbols itself per platform (as the harness does with `dlsym` and `wglGetProcAddress`, `harness/gl.rs:92-94`, `harness/gl_win.rs`), or wait for glow. `Cargo.toml` of the fork: glow cannot move to 0.18 while wgpu-hal 30 pins 0.17 (`Cargo.toml:101`) |
| Shaders | Two dialects would have to be emitted wherever a 4.3+ feature shows in GLSL (storage buffers, compute, `gl_BaseInstance`, `gl_DrawID`). The emitter writes one version line (`emit.rs:333`) |
| Tests | The macOS harness can only ever exercise the 4.1 path; the 4.5 path would run on Windows CI alone, where the harness records no calls (`harness/gl_win.rs:1-4`) and there is no Linux harness |

## 3. wgpu (option B)

### 3.1 Drawing 3D inside an egui panel

| Piece | Fact | Where |
| --- | --- | --- |
| Choosing it | `NativeOptions { renderer: Renderer::Wgpu, wgpu_options: egui_wgpu::WgpuConfiguration, depth_buffer, stencil_buffer, multisampling, .. }`. eframe's **default** feature is `wgpu`; `glow` is opt-in (Baboon opts in: `Cargo.toml` `features = [… "glow" …]`). With both features on, `Renderer::default()` is Wgpu | fork `crates/eframe/src/epi.rs:306-380`, `:623-656`; `crates/eframe/Cargo.toml` `[features]` |
| Backends, power, features, limits | `WgpuConfiguration.wgpu_setup = WgpuSetup::CreateNew(WgpuSetupCreateNew { instance_descriptor (its `backends`), power_preference, native_adapter_selector, device_descriptor: Arc<dyn Fn(&Adapter) -> DeviceDescriptor> })`. Defaults: `Backends::PRIMARY \| GL` (or `WGPU_BACKEND`), `HighPerformance` (or `WGPU_POWER_PREF`), **no optional feature requested**, `Limits::default()` with 2D size 8,192. Features and raised limits come only from the app's own `device_descriptor` closure | `crates/egui-wgpu/src/setup.rs:172-208`, `:240-279`; `lib.rs:326-342` |
| Bringing your own device | `WgpuSetup::Existing { instance, adapter, device, queue }` | `setup.rs:326-331` |
| Reaching the device outside a callback | `CreationContext::wgpu_render_state`, `Frame::wgpu_render_state()` → `RenderState { adapter, available_adapters, instance, device, queue, target_format, renderer: Arc<RwLock<Renderer>> }` | `epi.rs:84`, `:943`; `egui-wgpu/src/lib.rs:105-130` |
| The paint callback | `egui_wgpu::Callback::new_paint_callback(rect, impl CallbackTrait)` → `epaint::PaintCallback`. `trait CallbackTrait: Send + Sync`: `prepare(&self, device, queue, screen_descriptor, egui_encoder: &mut CommandEncoder, callback_resources: &mut CallbackResources) -> Vec<CommandBuffer>`; `finish_prepare(&self, device, queue, egui_encoder, callback_resources) -> Vec<CommandBuffer>`; `paint(&self, info: PaintCallbackInfo, render_pass: &mut RenderPass<'static>, callback_resources: &CallbackResources)` | `egui-wgpu/src/renderer.rs:24-41`, `:88-121` |
| Order | All `prepare`s, then all `finish_prepare`s, before egui's pass; `paint` inside egui's pass with the viewport set to the callback's rectangle. Returned command buffers are submitted with egui's in one call | `renderer.rs:46-83`, `:604-627`, `:1107`, `:1119` |
| Own offscreen targets first | In `prepare`: any number of the app's own render passes, on egui's encoder or its own. Then either draw one textured quad in `paint`, or skip the callback: render through `RenderState.device/queue` and show the result as an egui image via `Renderer::register_native_texture(device, &view, filter) -> TextureId` / `update_egui_texture_from_wgpu_texture` | `renderer.rs:60-83`, `:809-848` |
| Constraints on `paint` | Its pipelines must match egui's pass: colour `target_format`, `msaa_samples` = `NativeOptions.multisampling`, depth = `depth_format_from_bits(depth_buffer, stencil_buffer)` (24 → `Depth24Plus`, 24+8 → `Depth24PlusStencil8`, 32 → `Depth32Float`). Resources live in a type map (`CallbackResources`) | `eframe/src/native/wgpu_integration.rs:242-243`; `egui-wgpu/src/lib.rs:440-450`; `renderer.rs:16`; `winit.rs:684-715` |
| Worked example in the fork | `crates/egui_demo_app/src/apps/custom3d_wgpu.rs` (212 lines) beside `custom3d_glow.rs` (203) | |

### 3.2 Features and limits (wgpu 30)

Feature names from `wgpu-types-30.0.1/src/features.rs`; backend conditions
from `wgpu-hal-30.0.0/src/{metal,dx12,vulkan}/adapter.rs`. Column "This Mac" is
what the adapter reported to the test program (`Apple M5 / Metal /
IntegratedGpu`). [source] [measured]

| Need | wgpu name | Metal | DX12 | Vulkan | This Mac |
| --- | --- | --- | --- | --- | --- |
| BC1–BC7 incl. BC6H | `Features::TEXTURE_COMPRESSION_BC` (`:1558`); 3D with `…_BC_SLICED_3D` (`:1573`) | All macOS (`metal/adapter.rs:775-778`; iOS by `supportsBCTextureCompression`) | Always (`dx12/adapter.rs:473`) | By device feature (`vulkan/adapter.rs:746`) | yes; `Bc6hRgbUfloat`, `Bc7RgbaUnormSrgb` filterable |
| Filterable 32-bit float | `FLOAT32_FILTERABLE` (`:1743`) | macOS (`:761`) | yes (`:482`) | "mainly on Desktop GPUs" | yes |
| `Rgba16Float` targets | Core format | yes | yes | yes | renderable, blendable, filterable, MSAA ×8 |
| `Rg11b10Ufloat` targets | `RG11B10UFLOAT_RENDERABLE` (`:1714`) | by device (`:1294`) | yes | by device | yes |
| MRT | `Limits::max_color_attachments` (default 8), `max_color_attachment_bytes_per_sample` (default 32 = four `Rgba16Float`) | 8 on macOS (`:934-945`); bytes 64 on Apple4+ (`:948-959`) | 8 (`:941`), 128 bytes | device | 8; 64 bytes |
| Float depth, reversed-Z | `Depth32Float` core; `DEPTH32FLOAT_STENCIL8` (`:1538`); clip z is 0..1 on every backend; `CompareFunction::GreaterEqual` is pipeline state | yes | yes | "mostly" | yes |
| Unclipped depth | `DEPTH_CLIP_CONTROL` (`:1523`) → `PrimitiveState::unclipped_depth` | macOS (`:1053`) | yes | by `depthClamp` | yes |
| 2D arrays, cube, cube arrays, 3D, 1D | Core texture dimensions (`naga ir/mod.rs:675-681`: D1, D2, D3, Cube; no buffer dimension) | yes | yes | yes | 2D 32,768; 3D 2,048; 2,048 layers |
| Indirect draws | `RenderPass::draw_indexed_indirect` (`wgpu-30.0.0/src/api/render_pass.rs:302`); non-zero first instance needs `INDIRECT_FIRST_INSTANCE` (`:1684`) | yes | yes | "mostly" | yes |
| Multi-draw indirect | `RenderPass::multi_draw_indexed_indirect` (`render_pass.rs:381`), always callable; `MULTI_DRAW_INDIRECT_COUNT` (`:887`) "also implies … not being emulated" | **A CPU loop of indirect draws** (`metal/command.rs:1608-1629`); count: no | native + count (`:465`) | native; count on 1.2 | count: no |
| Indirect validation | `InstanceFlags::VALIDATION_INDIRECT_CALL`, on by default in release (`wgpu-types instance.rs:268-274`); disabling it also breaks `vertex_index` / `instance_index` on DX12 (`:216-220`) | | | | |
| Compute, storage buffers and textures | Core | yes | yes | yes | 29 storage buffers per stage |
| Push constants | Renamed: `Features::IMMEDIATES` (`:1812`), `var<immediate>`, `RenderPass::set_immediates` (`render_pass.rs:536`), `Limits::max_immediate_size` (default 0). naga's GLSL front end reads `layout(push_constant)` (`naga front/glsl/variables.rs:603`) | yes | yes | yes | yes; 256 bytes |
| Wireframe | `POLYGON_MODE_LINE` (`:932`) | yes | yes | by `fillModeNonSolid` | yes |
| Timestamp queries | `TIMESTAMP_QUERY` (`:1663`); `…_INSIDE_PASSES` (`:747`) "Metal (AMD & Intel, not Apple GPUs)" | pass boundaries | yes | yes | yes; inside passes / encoders: no |
| **Occlusion queries** | `RenderPass::begin_occlusion_query` (`render_pass.rs:559`); "the value will be either 0 or 1 as a boolean" (`wgpu-types lib.rs:447-454`) | `MTLVisibilityResultMode::Boolean` (`metal/command.rs:773-774`) | `D3D12_QUERY_TYPE_BINARY_OCCLUSION` (`dx12/device.rs:2284`) | non-precise (`vulkan/command.rs:437`) | **No sample count on any backend** |
| **Tessellation, geometry shaders** | **Absent.** `features.rs` has no "tessellat" and no geometry-shader entry; `naga_types::ShaderStage` is Vertex, Task, Mesh, Fragment, Compute and four ray stages (`naga-types-30.0.1/src/lib.rs:117-143`) | — | — | — | Mesh shaders: `EXPERIMENTAL_MESH_SHADER` (`:1302`), "Naga is only supported on vulkan" |
| Dual-source blend, clip distances, border colour, 16-bit norm | `DUAL_SOURCE_BLENDING` (`:1767`), `CLIP_DISTANCES` (`:1779`), `ADDRESS_MODE_CLAMP_TO_BORDER` (`:917`), `TEXTURE_FORMAT_16BIT_NORM` (`:650`) | yes | yes (no `CLIP_DISTANCES` in `dx12/adapter.rs`) | by device | all yes |
| Saved pipelines | `PIPELINE_CACHE` (`:1172`): "Supported: Vulkan. Unimplemented: DX12, Metal" | no | no | yes | no (Metal keeps its own cache, §3.3.7) |
| Mip generation, wide lines, point size | **No API** (0 hits for `generate_mip` in `wgpu-30.0.0/src/api`, 0 for `line_width` in wgpu-types); topologies are point/line/triangle lists and strips (`wgpu-types render.rs:286-303`) | | | | |

Limits that translated shaders meet (defaults: `wgpu-types-30.0.1/src/limits.rs:423-457`):

| Limit | WebGPU default | Metal (`metal/adapter.rs`) | DX12 (`dx12/adapter.rs`) | This Mac |
| --- | --- | --- | --- | --- |
| `max_bind_groups` | 4 | no limit in wgpu-hal (`:1408`) | — | 8 |
| `max_bindings_per_bind_group` | 1,000 | unlimited | unlimited (`:905`) | 4,294,967,295 |
| `max_sampled_textures_per_shader_stage` | 16 | 96 on macOS (`:847-855`) | 128 less bind groups on tier 1, else heap-sized (`:789-805`) | 96 |
| **`max_samplers_per_shader_stage`** | 16 | **16, fixed** (`:1417-1418`) | 16 on resource-binding tier 1, else 2,048 (`:841-844`) | **16** |
| `max_uniform_buffers_per_shader_stage` | 12 | 12 or more (`:1385-1392`) | 14 on tiers 1–2 (`:783-786`) | 29 |
| **`max_uniform_buffer_binding_size`** | 65,536 | buffer size (`:1426`) | **65,536** (`:919-920`) | 4,294,967,295 |
| `max_vertex_attributes` | 16 | 31 (`:1433`) | 30 (`:928-929`) | 31 |
| `max_vertex_buffers` | 8 | 8 or more | 16 (`:912`) | 16 |
| `max_inter_stage_shader_variables` | 16 | 30–31 on macOS (`:981-988`) | 31 (`:933-935`) | 31 |
| `max_color_attachments` | 8 | 8 | 8 | 8 |
| `max_texture_array_layers` | 256 | device | 2,048 (`:901`) | 2,048 |
| `min_uniform_buffer_offset_alignment` | 256 | device | 256 | 256 |

Vulkan's are the device's own (`vulkan/adapter.rs:1554-1729`). Every limit above
the default must be asked for in `DeviceDescriptor::required_limits`.

### 3.3 Shader input

#### 3.3.1 The routes wgpu 30 offers

| Route | API | Fact |
| --- | --- | --- |
| WGSL | `ShaderSource::Wgsl` (feature `wgsl`, on by default) | `wgpu-30.0.0/src/api/shader_module.rs:205-207` |
| **GLSL** | `ShaderSource::Glsl { shader, stage, defines }` (feature `glsl` → `naga/glsl-in`, not in wgpu's defaults). Doc: "GLSL is not yet fully supported and must be a specific ShaderStage". One module per stage. wgpu-core parses with `naga::front::glsl::Frontend` and validates with `ValidationFlags::all()` | `shader_module.rs:191-204`; `wgpu-30.0.0/Cargo.toml` `[features]`; `wgpu-core-30.0.0/src/device/resource.rs:2402-2413`, `:2448` |
| SPIR-V | `ShaderSource::SpirV` (feature `spirv` → `naga/spv-in`) | `shader_module.rs:186-190` |
| **naga IR** | `ShaderSource::Naga(Cow<'static, naga::Module>)` (feature `naga-ir`): a module built in code, no text | `shader_module.rs:208-210` |
| Passthrough | `unsafe Device::create_shader_module_passthrough` with `Features::PASSTHROUGH_SHADERS`: per-backend `spirv`, `dxil`, `hlsl`, `metallib`, `msl`, `wgsl` (`glsl` "currently unused") and the entry points; "Shader code isn't parsed or interpreted in any way" | `wgpu-30.0.0/src/api/device.rs:197`; `wgpu-types-30.0.1/src/shader.rs:125-143`; `features.rs:1360` |
| **HLSL in** | **None.** `naga-30.0.0/src/front/` holds `glsl`, `spv`, `wgsl` only. The game's HLSL could reach DX12 alone, unparsed, through passthrough | [source] |

So there are three ways from the games' HLSL to wgpu without GLSL in between,
none of them existing today: (1) a new emitter back end that builds a
`naga::Module`; (2) a new back end that writes WGSL; (3) GLSL → SPIR-V by
glslang (a C++ dependency or an external tool) and wgpu's SPIR-V front end
(tried on a sample, §3.3.6). The route that reuses the emitter is GLSL.

#### 3.3.2 What naga 30's GLSL front end takes

Each row was run through `naga` (30.0.2 command line: GLSL front end,
validator, then each of the WGSL, MSL 2.4, HLSL and SPIR-V writers);
`probe/run.py` holds the 277 probes (222 pass every writer; the list is in `probe/run-all.txt`), `probe/out/` every input and output. File
references are `naga-30.0.0/src/`. **A** accepted by the front end, the
validator and all four writers; **R** rejected; **C** accepted with a caveat.

| Construct | | Evidence |
| --- | --- | --- |
| `#version` | **R** below 440 | Only `440 \| 450 \| 460` (`front/glsl/parser.rs:267`); profile only `core` (`:290`); `#version 450` with no profile is taken; `410`, `330`, `450 es` → "Invalid version" / "Invalid profile". Module doc: "440 (partial), 450, 460" (`front/glsl/mod.rs:6-9`) |
| `in` / `out` without `layout(location)` | **R** past one | Missing location is 0 (`variables.rs:430-434`); two such inputs → "Multiple bindings at location 0 are present" |
| Loose `uniform vec4 k;` | **R** without a binding | "uniform/buffer blocks require layout(binding=X)" (`variables.rs:612-622`); `set` defaults to 0 (`:623-626`) |
| Loose `layout(binding=N) uniform vec4 k;` | **C** | Taken; each becomes its own uniform buffer (`var<uniform> k: vec4<f32>`). `uniform vec4 bones[768]` likewise |
| `layout(std140, set, binding) uniform U { … };` | **A** | With or without an instance name; members stay global names without one. `vec4 bones[768]`, `float f[4]`, `vec3 f[4]`, structs, arrays of structs, `int` / `uint` / `ivec4` members, `mat3`, `mat3x4`, `mat4x3` |
| `bool` in any uniform | **R** | "The type is not host-shareable" (validator `TypeFlags::HOST_SHAREABLE`) |
| `matCx2` in a std140 block | **R** | `UnsupportedMatrixWithTwoRowsInStd140` (`front/glsl/offset.rs:138`, `error.rs:114`, wgpu issue 4375). 0 in the corpus |
| Combined sampler as a declared type: `uniform sampler2D t;`, a `sampler2D` parameter | **R** | `sampler2D` is not a type name: `parse_type` knows `sampler`, `samplerShadow`, `texture*`, `image*` (`types.rs:35-40`, `:104-143`). "Not implemented: variable qualifier" (`parser/declarations.rs:448`); as a parameter "Expected RightParen, found Identifier" |
| Separate `uniform texture2D t; uniform sampler s;` used as `texture(sampler2D(t, s), uv)` | **A** | `sampler1D … samplerCubeArray` are constructor macros over an image and a sampler (`builtins.rs:467-503`). Passing `texture2D` and `sampler` as two parameters works; one sampler with 17 textures works |
| `sampler1D`, `2D`, `3D`, `Cube`, `2DArray`, `CubeArray` | **A** | As `texture1D` … `textureCubeArray` |
| `texture` with bias, `textureLod`, `textureGrad`, `textureOffset`, `textureLodOffset`, `textureGradOffset`, `textureProj`, on 2D, 3D, cube and array | **A** | Probes `texture_bias` … `samplerCube_grad` |
| `texelFetch(t, ivec, lod)`, `texelFetchOffset`, `textureSize`, `textureQueryLevels` | **A** | On the bare texture or the constructed sampler |
| **`textureGather`, `textureGatherOffset`** | **R** | "Unknown function 'textureGather'": not in `builtins.rs`. 0 in the corpus; the emitter can write it (`emit.rs:2186-2190`) |
| Shadow samplers | **A** | `samplerShadow` + `sampler2DShadow(t, s)` (`builtins.rs:513-547`). The emitter does not use them |
| **`samplerBuffer`, `usamplerBuffer`, `textureBuffer`** | **R** | No buffer dimension (`types.rs:122-133`; `ir/mod.rs:675-681`). In their place both of these are **A**: `utexture2D` + `texelFetch(t, ivec2, 0)`; `layout(std430) readonly buffer B { uint words[]; }` or an array of structs |
| Arrays of textures | **R** | "Base type for the array is invalid" (naga wants a binding array) |
| `gl_FragCoord`, `gl_FrontFacing`, `gl_FragDepth`, `gl_Position` | **A** | `variables.rs:111-174`; `gl_FragCoord` inside a called function too |
| **`gl_VertexID`, `gl_InstanceID`** | **R** | "Unknown variable": only `gl_VertexIndex`, `gl_InstanceIndex`, `gl_BaseVertex`, `gl_BaseInstance`, `gl_DrawID` (`variables.rs:199-212`), typed `uint` |
| `gl_ClipDistance` | **R** | Declared as a runtime-sized array (`variables.rs:175-198`); the validator refuses it. The emitter ignores `SV_ClipDistance` (`emit.rs:2340`, `:2406`) |
| `gl_PointSize` | **C** | MSL and SPIR-V writers take it; WGSL and HLSL writers refuse ("Unsupported builtin") |
| `gl_FragData`, `gl_FragColor` | **R** | "Unknown variable" |
| MRT `layout(location=N) out vec4` | **A** | Eight tested. `layout(location=0, index=1)` (dual source) too |
| Integer vertex attributes | **A** | `ivec4`, `uvec4` inputs; 16 attributes; 32 varyings |
| `flat`, `noperspective`, `centroid` | **A** | `lex.rs:79-83`. An integer varying without `flat` is **R** ("`@interpolate(flat)` must be explicitly specified"); the emitter always writes it (`emit.rs:2454-2457`) |
| `bool` or matrix varyings | **R** | "Only numeric scalars and vectors are allowed" |
| `invariant gl_Position;` | **A** | `variables.rs:226-242` |
| `invariant` on a user varying | **R** | "Invariant qualifier can only be used in in/out variables" (`ast.rs:219`) |
| **`precise`** | **R** | Not a keyword (`lex.rs:70-118`): "Unknown variable: precise" |
| `discard`, also inside functions | **A** | |
| **Derivatives and implicit-LOD sampling under non-uniform control flow** | **A, never an error** | `const DISABLE_UNIFORMITY_REQ_FOR_FRAGMENT_STAGE: bool = true` makes the `DERIVATIVE` and `IMPLICIT_LEVEL` requirement bits 0 (`valid/analyzer.rs:23`, `:32-33`). Nothing to disable. `texture` and `dFdx` inside an `if` on a varying, inside a varying-bounded loop, after `discard`, and in a function called from such a branch all pass |
| `out` / `inout` parameters | **C** | Front end and validator take every form. **The SPIR-V writer panics** when the argument is a struct member, array element, vector component or matrix column: `unreachable!("Expression {:?} is not cached!")` (`back/spv/mod.rs:655`; 30.0.2 `back/spv/block.rs:3847`). The same panic from pure WGSL `f(&s.a)`. A plain local, a global, the output variable or the caller's own `out` parameter are fine. MSL, HLSL and WGSL writers are unaffected |
| Mutable globals, with or without initialisers; written in callees | **A** | |
| Struct constructors, nested structs, struct returns and parameters, `out` structs | **A** | |
| A struct member that is an array of `float`, `vec2` or `vec3`: constructing the struct, assigning the member whole, or copying it to a local array | **R** | "Composing … component type is not expected": struct members are laid out std140 (`parser/types.rs:93`), so the member's array type (stride 16) is not the local `float[3]` (stride 4). Element access works; `vec4[N]` members work; copying the whole struct works. The corpus constructs only `vec4[N]` members |
| `==` / `!=` on structs or arrays | **R** | "IncompatibleOperands" |
| Array constructors, arrays as parameters and returns, `.length()`, dynamic indexing, a 256-entry `const` array, `const` arrays of structs | **A** | Unsized `T x[] = T[](…)` is **R** |
| Non-square matrices as locals, constructors from scalars / columns / other matrices, `transpose`, `determinant`, `m * v`, `v * m`, `m * m`, `m / s`, `-m` | **A** | |
| Matrix indexing | **C** | `m[i]`, `m[i][j]`, `m[i] = v`, `m[i][j] = x`, `m[i].xy` read: A. **`m[i].x = …`, `m[i].xy = …`: R** ("Can't lookup field on this type") |
| `inverse()` | **C** | Front end and SPIR-V and WGSL writers take it; MSL (`back/msl/writer.rs:2708`) and HLSL (`back/hlsl/writer.rs:3174`) writers refuse. Not used by the emitter or the hand-written shaders |
| **`matrixCompMult`** | **R** | Unknown function. Emitted for HLSL `*` on two matrices (`emit.rs:1407-1410`); 0 in the corpus |
| Swizzle assignment, compound swizzle assignment, on locals, array elements, struct fields | **A** | Duplicate components refused (`variables.rs:298-315`). A swizzle of a scalar (`f.xxxx`) is **R**; the emitter converts those itself (`emit.rs:1604-1606`) |
| Implicit `int`/`uint` → `float`, mixed-kind constructors | **A** | |
| `?:` (lazy, with side effects in the arms), comma expressions, assignment and compound assignment as expressions, `++`/`--` in expressions, `&&`/`\|\|` with side effects | **A** | Lowered to `if` and temporaries; checked by reading the WGSL written |
| `mix(a, b, bvec)` for float and for int; `bvecN(min(ivecN, ivecN))`; `equal`, `notEqual`, `lessThan` …, `not`, `any`, `all` | **A** | |
| `switch`; fall-through; `default` first; several labels; `uint` selector | **C** | MSL, HLSL, SPIR-V: A. The **WGSL writer** refuses fall-through, and a `switch` whose cases `return` or `continue` ("fall-through switch case block", `back/wgsl/writer.rs:957`). 0 `switch` in the corpus |
| `for`, `while`, `for(;;)`, nested loops with `break` / `continue`, early `return` | **A** | `continue` in a `for` reaches the step (a `continuing` block) |
| **`do … while` with `continue`** | **C, mistranslated** | The test is appended to the loop body with an empty `continuing` block (`front/glsl/parser/functions.rs:382-431`), so `continue` skips the test. 0 `do` in the corpus |
| `mod`, float `%`, `trunc`, `round`, `roundEven`, `ldexp`, `exp2`, `pow`, `atan(y, x)`, bit shifts and masks, hex literals, `floatBitsToUint` and its kin, `unpackHalf2x16`, `bitCount` | **A** | |
| **`modf`, `frexp`** | **R** | "Unknown function"; the arm is commented out (`builtins.rs:1396`). Emitted for HLSL `modf` / `frexp` (`emit.rs:1914-1935`); 0 in the corpus |
| Unary minus on `uint` | **R** | `valid/expression.rs:927` allows `Negate` on float and signed only |
| `isnan`, `isinf` | **C** | MSL, HLSL, SPIR-V: A. WGSL writer: "Unsupported relational function" (`back/wgsl/mod.rs:27`) |
| Function overloading, prototypes, a 64-deep call chain | **A** | |
| Recursion | **R** | Validator |
| A non-void function that can end without `return` | **R** | "The `return` expression None does not match the declared return type" (`valid/function.rs:1010`). GLSL allows it. 23 corpus stages |
| `#define` (object and function macros), `#ifdef`, `#extension`, `#pragma`, `#line` | **A** | pp-rs preprocessor (`lex.rs:30-41`); `#extension` is recorded and ignored (`parser.rs` `handle_directive`) |
| Names WGSL reserves (`filter`, `target`, `loop`, `type`, `fn`, `var`, `let`) | **A** | Renamed by the writers |
| Shader size | No limit met | Largest corpus stage 46,787 bytes, 959 lines |

#### 3.3.3 What no front end can say

| Not expressible in naga IR / wgpu 30 | Evidence |
| --- | --- |
| Tessellation control and evaluation stages; geometry stage | `naga-types-30.0.1/src/lib.rs:117-143`; no feature |
| Buffer textures | `ir/mod.rs:675-681` |
| Occlusion sample counts | §3.2 |
| Fixed-function mip generation, line width, point size on DX12 | §3.2 |
| Sampling a texture bound as the current render target | wgpu usage validation; the preview already gates this in GL (`harness/gl.rs:99-104`) |
| A fragment input the vertex stage does not write | Pipeline validation refuses it: "Input is not provided by the earlier stage in the pipeline" (§3.3.7). By GLSL's own rule a used fragment input needs a vertex output of that name, so GL should not link these either [spec]; not tried |

#### 3.3.4 wgpu limits against the corpus

Counted over the corpus (§3.3.6): [measured]

| Quantity | H3 | ODST | Reach | H4 | Against |
| --- | --- | --- | --- | --- | --- |
| Textures in a fragment stage, median / max | 3 / 13 | 4 / 13 | 5 / **17** | 8 / **20** | Metal: 96 textures, **16 samplers**. 25 fragment stages (24 H4, 1 Reach) declare more than 16; with one sampler per texture 7 passes were refused (§3.3.7) |
| Textures in a vertex stage, max | 3 | 3 | 5 | 2 | |
| Vertex attributes, max | **16** | **16** | 14 | 8 | Default 16; Metal 31, DX12 30 |
| Varyings, max | 10 | 10 | 10 | 8 | Default 16 |
| Colour outputs, max | 2 | 2 | 2 | 2 | 8 |
| Uniform bytes in a vertex stage, median | 12,644 | 12,644 | 12,564 | 3,600 | 65,536 on DX12 and by default. `Nodes[771]` alone is 12,336 |
| Uniform bytes in a fragment stage, max | 1,252 | 1,232 | 1,216 | 1,012 | |
| Source lines per fragment stage, median / max | 234 / 655 | 224 / 631 | 322 / 698 | 582 / 959 | |

#### 3.3.5 The emitter and the hand-written GLSL against that list

**Mechanical** (the spelling changes; meaning does not):

| # | Change | Emitter site | Corpus stages it unblocks |
| --- | --- | --- | --- |
| 1 | `#version 450 core` | `emit.rs:333`; `dx9/passes/pass.rs:400`; `${version}` templates | all 2,464 |
| 2 | `layout(location = N)` on attributes and varyings; a varying's number must agree across the pair (semantic → location) | `emit.rs:2353`, `:2360`, `:2413` | 3 fail on this first; every pipeline needs it |
| 3 | Loose uniforms into one std140 block per stage; the app computes std140 offsets from `Translated.uniforms` instead of asking for locations | `emit.rs:649`; `gl/program.rs`; `gen3/pipeline/stages.rs:342-492` | 2,404 |
| 4 | `bool` uniforms as `uint`, read as `!= 0u` | `emit.rs:649` | 317 more |
| 5 | Each combined sampler as a texture and a sampler: declarations, **function parameters** (4,949 in the corpus), every sampling call wrapped in `samplerND(t, s)` | `emit.rs:619`, `:1045-1057`, `:1972`, `:2125-2140`, `:2160`, `:2168`, `:2215`; `shader_translate/mod.rs:67-72` | 1,600 |
| 6 | Buffer textures as 2D `uint` textures (`texelFetch(t, ivec2(i & 4095, i >> 12), 0)`) or as storage buffers | `emit.rs:186`, `:629`, `:2012-2075` | 61 stages use them |
| 7 | `gl_VertexID` → `int(gl_VertexIndex)`, `gl_InstanceID` → `int(gl_InstanceIndex)` | `emit.rs:2341-2342` | 255 + 14 |
| 8 | Every `out` / `inout` argument that is not a plain name through a temporary (the emitter already does this when the shape differs) | `emit.rs:1699-1722` | 1,346 on SPIR-V (5,496 call sites in 1,596 stages) |
| 9 | A closing `return <zero>;` where a non-void function can fall off its end (`zero()` exists, `emit.rs:684-714`) | `emit.rs:1038-1065` | 23 |
| 10 | `matrixCompMult` column by column; `modf` / `frexp` as helpers; no unary minus on `uint`; `m[i].xy = …` through a temporary column; never a `do … while` holding `continue`; whole-array writes to `float`/`vec2`/`vec3` struct members element by element | `emit.rs:1410`, `:1914-1935`, `:1433`, `:1213-1233`, `:699-710` | 0 in the corpus; latent |
| 11 | Hand-written shaders: the same items 1–5 and 7 (59 combined samplers, 151 loose uniforms, 13 `bool` uniforms, 8 `gl_VertexID` in 42 files); the five-dialect templating of `model.vert/.frag` is no longer needed | §1.1 | — |

**Not mechanical:**

| # | Blocker | Scope |
| --- | --- | --- |
| a | No tessellation stage | Halo 3's tessellated water. The emitter has no such stage today either (`emit.rs:17-21`) |
| b | Occlusion queries are boolean | Lens flare brightness in every game (`gl/occlusion.rs`, `common/sprite_gl.rs:128`, `h4/flares/pass.rs:171`) |
| c | `textureGather` missing from naga's GLSL front end | Any shader that gathers (none in the corpus); a four-`texelFetch` stand-in loses the sampler's addressing |
| d | 16 samplers per stage on Metal (and DX12 tier 1) | 25 of 1,196 fragment stages declare more than 16 textures; 7 passes were refused with one sampler per texture (§3.3.7). Samplers shared by state |
| e | Pipelines are whole-state objects made ahead of the draw | The imperative `PassState` model (§1.2); §3.4 |
| f | No sampling of the bound target; no mip generation call; no buffer textures; a mismatched stage interface is refused at pipeline creation, not at link | §3.3.3, §3.3.7 |
| g | CE and H2 translators | Text rewriters over helper overloads taking `sampler2D` parameters and `#define`d registers; the helper shapes pass as probes (`helper_overloads_to1_to4`, `define_swizzle_macro`, `clip_helper_named_clip`), but **no CE or H2 shader was run through naga** |

#### 3.3.6 Empirical test: the translator's output through naga

**Corpus.** `/private/tmp/claude-501/s/040677744439/scratchpad/glsl-corpus/`
(written by another agent from the current translator): 1,196 passes, 2,464
stages (1,268 `.vert`, 1,196 `.frag`), 734,048 lines, `#version 410 core`,
loose uniforms. By file: H4 1,254, Reach 504, ODST 362, H3 344. It holds no
CE or H2 shader. Its `FAILURES.tsv` lists 1,709 pass combinations the current
emitter did not translate; those are not in this test.

**Method.** `probe/rewrite.py` rewrites each stage as text, cumulatively by
level, then runs `naga --input-kind glsl --shader-stage <s> --metal-version 2.4
in out.<wgsl|metal|hlsl|spv>` once per writer and records the first error.
Each level removes the error that hid the next.

| Level | Rewrite added | WGSL / MSL / HLSL ok | SPIR-V ok | First rejection of the rest |
| --- | --- | --- | --- | --- |
| 0 | `#version 450 core` only | 38 (1.5%) | 38 | 2,404 "uniform/buffer blocks require layout(binding=X)"; 19 "Not implemented: variable qualifier"; 3 "Multiple bindings at location N" |
| 1 | + explicit locations | 41 (1.7%) | 41 | same two |
| 2 | + loose uniforms in a std140 block | 544 (22.1%) | 159 | 1,600 combined sampler; 317 `bool` in the block ("not host-shareable"); 3 `gl_VertexID`. SPIR-V: 385 writer panics |
| 3 | + `bool` uniforms as `uint` | 861 (34.9%) | 317 | 1,600 combined sampler. SPIR-V: 544 panics |
| 4 | + texture and sampler split, buffer textures as 2D `uint` textures | 2,172 (88.1%) | 1,025 | 255 `gl_VertexID`; 14 `gl_InstanceID`; 23 missing `return`. SPIR-V: 1,147 panics |
| 5 | + `gl_VertexIndex` / `gl_InstanceIndex` | **2,441 (99.1%)** | 1,095 (44.4%) | 23 missing `return`. SPIR-V: **1,346 panics** |
| 6 | + non-plain `out` arguments through a temporary | **2,441 (99.1%)** | **2,441 (99.1%)** | 23 missing `return`, the only class left, on all four writers |

One minimal example of each class:

| Class | Stages | Example | naga says |
| --- | --- | --- | --- |
| Version | 2,464 | `#version 410 core` | `Invalid version: 410` |
| Loose uniform | 2,404 | `uniform vec4 k;` | `uniform/buffer blocks require layout(binding=X)` |
| Varyings without locations | 3 first, all in a pipeline | `in vec4 v; in vec4 w;` | `Multiple bindings at location 0 are present` |
| Combined sampler | 1,600 | `layout(set=0,binding=0) uniform sampler2D t;` | `Not implemented: variable qualifier` |
| `bool` uniform | 317 | `uniform U { vec4 k; bool b; };` | `Global variable … is invalid: The type is not host-shareable` |
| `gl_VertexID` / `gl_InstanceID` | 269 | `gl_Position = a * float(gl_VertexID);` | `Unknown variable: gl_VertexID` |
| `out` argument, SPIR-V only | 1,346 | `void f(out vec4 b); … f(s.a);` | panic `back/spv/block.rs:3847`: `Expression [9] is not cached!` |
| Missing `return` | 23 | `vec4 f(…) { if ((0 == 0)) { return a; } if ((0 == 1)) { return b; } }` (`h3__contrail___0_3_0_0__default.frag`, `f88_sample_diffuse`) | `The return expression None does not match the declared return type` |

Cross-checks: [measured]

| Check | Result |
| --- | --- |
| `spirv-val --target-env vulkan1.1` on every SPIR-V module naga wrote at level 6 | 2,441 of 2,441 valid |
| `glslangValidator -V` on every 8th rewritten stage, with `#extension GL_EXT_samplerless_texture_functions : require` added (the rewrite fetches from bare textures) | 308 of 308 accepted as Vulkan GLSL, the 23-class included |
| glslang's SPIR-V into naga's **SPIR-V front end**, then MSL and HLSL | 297 of 308; 11 fail in naga ("Type resolution failed … Index N is out of bounds", in a function taking a texture parameter) |
| naga time per fragment stage, one thread, mean source 22.6 KB (199 stages) | ≈ 1.9 ms parse + validate, ≈ 2.8 ms with the MSL written (process start of 2.3 ms subtracted) |
| What the rewrite did not check | That any picture matches. The WGSL written for `for`/`continue`, `?:` with side effects, `++` in expressions and comma expressions was read and is right; `do … while` with `continue` is wrong (§3.3.2) |

#### 3.3.7 Empirical test: wgpu pipelines on this Mac

`wgpu-probe/` (a scratch crate on the repo's `Cargo.lock`: wgpu 30.0.0, naga
30.0.0, features `metal`, `glsl`, `wgsl`) takes each level-6 pass, makes two
shader modules with `ShaderSource::Glsl`, then a render pipeline with
`layout: None` (wgpu derives the bind group layouts), one vertex buffer built
from the stage's attributes, `Rgba16Float` targets (one per `o_targetN`),
`Depth32Float` with `GreaterEqual`; then a second pipeline of the same modules
with alpha blending. Validation errors are caught per pass by an error scope.
Adapter: `Apple M5 / Metal / IntegratedGpu`, no window. Nothing was drawn.

| Outcome | Passes | Example |
| --- | --- | --- |
| Tried | 1,196 | |
| **Both pipelines made** | **1,151 (96.2%)** | |
| Refused at `create_shader_module`: a function can end without `return` | 23 | `h3__contrail___0_3_0_0__default` |
| Refused at `create_render_pipeline`: "Location[N] … is not provided by the previous stage outputs. Input is not provided by the earlier stage in the pipeline" | 15 | `h3__terrain___0_0_0_0_0_0__static_per_pixel` |
| Refused at `create_render_pipeline`: "Too many bindings of type Samplers in Stage FRAGMENT, limit is 16" | 7 | `h4__…srf_ca_layered_basin_detail__single_pass_per_pixel__rigid` |
| Panics | 0 | |

The 15 are all `static_per_pixel` passes (H3 terrain 3; ODST terrain 3 and
custom 9). Their pixel input is spelled `TEXCOORD4_centroid` /
`TEXCOORD6_centroid` in the HLSL; the emitter names the fragment input
`v_TEXCOORD4_CENTROID0` while the vertex stage writes `v_TEXCOORD4`. That is a
gap in the emitter's semantic naming, not in wgpu, on the lightmapped entry
the preview never compiles today (00 §4) and a level needs.

25 fragment stages declare more than 16 textures (§3.3.4) but only 7 are
refused: the derived layout counts the bindings the entry point reaches. The
test gave every texture its own sampler; sharing samplers removes this class.

| Step (per pass, one thread) | First 24 passes (21 made), nothing cached | All 1,151, first full run | All 1,151, run again |
| --- | --- | --- | --- |
| Two shader modules from GLSL (naga parse + validate) | median 1.97 ms | median 1.88 ms, p95 3.20, max 5.82; **2.09 s in all** | median 1.63 ms; 1.83 s in all |
| First render pipeline (naga writes MSL, Metal compiles and links) | **median 325 ms**, p95 377, max 426 | median 110 ms, p95 351, max 656; **149 s in all** | median 0.73 ms, p95 1.21; **0.82 s in all** |
| Second pipeline, same modules, alpha blending | median 18.9 ms, p95 41 | median 6.6 ms, p95 34.6, max 63.3; 12.2 s in all | median 0.58 ms; 0.64 s in all |

Reading the columns: the corpus has 629 distinct vertex sources and 682
distinct fragment sources (1,110 distinct pairs), and the full run followed the
24-pass run, so many of its pipelines met a stage Metal had already compiled;
a pipeline whose two stages are both new costs about 0.3 s. The third column
is a new process over the same shaders; that Metal's own on-disk shader cache
is what answers is [inferred] (wgpu reports no `PIPELINE_CACHE` on Metal and
the program keeps nothing between runs).
wgpu's part (GLSL → naga → MSL text) is about 2–3 ms a pass in every column.

### 3.4 The pipeline-state model

| Fact | Where |
| --- | --- |
| A `RenderPipeline` fixes: both shader modules and entry points, the vertex buffer layouts, topology, front face, cull mode, `unclipped_depth`, polygon mode, depth format / write / compare, stencil faces and masks, depth bias, sample count, alpha-to-coverage, and per target the format, blend and write mask | `wgpu-30.0.0/src/api/render_pipeline.rs:201-240`; `wgpu-types-30.0.1/src/render.rs:387-418`, `:825-843`, `:224-230` |
| Left dynamic in a pass: viewport, scissor, blend constant, stencil reference, bind groups, buffers, immediates | `render_pass.rs:95`, `:160`, `:170`, `:178`, `:536` |
| Creation is synchronous: `Device::create_render_pipeline`; `create_render_pipeline_async` exists only in the browser bindings | `wgpu-30.0.0/src/api/device.rs:256`; `backend/webgpu/webgpu_sys/gen_GpuDevice.rs:298` |
| `Device`, `Queue`, `ShaderModule`, `RenderPipeline` are `Send + Sync`, so pipelines can be built on worker threads | `device.rs:24`, `queue.rs:19`, `shader_module.rs:19`, `render_pipeline.rs:16` |
| On Metal the MSL is written and compiled when the pipeline is made, not when the module is | §3.3.7: modules ≈ 2 ms, first pipeline ≈ 0.3 s |
| On DX12 naga's HLSL goes through FXC ("old, slow and unmaintained", the fallback) or DXC (`dxcompiler.dll` beside the app, or the `static-dxc` feature); `Dx12Compiler::Auto` is the default | `wgpu-types-30.0.1/src/backend.rs:779-804` |
| A pipeline cache object exists for Vulkan only | `features.rs:1172` |
| What that means for the counts in the brief | [inferred] About 300 materials × 3–5 passes × the vertex layouts and blend/depth variants in use = on the order of 1,000–2,000 pipelines for a level, the size of the corpus run. Measured for 1,151 pipelines on this Mac, one thread: 149 s cold, each further state variant of a compiled pair about 7 ms, and under 3 s for everything once Metal has seen the shaders (§3.3.7). Whether cold compiles run in parallel across threads was not measured. The preview today links GL programs "lazily at first draw" (`gen3/pipeline/programs.rs:70-181`) and never names a draw's full state, so the set of pipelines a level needs is not written down anywhere. What GL costs to compile and link the same passes on this Mac is not recorded either (00 §4: "Cost recorded: none"), so there is no GL figure to set beside the 149 s |

### 3.5 Headless rendering and read-back

| Step | API |
| --- | --- |
| No window | `Instance::new(InstanceDescriptor::new_without_display_handle())`; `request_adapter(&RequestAdapterOptions { compatible_surface: None, force_fallback_adapter, power_preference, .. })` (`wgpu-30.0.0/src/api/instance.rs:63`, `:167`; `wgpu-types adapter.rs:38-56`). Done here: the test program got the M5's Metal adapter with no surface |
| A software adapter | `force_fallback_adapter: true` ("generally a 'software' implementation", `adapter.rs:40-42`), or `WGPU_BACKEND` / `Backends` to pick one |
| Draw | Render to an owned `Texture` |
| Read pixels | `CommandEncoder::copy_texture_to_buffer` (`command_encoder.rs:146`), `Buffer::map_async` (`buffer.rs:392`), `Device::poll(PollType::Wait { .. })` (`device.rs:95`; `wgpu-types lib.rs:176-190`), `get_mapped_range` |
| In the fork | `egui-wgpu/src/capture.rs` (`CaptureState`), and `egui_kittest` with its `wgpu` feature (`crates/egui_kittest/src/{wgpu.rs,snapshot.rs,texture_to_image.rs}`) for whole-app snapshots |
| CI adapters | wgpu's own CI runs GPU tests on `macos-26` (Vulkan SDK installed; nothing for Metal), on `ubuntu-26.04` with "Install Mesa", and on `windows-2025` with "Install WARP", "Install DXC", "Install Mesa". Whether a GitHub macOS runner's Metal device is real or paravirtual, and Mesa's version, the workflow does not say. [web] `raw.githubusercontent.com/gfx-rs/wgpu/trunk/.github/workflows/ci.yml` |
| Linux | A wgpu harness could run on Linux CI under Mesa's software Vulkan; the GL harness has no Linux build today (§1.4). [inferred] |
| Determinism | Not examined. The GL harness needed `glFinish` after every draw on Apple's driver to make shots repeatable (`harness/gl.rs:283-291`) |

### 3.6 Can glow and wgpu coexist in one eframe app?

| Question | Fact |
| --- | --- |
| Two backends for egui itself | No. `NativeOptions.renderer` is one value; `run_native` starts the glow integration or the wgpu one (`epi.rs:331`, `:623-656`). Both features can be compiled in and chosen at start |
| A wgpu preview inside a glow-backed egui | Possible only by copying: the preview owns a second device (`request_adapter` with no surface, as §3.5), reads each frame back (`copy_texture_to_buffer` + `map_async`) and uploads it with `glTexSubImage2D` or as an egui texture. Cost per frame: one full-picture copy out and one in (1,920 × 1,080 × 4 = 8.3 MB each way, 16-bit float double that) and at least a frame of latency from the asynchronous map. [inferred] |
| Sharing the picture without a copy | wgpu-hal's GL backend on macOS is "via ANGLE" only (`wgpu-types-30.0.1/src/backend.rs:48`, `:99-101`), so a wgpu device cannot sit on eframe's CGL context. IOSurface / DXGI shared-handle / dma-buf interop would be per-platform unsafe code; not examined further |
| The reverse (GL preview inside wgpu-backed egui) | Same copying, the other way |

### 3.7 What changes outside the preview

| Site | Today | Under wgpu |
| --- | --- | --- |
| `src/app/shell/startup.rs:96-103` | `renderer: eframe::Renderer::Glow`, `depth_buffer: 24` ("relies on hardware depth testing") | `Renderer::Wgpu`, a `wgpu_options` whose `device_descriptor` asks for the features of §3.2; `depth_buffer` only if the preview draws inside egui's pass |
| `src/app/shell/frame/mod.rs:22` | `fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>)` | `fn on_exit(&mut self)`: the signature is `cfg(feature = "glow")` (`epi.rs:224-231`) |
| `src/app/tests/shots.rs:11-86` | Whole-app shots: `egui_glow::Painter` on `headless_gl()`, renderbuffers, `read_pixels` | egui-wgpu's renderer or `egui_kittest` |
| `Cargo.toml` | `eframe … features = [… "glow" …]`; ten `[patch.crates-io]` lines to the fork | Feature `wgpu` (or `wgpu_no_default_features`); **the fork is no longer needed**: its one commit touches only `glow_integration.rs` |
| Textures elsewhere | All through `ctx.load_texture` (bitmap viewer `editor/bitmap.rs:348`, thumbnails `browser/thumbnail_library.rs:1138`, icons `ui_kit/icon_cache.rs:106`, shader thumbnails `editor/shader/editing/value.rs:39`, tutorials, shortcuts) | Unchanged: egui-managed textures are backend-neutral. No `register_native_texture`, no `egui_glow`, no paint callback outside the preview (`grep`) |
| Inside the preview, egui's side | `egui_glow::CallbackFn` (`viewport/mod.rs:76-78`), `painter.gl()` (`renderer/mod.rs:104-109`, `renderer/snapshot.rs:58-66`), `egui_glow::ShaderVersion` (`renderer/core.rs:174`) | `egui_wgpu::Callback` or a registered texture |
| Build | `target/release/deps` holds no wgpu or naga artifact: wgpu is not compiled today. The release binary is 58.5 MB | [measured] The scratch test program (wgpu `metal` + naga GLSL-in, MSL-out, WGSL-in; 62 crates compiled; cargo's log reports 15.6 s for the release build on this M5) is 5.1 MB. No statement about size or build time was found in the crates' docs. The cost on Windows (DX12 + Vulkan back ends, optional DXC) was not measured |

## 4. Other foundations, a paragraph each

- **GL on a second context or thread.** glutin can make a shared context and
  the preview could draw there, off the UI thread. It removes nothing from
  §2.1: the context is still Apple's 4.1. The renderer today is one per context
  in a thread-local (`renderer/mod.rs:28-40`) and every GL name it holds
  belongs to egui's context. Deciding fact: same ceiling, new threading rules.
- **ANGLE (GLES on Metal / D3D11).** wgpu's GL backend reaches macOS and
  Windows only through it (`wgpu-types backend.rs:48`). ANGLE offers "OpenGL
  ES 2.0, 3.0 and 3.1" and lists its Metal backend as complete on macOS 10.14+
  [web: `chromium.googlesource.com/angle/angle` README; the search result did
  not confirm ES 3.1 on Metal]. Deciding fact: ES 3.0/3.1 is below what the
  gen3 passes ask for today (desktop 4.1: buffer textures, `noperspective`,
  1D textures, `glPolygonMode`), and it ships as extra dynamic libraries.
- **Vulkan directly (ash), MoltenVK on macOS.** wgpu already does this:
  `Backend::Vulkan` is "MacOS via `vulkan-portability`/MoltenVK"
  (`backend.rs:42`, feature `vulkan-portability`). Going direct would give
  tessellation and geometry stages (where MoltenVK has them), precise
  occlusion counts and pipeline caches, at the price of an egui integration
  that eframe does not provide (glow and wgpu are its two renderers) and of
  SPIR-V as the only shader input (glslang, or naga's writer with the `out`
  argument defect of §3.3.2). Not measured here.
- **Metal on macOS only, GL elsewhere.** Two renderers. Nothing in the tree
  supports it.
- **wgpu with a hand-written WGSL renderer and the game shaders dropped.** Not
  a foundation for this feature: the brief is to draw levels through the
  games' shaders.
- **wgpu's GL backend on Windows and Linux as a fallback.** `Backends::GL` is
  in egui-wgpu's default set (`setup.rs:245-246`); on GL the default limits
  become `downlevel_webgl2_defaults()` (`:261-262`). Which of §3.2's features
  it reports was not examined.

## 5. Side by side

### 5.1 Capability

"M5" = measured on this Mac. wgpu-DX12 and wgpu-Vulkan columns are from
wgpu-hal's source; nothing was run on Windows or Linux.

| Capability | GL 4.1 (macOS) | GL 4.5+ (Windows/Linux) | wgpu-Metal | wgpu-DX12 | wgpu-Vulkan |
| --- | --- | --- | --- | --- | --- |
| Uniform buffers; size per binding | Yes; 65,536 [M5] | Yes | Yes; buffer size | Yes; **65,536** | Yes; device |
| Loose uniforms set by name | Yes; 1,024 vectors per stage [M5] | Yes | **No** | No | No |
| Base vertex / base instance | Yes / **No** [M5] | Yes / Yes (4.2) | Yes / Yes | Yes / Yes | Yes / Yes |
| Indirect; multi-draw indirect | Yes / **No** [M5] | Yes / Yes (4.3) | Yes / looped on the CPU | Yes / native | Yes / native |
| Texture arrays, cube arrays, 3D | Yes; 2,048 layers [M5] | Yes | Yes; 2,048 [M5] | Yes; 2,048 | Yes |
| BC1–BC5 | Yes [M5] | Yes | Yes [M5] | Yes | By device |
| BC6H / BC7 | **No** [M5] | Yes (4.2) | Yes [M5] | Yes | By device |
| `RGBA16F` targets, float textures, sRGB | Yes [M5] | Yes | Yes [M5] | Yes | Yes |
| 32-bit float depth | Yes [M5] | Yes | Yes [M5] | Yes | Yes |
| Clip depth 0..1 (reversed-Z precision) | **No** (`glClipControl` absent) [M5] | Yes (4.5) | Always | Always | Always |
| Compute, storage buffers | **No** [M5] | Yes (4.3) | Yes | Yes | Yes |
| Tessellation, geometry shaders | Yes [M5] | Yes | **No** | **No** | **No** |
| Buffer textures | Yes | Yes | **No** | No | No |
| Occlusion sample counts | Yes | Yes | **Boolean** | Boolean | Boolean |
| Timer queries | Yes [M5] | Yes | Pass boundaries [M5] | Yes | Yes |
| Persistent mapped buffers | **No** [M5] | Yes (4.4) | `Queue::write_buffer`; `MAPPABLE_PRIMARY_BUFFERS` | same | same |
| Sampler objects; per-stage count | Yes; 16 units for texture + sampler together [M5] | Yes; ≥ 16 units | Always separate; **96 textures, 16 samplers** [M5] | 16 samplers on tier 1, else 2,048 | Device |
| Vertex attributes | 16 [M5] | ≥ 16 | 31 [M5] | 30 | Device |
| Colour targets | 8 [M5] | ≥ 8 | 8; 64 bytes per sample [M5] | 8 | Device |
| Wireframe (`LINE` polygon mode) | Yes | Yes | Yes [M5] | Yes | By device |
| Mip generation call | Yes | Yes | **No** | No | No |
| Errors | `glGetError` polling; no `KHR_debug` [M5] | `KHR_debug` (4.3) | Validation with messages, error scopes, labels | same | same |
| Saved shaders | 0 program binary formats [M5] | `glProgramBinary` | Metal's own cache: 325 ms → under 1 ms [M5]; no `PIPELINE_CACHE` | none in wgpu | `PIPELINE_CACHE` |
| Shader language taken | GLSL 4.10 | GLSL 4.50–4.60 | WGSL, GLSL 450 (naga), SPIR-V, naga IR; MSL passthrough | same; HLSL / DXIL passthrough | same; SPIR-V passthrough |
| Anisotropy | 16× [M5] | Yes | Yes | Yes | Yes |
| Status | Deprecated 2018, frozen at 4.1 [web] | Current | Current | Current | Current |

### 5.2 Migration cost by area

"A" = stay on GL and build the level renderer there. "B" = move to wgpu. The
evidence column is counts from the tree; no effort is estimated.

| Area | Evidence | A (GL) | B (wgpu) |
| --- | --- | --- | --- |
| HLSL emit back end | `src/core/hlsl/emit.rs` 2,521 code lines, 227 `format!`; one version line | Unchanged for what exists. New entries (world vertex types, lightmapped entries) are the same work on either option. Uniform blocks optional | Items 1–10 of §3.3.5: about ten emission sites plus the caller's uniform packing. Shown possible on the finished text: 99.1% of 2,464 stages (§3.3.6) |
| Patches on emitted text | `gen3/shaders/pass.rs` 455 lines, exact-string anchors (`:52-238`) | Unchanged | Kept if the output stays GLSL; re-anchored where spellings change (`out vecN name;` gains a `layout`) |
| CE / H2 translators | `src/core/shader_translate` 1,842 lines; helpers with `sampler2D` parameters; `#define` registers; `#version 330` | Unchanged | Same class of change as the emitter; **untested** (no corpus) |
| Hand-written shaders | 42 files, 1,408 lines; roughly 150–350 more lines in Rust strings; 59 combined samplers, 151 loose uniforms, 13 `bool` uniforms | Unchanged | Each rewritten to GLSL 450 with bindings, or to WGSL. All utility-sized (largest 180 lines) |
| GL toolkit | `gl/`: 17 files, 3,520 lines, 208 call sites | Grows: uniform buffers, compressed uploads, sampler objects, indirect draws are all unused today (§1.3) | Replaced: targets, textures, uploads, programs → pipelines and bind groups, queries, state |
| Shared renderer | `renderer/`: 7 files, 3,939 lines, 279 call sites | Rewritten for levels on either option (00 §11 obstacles 1, 7, 10) | Rewritten against wgpu |
| Each game's pipeline | Files naming `glow::` / lines in them / call sites: gen3 17 / 6,791 / 246; h4 14 / 4,226 / 239; dx9 6 / 1,765 / 67; ce 7 / 1,789 / 48; h2 5 / 1,472 / 40; h3 5 / 1,022 / 46; reach 6 / 1,276 / 27; particles 2 / 556 / 94; decorators 4 / 1,671 / 90; common 3 / 1,017 / 56 | Pass order and state calls can stay; per-draw cost work is the same on either | Every one of these 69 files; the imperative state (`PassState` in 22 files, 73 `disable` / 64 `enable` / 40 `color_mask` / 37 `depth_mask` sites) becomes pipeline keys; 78 uniform-by-name lookups become buffer layouts; occlusion counts, buffer textures, mip generation and blits need replacements (§3.3.3) |
| Harness | `harness/`: `gl.rs` 518, `gl_win.rs` 140, `gl_state.rs` 90, `shot.rs` 1,628, `sweeps.rs` 611, `frame_cost.rs` 703; 60 `headless_gl` sites, 36 `shoot` sites; macOS and Windows only | Unchanged | New headless device and read-back (§3.5); could add Linux |
| Gates | G-px (pixel hashes), G-gl (GL state left), G-calls (log of 24 GL entry points), feedback-loop check | Unchanged | G-px re-blessed (another rasteriser); G-gl and G-calls have no meaning and would need a successor (a recorded pass / pipeline / draw list); the feedback-loop check becomes wgpu validation |
| Shader tests | `glslangValidator` link checks (`gl/glslang.rs`), `BABOON_SHADER_DUMP`, driver sweeps (`harness/sweeps.rs`) | Unchanged | naga in-process replaces glslang for compile checks; the sweeps would create pipelines (as §3.3.7 did) |
| Snapshot | `renderer/snapshot.rs` 720 lines, `snapshot.rs`; 5 `read_pixels` sites; tiles ≤ 4,096 | Unchanged | Read-back by buffer map; tiling logic keeps |
| Rest of the app | 3 sites (§3.7); fork patch of 55 lines | Fork stays "until egui releases the change" | 3 sites change; fork dropped |
| Platform ceiling for levels | §2.1 | macOS: no BC6H/BC7, no MDI, no compute, no storage buffers, no 0..1 clip depth, 16 texture units; Windows/Linux reach those only on a second, 4.5 path that macOS CI cannot test | No tessellation; boolean occlusion; 16 samplers per stage on Metal; cold pipeline compiles |

## 6. Not established

- **Windows and Linux.** Nothing was run there. That naga's HLSL compiles under
  FXC or DXC, and that Vulkan drivers accept the SPIR-V (it passes
  `spirv-val`), is unverified; so are DX12's and Vulkan's pipeline timings.
- **Pictures.** No frame was drawn through wgpu. "A pipeline was made" is not
  "it draws what GL draws"; matrix conventions, `gl_FragCoord` origin, clip
  depth and texture origin were not compared.
- **CE and H2 shaders through naga.** No corpus; only their helper shapes were
  probed.
- **Cold compile in parallel.** Whether Metal compiles pipelines concurrently
  when asked from several threads, and what a cold level costs in wall time.
- **Apple GL on Intel and AMD Macs.** The extension list and limits are this
  M5's.
- **wgpu's GL backend** (the fallback on machines without Vulkan or DX12):
  which features it reports, and whether translated shaders survive naga's
  GLSL *writer*.
- **eframe's wgpu integration under Baboon's own use** (several viewports,
  tiles, repaint rules, window restore): not examined.
- **Newer naga.** Whether the SPIR-V writer panic, `textureGather`, `modf` /
  `frexp` or the `do … while` lowering are fixed after 30.0.2 was not checked.
- **GitHub runners.** What Metal device a hosted macOS runner exposes; what the
  Windows runner's GL is for the existing WGL harness.
- **Binary size and build time on the app.** Measured only for the scratch
  program on macOS.
- **The 1,709 pass combinations the emitter itself does not translate**
  (`glsl-corpus/FAILURES.tsv`) are outside every number here.

## 7. Where the evidence is

All under `/private/tmp/claude-501/s/040677744439/scratchpad/r0-backend/` (a
scratch folder: a reboot can clear it).

| File | What |
| --- | --- |
| `probe/run.py`, `probe/run-all.txt`, `probe/out/`, `probe/results.json` | The 277 construct probes, their verdicts, each input and each writer's output |
| `probe/rewrite.py` | The mechanical rewrite and corpus runner (levels 0–6) |
| `probe/corpus-l0.txt` … `probe/corpus-l6.txt` | Per-level counts and failure classes |
| `probe/corpus-l6/` | Every rewritten stage with naga's WGSL, MSL, HLSL and SPIR-V for it; `results.json` |
| `probe/spirv-val.txt`, `probe/glslang2.txt`, `probe/glslang-rt.txt` | The cross-checks |
| `probe/glcaps.py`, `probe/glcaps.txt` | This Mac's GL 4.1 context: extensions, limits, live uploads and targets |
| `wgpu-probe/` (source), `wgpu-probe-full.txt` | The wgpu test program and its full output |
| `naga/bin/naga` | naga-cli 30.0.2 |

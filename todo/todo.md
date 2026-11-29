# Baboon — todo

Work that is known, understood and deliberately not done yet. Each entry says
what is missing, how much it costs, and what implementing it would involve, so
that picking one up does not mean rediscovering it first.

---

## Port Tags: show exactly what was ported

**What is missing:** after a port, the folder tab at the destination
selects one level deep: the tags that landed directly there and the
subfolders holding the rest. A subfolder that already held other tags is
selected whole, so a bulk action on the selection takes those too. A Tree
view tab already open there gets no selection, as Tree view selects one
row at a time. Neither shows every ported tag on its own.

**What implementing it involves:** a "Show ported tags" button in the Tags
Ported window, opening a folder tab filtered to exactly the landed tags
(as search results are, across subfolders), so each is listed and can be
acted on in bulk. `copy.landed` already holds every landed path.

---

## Model Preview: an imposter's own lighting and pose (Reach, Halo 2 Anniversary)

**What is missing:** each imposter vertex carries a BRDF (`raw imposter
data`: diffuse, ambient, specular, shininess), but the preview
(`load/imposter.rs`) draws only the diffuse, scaled to display range, as
flat colour per triangle. The imposter isn't posed either.

**What implementing it involves:** a shading pass reading the other BRDF
terms, and binding the imposter to the model's nodes through its `node
maps` so it takes the model's animation.

---

## Model Preview: the gravity hammer's LOD model draws blank in Textured

**What is missing:** `objects\weapons\melee\gravity_hammer\gravity_hammer.model`
(Halo 3) with **LOD Model** ticked draws nothing in Textured mode but two
dots; Solid and Wireframe draw it, and `lod_gravity_hammer.render_model`
opened alone draws textured. The LOD is an alpha-tested card (28 vertices, 16
triangles). OpenGL raises 0x501 (invalid value) while drawing it merged.
Vertices, UVs and textures were compared merged against alone and match, so
the fault is in how the merged batch's material is bound, not the data. The
cruiser's LOD swaps correctly. Predates the LOD Model checkbox.

**What implementing it involves:** find the GL call raising 0x501 in the
merged draw (likely a texture unit or sampler index from the appended
material) and compare with the standalone path.

---

## Model Preview: a weapon's first-person skeleton (Campaign Evolved)

**Status:** not implemented. A Campaign Evolved weapon's `first person
skeleton model` (`skel`) is ignored; the third-person `.model`'s `skeleton
model` already gives the preview its nodes, markers and regions
(`campaign_evolved/meshes.rs`). A skeleton model has no geometry, so showing
it means drawing its armature beside the weapon's, once there is a use for
it.

---

## Drag and drop: spring-loaded folders and edge scrolling

**Status:** not implemented. Flat view drags drop onto folder rows (Flat and
Tree view, and the navigation pane), folder tab headers and other open folder
panes of the same kit.

- **Spring-loading.** Hovering a folder row (or a tab) for about a second while
  dragging would open it, so a drop can go deeper than what is on screen. It
  changes panes under the pointer mid-drag, so it wants its own design pass.
  The hover time and a short visual countdown on the row are the open questions.
- **Scrolling at the edges.** The navigation tree is long; dragging near its top
  or bottom edge should scroll it, as editors do, so a far folder can be
  reached without dropping first.

Both go through `browser/drag_move.rs`: a target is `drop_target` with the
target's rect, its folder and whether the pointer is over it.

---

## Script paths in Halo 2 Anniversary Multiplayer and Halo 4

**Status:** not implemented. Their Rename, Move and Delete windows say scripts
aren't checked.

Rename, Move and Delete fix tag paths in mission scripts for Halo CE to Reach
(`src/core/script_paths`). Halo 2 Anniversary Multiplayer and Halo 4 keep their
script text in `hs_source_file` tags, listed in the scenario's `source file
references` block, rather than in `data\...\scripts\*.hsc`. Supporting them
means reading that block, then reading and rewriting each tag's text the way
`scenario_hs_source_file` tags are handled now; the matching and type lookup are
the same. Their script docs are already bundled.

---

## Script paths whose type the script docs don't give

**Status:** partly handled. Such a line is counted as "can't fix" (Rename/Move)
or "may break" (Delete) only when the path could mean more than one tag.

A path's tag type comes from the function it is passed to, read from the bundled
script docs. Paths passed through a generic expression (`begin`, `if`, a script's
return value, `set` on a global), or to a function the docs lack, have no type.
A sample of Halo 2's 03a scripts had none, but user scripts may. Inferring a type
from a global's declaration when the path is assigned with `set`, or from a
script's declared return type, would cover most of what remains.

---

## Blueprint-inherited meshes in level export

**Status:** not implemented. Counted, not silently dropped.

### What is missing

A level export reads a `StaticMeshComponent`'s mesh from its own `StaticMesh`
property. Some components do not have one: they are Blueprint subobjects that
inherit the mesh from their class default object, which lives in the Blueprint's
own package rather than in the cell being read. Those placements are skipped.

`src/app/chimp/level.rs` counts them as `LevelSkips::inherited_mesh`, in the arm
that distinguishes "the property is there and did not resolve"
(`unresolved_mesh`) from "there is no property at all" (`inherited_mesh`):

```rust
Err(()) => {
    if property(block, "StaticMesh").is_some() {
        skips.unresolved_mesh += 1;
    } else {
        skips.inherited_mesh += 1;
    }
    continue;
}
```

### What it costs

Measured over all 2,334 cells of Campaign Evolved's C10:

| | placements | share |
| --- | --- | --- |
| `inherited_mesh` | 1,675 | 0.56% |
| `unresolved_mesh` | 225 | 0.08% |
| **total skipped** | **1,900** | **0.64%** |

Against 296,399 placements exported successfully. So this is a long tail, not a
hole — but it is 1,675 props that are in the game and not in the export, and
which ones is not currently reported.

### What implementing it involves

1. Resolve the component's owning class. The export's class is already resolved
   (`world.class_key`), but a Blueprint-generated class needs following to the
   package that defines it.
2. Load that package and find its class default object.
3. Read the CDO's `StaticMesh` property, and use it for any component of that
   class that has none of its own.
4. Cache per class. A Blueprint used a thousand times must not be loaded a
   thousand times — the level walk is 0.7s and this could easily undo that.

The reading side is the whole job; once a package name comes out, the rest of
the export path already handles it like any other mesh.

### Why it was left

It is a different problem from reading a cell: it means resolving and loading
*other* packages while walking, which is the first thing in the level path that
reaches outside the cell it is reading. At 0.56% it was never the thing standing
between the exporter and a usable level.

---

## Single full-level `.blend` master

**Status:** builds and loads headless; not verified interactively.

`c10_single_master_00.blend` places all 296,399 of C10's placements in one file
— 20 MB, since a master holds placements and links rather than geometry. It
opens headless with all 745 meshes library-linked and every object intact.

What is unknown is whether it is *workable*: 296,399 objects in the depsgraph
and draw manager is a different question from parsing them, and only opening it
in the UI answers it.

This decides a default. The Blender export currently does not split, on the
grounds that a master is cheap; if the viewport cannot cope, the placement
budget in `src/app/chimp/level_segment.rs` wants lowering and the format's
default in the export prompt should change with it.

Needs its own session — it is a measurement task, not a code change.

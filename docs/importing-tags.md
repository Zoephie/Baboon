# Importing tags

**File → Import Tags…**, or right-click a folder and choose **Import tags
here…**, brings tags into the kit you have open. The same window handles
every source:

- **Another game's kit**: the tags are converted (see the README's
  *Importing tags from another game*).
- **Another kit of the same game**, or **a downloaded folder** of its tags
  (a tag package from Nexus Mods, say): the tags are copied as they are.
  The **From** list shows this kit's game first, marked "copied as they
  are". Baboon picks it when the source is inside a configured kit of this
  game, or when the tags' layout says so.

Downloads must be extracted first; zip files aren't read yet.

## Copying into another kit

From the kit the tags are in, three ways lead to the same window, opened in
the other kit with the tags already picked:

- **Copy to Another Kit...** on a tag or folder's right-click menu lists the
  other kits of this game: the open ones, then the configured ones (Editing
  Kits in Settings). A kit that isn't open is opened first, and Import Tags
  follows once it has loaded. A read-only kit is listed but can't be
  chosen; hover it for why.
- **Drag** a tag or folder from Flat view onto another kit's tab. One item
  at a time; the label beside the pointer says where it goes, or why it
  can't (another game, a read-only kit).
- With two kits side by side, **drag** a tag or folder from Flat view onto
  a folder in the other kit (a folder row, a folder tab, or the open space
  of a Flat view showing it). The label says "Copy to shared in Halo 3",
  and the destination starts inside that folder. Holding Ctrl makes no
  difference: between kits it is always a copy.
- **Copy To** on a folder, or **Copy** on a selection, with a folder picked
  inside another kit: the tags land in that folder.

Moving into another kit isn't offered: copy the tags there, then delete
them here. A folder picked outside every kit Baboon knows says so in the
status bar.

## Where copied tags land

A source's tag paths are measured from its `tags` folder: the configured kit
it is in, the closest folder called `tags` above it, or, for a folder with a
`tags` folder inside (a package holding `tags` and `data` side by side), that
`tags` folder. A loose folder with no `tags` folder around it keeps its own
name.

Opened from the menu, or from another kit, the destination starts at the
same path the tags have in their own kit, so `objects\weapons\rifle` lands
at `objects\weapons\rifle`. Opened on a folder, it starts inside that folder,
keeping the source folder's name. An empty destination is the top of the
tags folder. Change it to put the tags anywhere; the review is checked again
when you leave the box.

A folder whose own folders are this kit's top-level ones (a mod packed as
`MyMod\objects` and `MyMod\levels`) looks like a whole tags folder: the
review says so, and **Import at the Top of the Tags Folder** puts its
folders beside the kit's own instead of inside `MyMod`.

Only tags, and a package's `data` files (see [Data files](#data-files)),
are copied. Other files, such as a readme, are left where they are.

Tags that are already in this kit can't be imported into it; use Copy or
Move for those.

## The review

As soon as the source and destination are known, the window checks every
tag against the kit and says how many are new, how many are already here and
identical (they are left as they are), and how many are already here and
different.

Each different tag gets a row with its sizes and dates, and **Replace**,
**Skip** and **Keep Both**. Nothing is chosen for you: **Import** stays
unavailable, and its hint says how many are left, until every row has an
answer. **Apply this choice to all remaining conflicts** gives the rows after
the one you click the same answer (Skip in place of Replace where a folder is
in the way).

- **Replace** puts the incoming tag in place of the kit's. The kit's tag goes
  to its Deleted Tags folder (see [Deleted tags and folders](file-recovery.md)),
  one batch per import.
- **Skip** leaves the kit's tag. References in the incoming tags to that path
  then name the kit's tag.
- **Keep Both** gives the incoming tag a numbered name, `rifle_2.weapon`,
  then `rifle_3.weapon`, skipping names the kit or the import already uses,
  so a mod's version can sit beside your own.

A row whose tag is open with unsaved edits says so. With Replace chosen it
says that replacing discards those edits; after the import, its tab closes.
An open tag without edits reloads from disk, as any changed file does.

## Data files

A package holding `tags` and `data` side by side brings its `data` folder too:
the models, bitmaps and other source files its tags were built from. The
review has a **Copy its data files too** box, ticked by default, with the same
counts as for tags. Data files follow the tags into the kit's own `data`
folder: data that sat beside a folder of tags lands beside it again, wherever
the tags land, and any other data keeps its path.

A data file the kit already has, with different contents, gets a row with
**Replace**, **Skip** and **Keep Both**, as a tag does, and Import waits for
an answer. **Apply this choice to all remaining conflicts** reaches the data
rows too. A replaced data file goes to the same Deleted Tags batch as the
replaced tags, under `data`. Untick the box to leave the data files out.

The summary counts them: "142 imported · 3 replaced (in recovery folder) ·
40 data file(s), 1 replaced".

## References

The review reads every incoming tag's references and sorts each one:

- **A tag in the set**: it follows that tag. When the tags land somewhere
  other than their path in the source, or a tag is kept under a numbered
  name, every incoming tag that names it is updated.
- **A tag this kit already has**: left alone.
- **Neither**: listed under **Missing tags**, with the path the reference
  expects and the tags that need it (hover a row for all of them). A
  missing tag that the source's own tags folder has, outside what you
  picked, is marked "in the source, not picked": pick a folder further up
  to bring it along. The import still runs either way; those references
  stay as they are, and the summary counts them ("6 missing references").

Only the incoming copies are edited, never tags already in the kit, and
never the source.

### Where the tags expect to live

A folder taken out of its kit's tree (a download holding just
`rifle\rifle.weapon` and friends, whose references name
`objects\weapons\rifle\rifle`) is recognised from those references. The
review says where the tags expect to live, with **Put Them There** to set
the destination to it, and their references to each other are treated as
pointing at the set, so they are fixed for wherever the tags land. This only happens when none of the set's references already
name it at its plain path.

## Safety

The import is one journalled operation, like a folder merge. If a tag can't
be written, or you choose **Cancel** while it runs, every tag copied so far
is taken out and replaced tags are put back, so a package is never half
installed. A replaced tag that changed after the review stops the import
before anything is written.

When it finishes, the window shows a summary, such as "142 imported ·
3 replaced (in recovery folder) · 2 already here", and the browser shows the
new tags.

A folder tab opens at the destination (or comes forward, if one is already
open there) with what the import added selected: its tags, and the folders
holding the rest. A conversion does the same, at the folder holding every
tag it wrote. The selection appears once the kit's listing has refreshed.

## Undo Import

A same-game import can be taken back in one step: **Undo Import** beside the
summary, or in the **Edit** menu. Every tag and data file it added is
removed, and every one it replaced is put back (its copy leaves the Deleted
Tags folder). It is the only file operation Baboon can undo this way.

It is offered until Baboon closes or another file operation starts (another
import, a rename, a move or copy, a delete). It refuses, saying why, when a
file the import wrote has changed since, or when an imported tag is open with
unsaved edits: save or discard them, then try again. Edit > Undo still undoes
edits inside a tag, as before.

# Porting tags

**Port Tags** brings in tags of the game your kit is for, from another kit of
that game or a download, and copies them as they are. Nothing is converted.
(Tags from another game are converted by **Import Tags**; see
[Importing tags](importing-tags.md).)

Open it from:

- **File → Port Tags…**
- **Port tags here…** on a folder's right-click menu. The tags land inside
  that folder.
- **Port to Another Kit…** on a tag or folder's right-click menu, in the kit
  the tags are in (see [Porting into another kit](#porting-into-another-kit)).

Downloads must be extracted first; zip files aren't read yet.

## The window

**Source** is what you're porting: a tag, a folder of tags, a whole kit, or a
downloaded package. Its first dropdown says where you pick it from:

- **Choose Folder**: a folder of tags, a download, or a whole kit. Paste a
  path, or use the folder button.
- **Choose Tag**: one tag file.
- **Editing Kit**: a folder or tag in one of your editing kits of this
  game: those open in Baboon, marked "open" and listed first, and those set
  up under Editing Kits in Settings.

For a folder or tag, the second dropdown is the game the tags are from. When
Baboon knows it, from the kit they're in or from the tags themselves, it is
shown greyed out, with where it knows it from at its right. When it can't
tell, it assumes your kit's game, and you can change it. For a kit, the
second dropdown picks the kit, and the path below is inside it: type one (it
suggests paths in an open kit) or use the folder button, which opens in that
kit. Your own kit can't be picked; hover it for why. The X clears the source.

**Destination** says which kit the tags go into, and where in it. Its
dropdown shows the kit Port Tags is in and lists your other editing kits of
the game, the open ones marked. Picking another kit moves Port Tags there,
with the source and your choices kept. Below is the folder in the kit, as a
path. It suggests a folder as you type; hover it for the full path. Use the
folder button to pick one, or the X for the top of the tags folder.

The window can be made taller: the Missing References and Conflicts boxes
take the room.

If the source's tags are from another game, an amber **Tag Conversion**
banner says so, with **Open in Import Tags** to convert them instead.
Otherwise a green **Tag Compatibility** banner says they're copied as they
are.

**Porting N Tags** says how many are new, how many are already here and
identical (they're left alone), and how many are already here but different.
A package's data files are counted too.

Two boxes follow when they have something to show.

### Missing References

These are tags that the ported tags reference, but that neither the port nor
your kit has. Each row says whether the source has it ("in the source") or
not ("not in the source"). Hover a row for the tags that need it.

The list follows the references all the way down: for each missing tag the
source has, it also lists what that tag needs, and so on. It shows the same
tags under both options, so you can see what Include These would bring before
choosing it.

The dropdown at the bottom decides what happens to them:

- **Fix Later** ports without them. Afterwards, **Fix Dependencies of Ported
  Tags** is offered (see [Afterwards](#afterwards)). Rows that only a tag
  Include These would port needs are greyed, as they don't matter then.
- **Include These** ports the ones the source has too, at their own paths,
  and the tags those reference in turn. It is only available when the source
  has at least one. The included tags are listed as "included", and the
  counts above include them. Rows still "not in the source" are what the
  port will be missing.

### Conflicts

These are tags, and a package's data files, that your kit already has with
different contents. Rows with unsaved edits in an open tab say so. The
dropdown at the bottom decides what happens to all of them:

- **Replace All**: the ported tags take their places. Your kit's go to its
  Deleted Tags folder (see [Deleted tags and folders](file-recovery.md)), one
  batch per port. Where a folder has the tag's name, the ported tag gets a
  numbered name instead.
- **Skip All**: your kit keeps its own. References in the ported tags to
  those paths then point at your kit's tags.
- **Keep Both**: the ported tags get numbered names, such as
  `rifle_2.weapon`, so they sit beside your own.
- **Decide for Each** (the default): after you click **Port**, a window asks
  about each conflict in turn. It shows the incoming and existing file's
  size and date, with **Replace**, **Skip** and **Keep Both**, and
  **Apply this choice to all remaining conflicts**. **Cancel** goes back to
  Port Tags without porting anything.

Replacing a tag that is open with unsaved edits discards those edits, and its
tab closes after the port. An open tag without edits reloads from disk.

### Hints

Amber banners appear when Baboon thinks the destination could be better:

- **These Tags Expect to Live Elsewhere**: a folder taken out of its kit's
  tree (a download holding `rifle\rifle.weapon`, whose references name
  `objects\weapons\rifle\rifle`). **Put Them There** sets the destination to
  where they belong. Either way, their references to each other are fixed
  for wherever they land.
- **This Looks Like a Whole Tags Folder**: the source's folders are your
  kit's own top-level ones (a mod packed as `MyMod\objects` and
  `MyMod\levels`). **Port at the Top** puts them beside your kit's folders
  instead of inside `MyMod`.

## Where ported tags land

A source's tag paths are measured from its `tags` folder: the configured kit
it is in, the closest folder called `tags` above it, or, for a folder with a
`tags` folder inside (a package holding `tags` and `data`), that `tags`
folder. A loose folder with no `tags` folder around it keeps its own name.

Opened from the menu or another kit, the destination starts at the same path
the tags have in their own kit, so `objects\weapons\rifle` lands at
`objects\weapons\rifle`. Opened on a folder, it starts inside that folder,
keeping the source folder's name. The review is checked again when you leave
the box.

Only tags, and a package's data files, are copied. Other files, such as a
readme, are left where they are. Tags already in your kit can't be ported
into it; use Copy or Move for those.

## Data files

A package holding `tags` and `data` side by side brings its `data` folder too:
the models, bitmaps and other source files its tags were built from. **Port
its data files too**, in the Source box, is ticked by default. Data files
follow the tags into your kit's own `data` folder: data that sat beside a
folder of tags lands beside it again, and other data keeps its path. Data
files your kit already has with different contents join the Conflicts box.
Untick the box to leave them out.

## References

Every reference in the ported tags is sorted:

- **A tag in the port**: it follows that tag. When tags land somewhere other
  than their path in the source, or get numbered names, every ported tag that
  names them is updated.
- **A tag your kit already has**: left alone.
- **Neither**: listed under Missing References.

Only the ported copies are edited, never tags already in your kit, and never
the source.

## Porting into another kit

From the kit the tags are in, these all open Port Tags in the other kit with
the tags already picked:

- **Port to Another Kit…** on a tag or folder's right-click menu lists the
  other kits of this game: the open ones, then the configured ones (Editing
  Kits in Settings). A kit that isn't open is opened first. A read-only kit
  is listed but can't be chosen; hover it for why.
- **Drag** a tag or folder from Flat view onto another kit's tab, one item
  at a time. The label beside the pointer says where it goes ("Port to Halo
  3"), or why it can't.
- With two kits side by side, **drag** onto a folder in the other kit. The
  label says "Port to shared in Halo 3", and the destination starts inside
  that folder.
- **Copy To** on a folder, or **Copy** on a selection, with a folder picked
  inside another kit.
- In Port Tags, the Destination's folder button, with a folder picked inside
  another kit of this game, moves the port to that kit.

Moving into another kit isn't offered: port the tags there, then delete them
here.

## Safety

A port is one journalled operation, like a folder merge. If a tag can't be
written, or you click **Cancel** while it runs, every tag copied so far is
taken out and replaced tags are put back, so a package is never half
installed. A replaced tag that changed after the review stops the port before
anything is written.

## Afterwards

The window shows what the port did, such as "142 ported · 3 replaced (in
recovery folder) · 2 already here". A folder tab opens at the destination,
or comes forward if one is already open there, with the ported tags
selected.

**Undo Port** takes the whole port back in one step: every tag and data file
it added is removed, and every one it replaced is put back. It is also in the
**Edit** menu as **Undo Import**. It is offered until Baboon closes or
another file operation starts, and refuses, saying why, when a file the port
wrote has changed since or is open with unsaved edits.

When references were left missing, **Fix Dependencies of Ported Tags** runs
Fix Tag Dependencies over just the ported tags: each missing reference is
pointed at a tag of the same name and type elsewhere in your kit, where there
is exactly one. The window says how many were fixed and how many had no
match or several, and the Terminal lists each one. Undo Port takes these
fixes back too. Baboon needs the kit's index for this; if it is still being
rebuilt after the port, the window says to try again shortly.

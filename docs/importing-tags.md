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

## Where copied tags land

A source's tag paths are measured from its `tags` folder: the configured kit
it is in, the closest folder called `tags` above it, or, for a folder with a
`tags` folder inside (a package holding `tags` and `data` side by side), that
`tags` folder. A loose folder with no `tags` folder around it keeps its own
name.

Opened from the menu, the destination starts at the same path the tags have
in their own kit, so `objects\weapons\rifle` lands at
`objects\weapons\rifle`. Opened on a folder, it starts inside that folder,
keeping the source folder's name. An empty destination is the top of the
tags folder. Change it to put the tags anywhere; the review is checked again
when you leave the box.

Only tags are copied. Other files (a readme, a package's `data` files) are
left where they are.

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

## References

References between the incoming tags follow them: when the tags land
somewhere other than their path in the source, or a tag is kept under a
numbered name, every incoming tag that names it is updated. Only the incoming
copies are edited, never tags already in the kit, and never the source.
References to anything outside the incoming set are left as they are.

## Safety

The import is one journalled operation, like a folder merge. If a tag can't
be written, or you choose **Cancel** while it runs, every tag copied so far
is taken out and replaced tags are put back, so a package is never half
installed. A replaced tag that changed after the review stops the import
before anything is written.

When it finishes, the window shows a summary, such as "142 imported ·
3 replaced (in recovery folder) · 2 already here", and the browser shows the
new tags.

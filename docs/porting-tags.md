# Porting tags

**Port Tags** brings in tags from another kit or a download. Tags of the
game your kit is for are copied as they are; another game's are converted
for your kit as they're ported (see [Converting another game's
tags](#converting-another-games-tags)).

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
- **Editing Kit**: a folder or tag in one of your editing kits: those open
  in Baboon, marked "open" and listed first, and those set up under Editing
  Kits in Settings. Your kit's own game comes first, then each game whose
  tags convert into it, named beside the kit. A kit of another game is
  converted from.

For a folder or tag, the second dropdown is the game the tags are from. When
Baboon knows it, from the kit they're in or from the tags themselves, it is
shown greyed out, with where it knows it from at its right. When it can't
tell, it assumes your kit's game, and you can change it. For a kit, the
second dropdown picks the kit, and the path below is inside it: type one (it
suggests paths in an open kit) or use the folder button, which opens in that
kit. Your own kit can't be picked; hover it for why. The X clears the source.
How many tags there are is left to the summary; under the path the
Source only notes a folder with no tags, or files in it that aren't tags.

**Destination** is always the kit Port Tags was opened in. Its two
dropdowns read Editing Kit and that kit, greyed out, so its rows line up
with the Source's. To port into another kit, open Port Tags there (see
[Porting into another kit](#porting-into-another-kit)). Below is the folder
in the kit, as a path. It suggests a folder as you type; hover it for the
full path. Use the folder button to pick one in this kit (a folder outside
it is refused), or the X for the top of the tags folder. A typed path that
would leave the kit's tags folder (with `..`, a drive or a leading `\`) is
refused too, and so is any tag a reference would put there.

The window can be made taller: the box of tabs takes the room.

A banner says how the tags come across: **copied** as they are when
they're your kit's game, or **converted** to it as they're ported when
they're another game's, with anything it has no place for listed below. The
window and its summary use those two words throughout. Its colour says how
far apart the two games' engines are, taking them in families: Halo CE;
Halo 2; Halo 3 and ODST; Reach, Halo 4 and H2A multiplayer.

- **Green, Full Tag Compatibility** for the same game, and **Good Tag
  Compatibility** for one family, such as ODST
  into Halo 3. Most tags convert in full.
- **Amber, Major Engine Differences**: neighbouring families, such as Halo 2
  into Halo 3, and Campaign Evolved with Reach. Baboon converts what it can.
- **Red, Engines Far Apart**: two or more families apart, such as Halo 2
  into Reach. Expect many tags to be left out or lose fields. You can still
  port them.
- **Red, No Tag Conversion**: Baboon can't convert that game's tags into
  your kit's yet.

Baboon converts each tag straight across when it can. When it can't, it
converts it a step at a time through the games between, such as Halo 2 to
Halo 3 to Reach. Once the tags are converted, the banner says how many
of those being ported went that way, and through which games: they've been
through more than one conversion.

A box follows with a tab for each list, each with its count: **All Tags**
first, then those with something to show: **Conflicts** and **Missing
References**, and for a conversion, **Can't Port** and **Field Losses**. It
opens on All Tags; click a tab to switch.

At the bottom, above Port, **Porting N Tags** sums up what your choices above
come to: how many are new, how many are already here but have changes
(listed under Conflicts), how many referenced tags come along, and how many
you unticked. For another game's tags it also says how many convert in
full, how many leave some fields behind, and how many can't be ported.
Between near games, such as ODST and Halo 3, most convert in full. It
reads "Updating…" while a change you made is checked.

### All Tags

Every tag you picked, each with a checkbox, all ticked to start with. Untick
the ones you don't want after all, say when you picked a whole character
folder but only need some of it. The checkbox at the bottom ticks or unticks
them all. Each row says whether the tag is new, already here, or already
here with changes.

An unticked tag is left out of everything: the counts, Conflicts, Field
Losses and the port. Nothing else is unticked with it. If a tag you're still
porting references it, it shows under Missing References like any other
tag the port is missing, and its row here says "needed by" how many.

Conflicts and Missing References each have a dropdown at the bottom, and
both choices apply whichever tab is showing. Neither has a default: each
starts on **Choose…**, as the tab that isn't showing would otherwise hide
what it was set to. The one exception: when the source has none of the
missing tags, there is nothing to choose, so Missing References reads
**Fix Later** by itself. A tab still waiting for an answer has an amber dot, and
**Port** stays unavailable until every such tab has one. The footer names
them all, such as "Action required on Conflicts and Missing References". Answers are kept when you change the source or destination, even if
a list goes away and comes back. Can't Port and Field Losses are there to
read: there is nothing to choose on them.

### Conflicts

These are tags that your kit already has with different contents. Rows with unsaved edits in an open tab say so. The
dropdown at the bottom decides what happens to all of them:

- **Replace All**: the ported tags take their places. Your kit's go to its
  Deleted Tags folder (see [Deleted tags and folders](file-recovery.md)), one
  batch per port. Where a folder has the tag's name, the ported tag gets a
  numbered name instead.
- **Skip All**: your kit keeps its own. References in the ported tags to
  those paths then point at your kit's tags.
- **Keep Both**: the ported tags get numbered names, such as
  `rifle_2.weapon`, so they sit beside your own.
- **Decide for Each**: after you click **Port**, a window asks
  about each conflict in turn. It shows the incoming and existing file's
  size and date, with **Replace**, **Skip** and **Keep Both**, and
  **Apply this choice to all remaining conflicts**. **Cancel** goes back to
  Port Tags without porting anything.

Replacing a tag that is open with unsaved edits discards those edits, and its
tab closes after the port. An open tag without edits reloads from disk.

### Missing References

These are tags that the ported tags reference, but that neither the port nor
your kit has. Each row says whether the source has it ("in the source") or
not ("not in the source"). Hover a row for the tags that need it.

The list follows the references all the way down: for each missing tag the
source has, it also lists what that tag needs, and so on. It shows the same
tags under every option, so you can see what the Include options would bring
before choosing one.

Under an Include option, each row the source has gets a checkbox, so you can
bring only the ones you need. An unticked row reads "left out" and stays
missing. A tag unticked on All Tags starts unticked here too; ticking it
here ticks it on All Tags again.

The dropdown at the bottom decides what happens to them:

- **Fix Later** ports without them. Afterwards, **Fix Dependencies of Ported
  Tags** is offered (see [Afterwards](#afterwards)). Rows that only an
  included tag would need are greyed, as they don't matter then.
- **Include at Matching Paths** ports the ones the source has too, and the
  tags those reference in turn, at the same paths they have in the source:
  a missing `effects\characters\brute\hit.effect` lands at
  `effects\characters\brute\hit.effect` in your kit, wherever the
  Destination is. The ported tags' references already point there.
- **Include Alongside** ports the same tags, but puts them beside the ported
  ones, under the Destination, and fixes the ported tags' references to
  match. A tag keeps its own folders, less the ones it shares with the
  picked folder. Porting `objects\characters\brute` into
  `objects\characters\brute_new`:
  - `effects\characters\brute\hit.effect` lands at
    `objects\characters\brute_new\effects\hit.effect`: after its top
    folder, `characters\brute` matches the picked folder, so it goes.
  - `objects\characters\shared\fur.bitmap` lands at
    `objects\characters\brute_new\shared\fur.bitmap`: it shares
    `objects\characters` with the picked folder.
  - A tag from the picked tag's own folder lands next to it.

  Where two tags would then land on one path, or on a ported tag, each
  keeps its whole path under the Destination instead. Tags the game looks
  for by path stay at matching paths; hover one to see why. These are its
  globals, and the shader templates (`shaders\shader_templates\…`, with
  their pixel and vertex shaders) named after a shader's options, along
  with the render method definitions those names come from.

The Include options are only available when the source has at least one of
the missing tags; with none, Fix Later is chosen for you. A folder lifted out
of its tree (its tags expect to live somewhere it doesn't say, as a
download's often do) has no tree around it to bring tags from, so its
missing references are all Fix Later. Either way, a tag
your kit already has at a reference's path is used rather than brought in.
The included tags are listed as "included", at the path they'll land at,
and the counts above include them. Rows still "not in the source" are what
the port will be missing.

For another game's tags, "the source" is the kit they come from: a missing
tag that kit has can be included, even outside what you picked. Choosing
an Include option converts those tags to your kit's game too, and what they
reference, while the window says "Converting the tags they reference to"
it. Its line in the dropdown says how many it will convert first; between
near games this takes seconds, but a lot of tags can take a while. They join the
summary's counts and the Field Losses tab like the rest. One that can't be
converted reads "can't be ported" here, and is listed under Can't Port.
Until a review of the converted tags runs, the list follows the references
of the picked tags only.

### Can't Port

These are the source's tags that don't convert into your kit's game, with
why on hover: a type your kit's game doesn't have, say. They are left out
of the port, and anything that references them is listed under Missing
References.

### Field Losses

These are the source's tags that convert, but leave behind fields your
kit's game has no place for: an ODST biped's crouch walking camera height,
or a model's per-variant voice, in Halo 3. Each row says how many; click it
(or its chevron) to list them under it, each named once rather than once
per element, with the converter's reason beside it ("Target flags have no
"engineer_control" bit"). **Expand All** opens every tag, and **Copy**
copies the whole list as tab-separated rows (tag, field, why). They are
ported without those fields. Runtime data that the tools rebuild when the
tag is saved, such as a shader's runtime queryable properties table, isn't
listed.

### No suggestions

Port Tags doesn't guess where tags should go: it ports them where the
Destination says. Wherever they land, their references to each other are
fixed for their new paths, so a download can go where its references expect
(replacing your versions) or into a folder of its own beside them, with
nothing to fix by hand either way.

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

Only tags are copied. Other files, such as a readme or a package's `data`
folder, are left where they are. Tags already in your kit can't be ported
into it; use Copy or Move for those.

## References

Every reference in the ported tags is sorted:

- **A tag in the port**: it follows that tag. When tags land somewhere other
  than their path in the source, or get numbered names, every ported tag that
  names them is updated.
- **A tag your kit already has**: left alone.
- **Neither**: listed under Missing References.

Only the ported copies are edited, never tags already in your kit, and never
the source.

## Converting another game's tags

Another game's tags are converted before the review: Baboon converts them
into a temporary folder, and the review and the port work on the converted
copies, so Conflicts and Missing References describe the tags as they'll
land. Converting is the only way to know: a field your kit's game has no
place for is only lost when the tag sets it, and a tag that can't be ported
is one the converter refuses. It also makes Port quick, since the converted
copies are what it copies in. While it runs, the review keeps its shape
with its lists still empty, and says "Converting the tags to" your kit's
game with a progress bar, and that nothing is written to your kit until
you Port. A large folder can take a while (a level's BSPs take longest).
Closing the window stops the conversion, and the temporary folder is
deleted when the window closes. The window also closes with the kit it was
opened in. If Baboon crashes, the next Baboon to convert deletes the
temporary folders it left. Folders another running Baboon is using are
left alone. A conversion is made for the kit it's ported into and the
source as it was, along with the tags Include These converted from the
source's kit. If you save one of those tags after it was converted, Port
refuses until you pick the source again, which converts it afresh. That
way nothing from before the save is ported.

- Baboon works out which game the tags are from, from the kit they're in or
  from the tags themselves. When it can't tell, choose the game in the
  Source's second dropdown.
- The **file extension follows your kit's game**: a Reach `.shader` ported
  into Halo 4 lands as a `.material`.
- Converted tags start from your kit's own tags of the same type where it
  has them, so they take its layout.
- When two games can't carry a tag directly, Baboon converts it by way of
  the games in between, without leaving anything behind on the way.
- A tag picked on its own, or dropped on its own, converts the same way as
  a folder of them.

Halo CE, Halo 2, Halo 3, ODST, Reach, Halo 4 and H2A convert between each
other in either direction; Campaign Evolved pairs with Reach only.

## Porting into another kit

From the kit the tags are in, these all open Port Tags in the other kit with
the tags already picked. The other kit can be for another game, as long as
Baboon converts between the two; the tags are then converted.

- **Port to Another Kit…** on a tag or folder's right-click menu lists the
  other kits: this game's first, then each game the tags convert into, with
  "converted to" and the game beside them. The open ones come before the
  configured ones (Editing Kits in Settings). A kit that isn't open is
  opened first. A read-only kit is listed but can't be chosen; hover it for
  why.
- **Drag** a tag or folder from Flat view onto another kit's tab, one item
  at a time. The label beside the pointer says where it goes ("Port to Halo
  3"), or why it can't.
- With two kits side by side, **drag** onto a folder in the other kit. The
  label says "Port to shared in Halo 3", and the destination starts inside
  that folder.
- **Copy To** on a folder, or **Copy** on a selection, with a folder picked
  inside another kit.

Port Tags itself always ports into the kit it was opened in.

Moving into another kit isn't offered: port the tags there, then delete them
here.

## Safety

A port is one journalled operation, like a folder merge. If a tag can't be
written, or you click **Cancel** while it runs, every tag copied so far is
taken out and replaced tags are put back, so a package is never half
installed. A replaced tag that changed after the review stops the port before
anything is written.

## While it runs

**Port** closes Port Tags and locks Baboon, as a folder move does, until the
tags have landed. A progress bar shows the tags being copied, then their
references being fixed. **Cancel** stops the port and takes out every tag it
ported so far, and Port Tags comes back with your choices as they were.

## Afterwards

The **Tags Ported** window shows what the port did, such as "142 copied · 3
replaced (in recovery folder) · 2 already here", or "converted" for another
game's tags. It doesn't lock Baboon, so you can look at the ported tags
before deciding whether to undo. A folder tab opens at the destination,
or comes forward if one is already open there, with the ported tags
selected in Flat view. A tab already open there in Tree view comes
forward without a selection, as Tree view selects one row at a time.

**Undo Port** takes the whole port back in one step: every tag it added is
removed, and every one it replaced is put back. Baboon is locked while it
runs, as it is while porting. It is also in the
**Edit** menu. It is offered until Baboon closes or another file operation
starts, and the summary says so. It refuses, saying why, when a file the
port wrote has changed since or is open with unsaved edits, in any open
kit. A folder the
port made that you've since saved something into is left, with your file
in it. A port that's refused or cancelled before writing anything leaves
the previous port's Undo in place.

When references were left missing, **Fix Dependencies of Ported Tags** runs
Fix Tag Dependencies over just the ported tags: each missing reference is
pointed at a tag of the same name and type elsewhere in your kit, where there
is exactly one. The window says how many were fixed and how many had no
match or several, and the Terminal lists each one. Undo Port takes these
fixes back too. Baboon needs the kit's index for this; if it is still being
rebuilt after the port, the window says to try again shortly.

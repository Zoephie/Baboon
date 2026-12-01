**Compare Tags** (a tag's right-click menu) and the third pane of **Git Review** show two versions of a tag side by side. The comparison reads like the field editor, and only what changed is listed. The **About** button in Compare Tags opens this page.

## Reading a comparison

- Three columns: **Before**, **Diff** and **After**. Before is the older version: the last commit in Git Review, or the tag you're comparing against in Compare Tags. After is the newer one, or the tag you opened Compare Tags from.
- **Block headings** span the width, with the entry count on the right when it changed (`1 → 2 entries`). A heading only appears above a change. A group of fields that holds nothing but other headings joins the heading below it (`item › object › attachments`). A block inside an entry is named after the blocks above it (`variants › permutations`).
- **Entry rows** name the entry as its element dropdown does (`0. primary`). An entry named after a tag reference keeps the end of the path when it's cut short (`1. …fp_assault_rifle.render_model`).
- A **changed field** has its name across the top and its two values below, Before on the left and After on the right.
- The **Diff** column shows how a number changed: green for an increase (`+4`), red for a decrease (`−0.25`). References, flags and other values leave it empty, since the two boxes already say what changed.
- **Flags** show as they do in a tag, a tick box and the flag's name, but only the flags that were switched on or off are listed. In an added or removed entry, a flags field lists the flags that are set.
- An entry that **moved** shows its old position on the left, its new one on the right, and `↑ 2` or `↓ 2` in the Diff column.
- Tag references show the reference's icon and the end of its path. Hover over one for the full path. Any value cut short shows in full on hover.
- Raw data, such as function graphs and shader source, shows only its size.
- A tag that **moved** or was renamed is marked with a blue move badge in Git Review's list, whether or not the move is staged, and compares against its version at the old path. Its first change is **tag path**, the old path on the left and the new one on the right. Git counts a file as moved when a removed file and a new one are at least half alike.

## Added and removed entries

An entry that was added or removed is **one row**, not one row per field inside it. The row sits on the side that has the entry. A striped gap on the other side says what happened (`added 10 fields`), and the Diff column shows `+` or `−`.

Click the row to show the entry's fields, lined up under it on the same side. The entries in its blocks are rows of their own that open the same way. One that is alone in its block opens by itself, and can still be closed. A tag that is new, or was deleted, lists everything in it this way, with each block's entries as rows to open.

## Options

The **⋯** button beside the comparison's title holds:

- **Expand All** and **Collapse All**, to open or close every added and removed entry.
- **Swap Sides**, to put the other version on the left.
- **Copy Comparison**, which copies the comparison as plain text, laid out as it is on screen: block and entry headings, then each change as `name: before → after (+4)`. An added or removed entry is one line (`+ 1. secondary (10 fields)`). It pastes cleanly into Discord or a GitHub comment.

The count beside the title is the number of changes: each changed field, added or removed entry, and moved entry counts as one. A very large comparison (5,000 changes, or a new or removed tag of some 200,000 lines) is cut short and says so.

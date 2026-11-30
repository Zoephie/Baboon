A **block** is a list of entries inside a tag: a render model's nodes, a weapon's barrels, a scenario's spawn points. Each entry holds the same set of fields. Its header shows the selected entry; the entry's fields sit below.

## Moving between entries

- Click or focus a block's element selector, then use the mouse wheel to move up and down through entries.
- **Arrow Up** and **Arrow Down** also move through the selected block's entries.
- The **<** and **>** buttons beside the selector do the same one-entry step when you prefer clicking.
- Nested blocks include jump-to-parent navigation, with the path shown on hover.

## Adding, copying and pasting entries

- Blocks support add, insert, duplicate, delete, and delete all where the tag format allows their count to change. Fixed-size arrays omit those actions but still support copy and replace.
- Right-click a block's name in its header to copy and paste block data. **Copy element** copies the selected entry; **Copy entire block** copies every entry.
- **Paste**, **Replace selected element** and **Replace entire block** appear when the clipboard holds the same block from the same tag group.
- **Copy Block as TSV** copies every entry's simple fields as tab-separated rows for a spreadsheet. **Update Entries from TSV** pastes them back: the entries are updated in order, and only the pasted columns change, so nested blocks and other fields stay as they are. It doesn't add or remove entries.

## Block Entry Table

Choose **Reorganize Entries** from a block's right-click menu to see all of its entries at once, one row each, with their names. The line under the title names the tag the table belongs to.

- **Drag** a row's grabber to move the entry. References to it elsewhere in the tag follow it.
- **Type** in a row's name to rename the entry.
- **Click** a row to select it, **Ctrl-click** to add or remove rows, and **Shift-click** for a range. A Ctrl- or Shift-click on a name selects its row rather than editing the name.
- **Right-click** the selection to **Insert Above** or **Below** (one blank entry for each selected entry, beside each run of them), **Paste**, **Cut**, **Copy**, **Duplicate** or **Delete**.
- The shortcuts work too, once you've clicked in the table and aren't editing a name: **Ctrl+V**, **Ctrl+X**, **Ctrl+C**, **Ctrl+D** and **Delete**.
- **Copy** puts the entries on the ordinary block clipboard, so the block header's **Paste** inserts them all, in this tag or another with the same block. **Paste** in the table inserts them after the selection, whether they were copied here or with the header's **Copy**. Copying entries also puts their names (or a count) on the system clipboard as text, as the Strings Editor does.
- Copied entries get a blue dashed border and cut ones a yellow one, as in the Strings Editor, and the footer counts them. **Cut** entries stay where they are until **Paste** in the table moves them to after the selection (pasted with only the cut entries selected, they stay put). Copying something else replaces the cut: its entries keep their places and Paste inserts the new copy. **Escape**, or any other change, clears the marks.
- **Add Entry**, in its own row under the last entry, adds a blank entry at the end. Dropping a dragged entry on that row moves it to the end.
- The footer counts the entries and how many are selected.

Nothing changes in the tag until you press **Confirm Changes**, and then all of it is one step to undo. **Cancel** drops every change made in the table.

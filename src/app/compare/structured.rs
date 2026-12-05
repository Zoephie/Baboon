//! A tag comparison as a tree: blocks, entries and fields, each marked added,
//! removed, modified or moved.
//!
//! Git Review's Compare pane and the Compare Tags window draw it, and Copy
//! writes it out, in the same shape: block headings, entry rows, and only the
//! fields that changed beneath them. An added or removed entry is one node
//! holding its contents, rather than one row per field inside it, so adding a
//! zone set reads as one change instead of pushing the real edits off screen.

use super::*;
use crate::app::editor::display_field_name;
use std::cmp::Ordering;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

/// Changes a comparison stops at: a changed field, an added or removed entry
/// and a move each count as one.
pub(in crate::app) const DIFF_CHANGE_LIMIT: usize = 5000;

/// Nodes a comparison may hold in all. Added and removed entries carry their
/// contents, which count once as a change however big they are, so a tag
/// gaining a whole scenario's worth of entries is bounded here instead.
const DIFF_NODE_LIMIT: usize = 200_000;

/// Which side of a comparison something is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum DiffSide {
    Before,
    After,
}

impl DiffSide {
    /// The column this side is shown in: the other one when the view is
    /// swapped.
    pub(in crate::app) fn shown(self, swapped: bool) -> Self {
        match (self, swapped) {
            (side, false) => side,
            (DiffSide::Before, true) => DiffSide::After,
            (DiffSide::After, true) => DiffSide::Before,
        }
    }
}

/// A before and after pair as shown, left then right. A comparison is kept
/// one way round, and a swapped view reads it the other way through this,
/// rather than through a second, mirrored copy of the whole tree.
fn shown_pair<T>(swapped: bool, before: T, after: T) -> (T, T) {
    if swapped { (after, before) } else { (before, after) }
}

/// A field's value on one side.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) enum DiffValue {
    Text(String),
    /// A tag reference: its group, for the icon, and its path with the tag
    /// type's extension, empty for none.
    Reference { group: Option<u32>, path: String },
}

impl DiffValue {
    /// The value as one line of text.
    pub(in crate::app) fn text(&self) -> String {
        match self {
            DiffValue::Text(text) => text.clone(),
            DiffValue::Reference { path, .. } if path.is_empty() => "NONE".to_owned(),
            DiffValue::Reference { path, .. } => path.clone(),
        }
    }
}

/// A block, array or struct holding changes, drawn as a heading.
#[derive(Debug, Clone)]
pub(in crate::app) struct DiffGroup {
    pub(in crate::app) label: String,
    /// The block's entry counts, before and after, when they differ.
    pub(in crate::app) counts: Option<(usize, usize)>,
    pub(in crate::app) children: Vec<DiffNode>,
}

/// One side of an entry: where it sits and what the element dropdown calls it.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct EntrySide {
    pub(in crate::app) index: usize,
    /// `3. ammo pack`, as the element dropdown shows it.
    pub(in crate::app) label: String,
    /// Named after a tag reference, so the label ends in a path whose end,
    /// the tag's name, is the part worth keeping when it's cut.
    pub(in crate::app) named_by_path: bool,
}

/// An entry of a block or array.
#[derive(Debug, Clone)]
pub(in crate::app) struct DiffEntry {
    /// Names the entry for its expanded state: where it sits in the tag
    /// (its blocks and entry numbers), so it stays open when the same
    /// comparison is rebuilt while the entries keep their places (one added
    /// above it passes its open state to its neighbour). Stable across a swap.
    /// Built as 0; [`place_ids`] names every node once the tree is built.
    pub(in crate::app) id: u64,
    pub(in crate::app) before: Option<EntrySide>,
    pub(in crate::app) after: Option<EntrySide>,
    /// Out of order relative to its neighbours, not just shifted by an entry
    /// added or removed above it.
    pub(in crate::app) moved: bool,
    /// For an entry on one side only, the fields inside it, nested ones
    /// included.
    pub(in crate::app) fields: usize,
    /// What changed inside a matched entry, or everything inside one that is
    /// on one side only.
    pub(in crate::app) children: Vec<DiffNode>,
}

impl DiffEntry {
    /// Its two sides as shown, left then right.
    pub(in crate::app) fn sides(&self, swapped: bool) -> (Option<&EntrySide>, Option<&EntrySide>) {
        shown_pair(swapped, self.before.as_ref(), self.after.as_ref())
    }

    /// The column an added or removed entry is shown in.
    pub(in crate::app) fn only_side_shown(&self, swapped: bool) -> Option<DiffSide> {
        self.only_side().map(|side| side.shown(swapped))
    }

    /// [`Self::moved_by`] as shown: a swapped view moves it the other way.
    pub(in crate::app) fn moved_by_shown(&self, swapped: bool) -> Option<i64> {
        self.moved_by().map(|by| if swapped { -by } else { by })
    }

    /// The side an added or removed entry is on.
    pub(in crate::app) fn only_side(&self) -> Option<DiffSide> {
        match (&self.before, &self.after) {
            (None, Some(_)) => Some(DiffSide::After),
            (Some(_), None) => Some(DiffSide::Before),
            _ => None,
        }
    }

    /// Positions it moved by, up being positive: `↑ 2`.
    pub(in crate::app) fn moved_by(&self) -> Option<i64> {
        let (before, after) = (self.before.as_ref()?, self.after.as_ref()?);
        self.moved
            .then(|| before.index as i64 - after.index as i64)
            .filter(|by| *by != 0)
    }
}

/// A field that changed, or one inside an added or removed entry.
#[derive(Debug, Clone)]
pub(in crate::app) struct DiffField {
    pub(in crate::app) label: String,
    pub(in crate::app) before: Option<DiffValue>,
    pub(in crate::app) after: Option<DiffValue>,
    /// A flags field, shown as the editor shows flags: the flags that
    /// differ, or on one side only, the flags that are set. Empty for any
    /// other field, and for flags with none set on one side only.
    pub(in crate::app) flags: Vec<FlagChange>,
}

impl DiffField {
    /// Its two values as shown, left then right.
    pub(in crate::app) fn sides(&self, swapped: bool) -> (Option<&DiffValue>, Option<&DiffValue>) {
        shown_pair(swapped, self.before.as_ref(), self.after.as_ref())
    }
}

/// One flag of a flags field, ticked or not on each side that has it.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct FlagChange {
    pub(in crate::app) name: String,
    pub(in crate::app) before: Option<bool>,
    pub(in crate::app) after: Option<bool>,
}

impl FlagChange {
    /// Its two states as shown, left then right.
    pub(in crate::app) fn sides(&self, swapped: bool) -> (Option<bool>, Option<bool>) {
        shown_pair(swapped, self.before, self.after)
    }
}

impl DiffGroup {
    /// Its entry counts as shown, left then right.
    pub(in crate::app) fn counts_shown(&self, swapped: bool) -> Option<(usize, usize)> {
        self.counts.map(|(before, after)| shown_pair(swapped, before, after))
    }
}

#[derive(Debug, Clone)]
pub(in crate::app) enum DiffNode {
    Group(DiffGroup),
    Entry(DiffEntry),
    Field(DiffField),
}

/// A whole comparison.
#[derive(Debug, Clone, Default)]
pub(in crate::app) struct DiffTree {
    pub(in crate::app) nodes: Vec<DiffNode>,
    /// Changed fields, added or removed entries and moves.
    pub(in crate::app) changes: usize,
    /// The comparison stopped at its limit and more differences exist.
    pub(in crate::app) capped: bool,
    /// The whole tag exists on one side only.
    pub(in crate::app) whole_tag: Option<DiffSide>,
    /// Tells this comparison's entry ids from another's, so expanded entries
    /// are forgotten when the comparison changes.
    pub(in crate::app) generation: u64,
}

fn next_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, AtomicOrdering::Relaxed)
}

impl DiffTree {
    /// Compare `before` with `after`.
    pub(in crate::app) fn between(before: &TagFile, after: &TagFile, names: &TagNameIndex) -> Self {
        let mut builder = Builder::new(names);
        let nodes = builder.diff_struct(&before.root(), &after.root());
        builder.finish(nodes, None)
    }

    /// A tag on one side only: everything in it, as added or removed.
    pub(in crate::app) fn one_sided(tag: &TagFile, side: DiffSide, names: &TagNameIndex) -> Self {
        let mut builder = Builder::new(names);
        let (nodes, _) = builder.one_sided(&tag.root(), side, true);
        builder.finish(nodes, Some(side))
    }

    pub(in crate::app) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The comparison of a tag that moved, its old and new tag paths first.
    pub(in crate::app) fn moved(mut self, from: (u32, String), to: (u32, String)) -> Self {
        let path = |(group, path): (u32, String)| DiffValue::Reference { group: Some(group), path };
        self.nodes.insert(
            0,
            DiffNode::Field(DiffField {
                label: "tag path".to_owned(),
                before: Some(path(from)),
                after: Some(path(to)),
                flags: Vec::new(),
            }),
        );
        self.changes += 1;
        self
    }

    /// The side a tag on one side only is shown on.
    pub(in crate::app) fn whole_tag_shown(&self, swapped: bool) -> Option<DiffSide> {
        self.whole_tag.map(|side| side.shown(swapped))
    }

    /// Every entry id that opens and closes: the added and removed entries,
    /// and the entries in their blocks.
    pub(in crate::app) fn collapsible_entries(&self) -> Vec<u64> {
        fn walk(nodes: &[DiffNode], out: &mut Vec<u64>) {
            for node in nodes {
                match node {
                    DiffNode::Group(group) => walk(&group.children, out),
                    DiffNode::Entry(entry) => {
                        if entry.only_side().is_some() {
                            out.push(entry.id);
                        }
                        walk(&entry.children, out);
                    }
                    DiffNode::Field(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.nodes, &mut out);
        out
    }

    /// The entries that open by themselves: alone in a block inside an
    /// added or removed entry, so opening their parent shows them.
    pub(in crate::app) fn lone_entries(&self) -> Vec<u64> {
        fn walk(nodes: &[DiffNode], inside: bool, out: &mut Vec<u64>) {
            let lone = inside && is_lone(nodes);
            for node in nodes {
                match node {
                    DiffNode::Group(group) => walk(&group.children, inside, out),
                    DiffNode::Entry(entry) => {
                        if lone {
                            out.push(entry.id);
                        }
                        walk(&entry.children, inside || entry.only_side().is_some(), out);
                    }
                    DiffNode::Field(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.nodes, false, &mut out);
        out
    }

    /// The comparison as plain text, in the same shape as the view: block and
    /// entry headings, then each change, indented beneath them.
    #[cfg(test)]
    pub(in crate::app) fn copy_text(&self, before_label: &str, after_label: &str) -> String {
        self.copy_text_shown(false, before_label, after_label)
    }

    /// [`Self::copy_text`] the way round it is shown: `left_label` names the
    /// left column.
    pub(in crate::app) fn copy_text_shown(&self, swapped: bool, left_label: &str, right_label: &str) -> String {
        let mut lines = vec![format!("{left_label} → {right_label}")];
        match self.whole_tag_shown(swapped) {
            Some(DiffSide::After) => lines.push(format!("New tag, only in {right_label}")),
            Some(DiffSide::Before) => lines.push(format!("Removed tag, only in {left_label}")),
            None => {}
        }
        write_nodes(&self.nodes, swapped, 0, &mut lines);
        if self.capped {
            lines.push("(cut short at its size limit; more differences exist)".to_owned());
        }
        lines.join("\n")
    }
}

fn fields_text(count: usize) -> String {
    if count == 1 {
        "1 field".to_owned()
    } else {
        format!("{count} fields")
    }
}

/// `1 → 2 entries`.
pub(in crate::app) fn entry_counts_text((before, after): (usize, usize)) -> String {
    format!("{before} → {after} {}", if after == 1 { "entry" } else { "entries" })
}

/// `↑ 2` or `↓ 2`.
pub(in crate::app) fn moved_text(by: i64) -> String {
    if by > 0 {
        format!("↑ {by}")
    } else {
        format!("↓ {}", -by)
    }
}

/// An added or removed entry's summary: `added 10 fields`.
pub(in crate::app) fn one_sided_entry_text(entry: &DiffEntry, swapped: bool) -> String {
    let verb = match entry.only_side_shown(swapped) {
        Some(DiffSide::After) => "added",
        _ => "removed",
    };
    format!("{verb} {}", fields_text(entry.fields))
}

fn write_nodes(nodes: &[DiffNode], swapped: bool, depth: usize, lines: &mut Vec<String>) {
    let indent = "  ".repeat(depth);
    for node in nodes {
        match node {
            DiffNode::Group(group) => {
                lines.push(match group.counts_shown(swapped) {
                    Some(counts) => format!("{indent}{} ({})", group.label, entry_counts_text(counts)),
                    None => format!("{indent}{}", group.label),
                });
                write_nodes(&group.children, swapped, depth + 1, lines);
            }
            DiffNode::Entry(entry) => match entry.sides(swapped) {
                (None, Some(after)) => lines.push(format!(
                    "{indent}+ {} ({})",
                    after.label,
                    fields_text(entry.fields)
                )),
                (Some(before), None) => lines.push(format!(
                    "{indent}− {} ({})",
                    before.label,
                    fields_text(entry.fields)
                )),
                (Some(before), Some(after)) => {
                    match entry.moved_by_shown(swapped) {
                        Some(by) => lines.push(format!(
                            "{indent}{} → {} ({})",
                            before.label,
                            after.label,
                            moved_text(by)
                        )),
                        None if before.label != after.label => {
                            lines.push(format!("{indent}{} → {}", before.label, after.label))
                        }
                        None => lines.push(format!("{indent}{}", after.label)),
                    }
                    write_nodes(&entry.children, swapped, depth + 1, lines);
                }
                (None, None) => {}
            },
            DiffNode::Field(field) if !field.flags.is_empty() => {
                let state = |set: bool| if set { "on" } else { "off" };
                for flag in &field.flags {
                    lines.push(match flag.sides(swapped) {
                        (Some(before), Some(after)) => format!(
                            "{indent}{}: {} {} → {}",
                            field.label,
                            flag.name,
                            state(before),
                            state(after)
                        ),
                        (None, _) => format!("{indent}+ {}: {}", field.label, flag.name),
                        (_, None) => format!("{indent}− {}: {}", field.label, flag.name),
                    });
                }
            }
            DiffNode::Field(field) => lines.push(match field.sides(swapped) {
                (Some(before), Some(after)) => {
                    let (before, after) = (before.text(), after.text());
                    match numeric_change(&before, &after) {
                        Some((_, change)) => {
                            format!("{indent}{}: {before} → {after} ({change})", field.label)
                        }
                        None => format!("{indent}{}: {before} → {after}", field.label),
                    }
                }
                (None, Some(after)) => format!("{indent}+ {}: {}", field.label, after.text()),
                (Some(before), None) => format!("{indent}− {}: {}", field.label, before.text()),
                (None, None) => format!("{indent}{}", field.label),
            }),
        }
    }
}

fn decimal_places(value: &str) -> usize {
    let (mantissa, exponent) = value
        .split_once(['e', 'E'])
        .map(|(mantissa, exponent)| (mantissa, exponent.parse::<i64>().unwrap_or(0)))
        .unwrap_or((value, 0));
    // Wide and saturating: the text can come from a string field, so an
    // exponent near the integer limits must not overflow before the clamp.
    let fraction = mantissa
        .split_once('.')
        .map_or(0, |(_, fraction)| i64::try_from(fraction.len()).unwrap_or(i64::MAX));
    fraction.saturating_sub(exponent).clamp(0, 15) as usize
}

/// How a number changed, signed: `+4`, `−0.25`. `Greater` is an increase.
/// `None` for anything that isn't two finite, different numbers.
pub(in crate::app) fn numeric_change(before: &str, after: &str) -> Option<(Ordering, String)> {
    let old = before.trim().parse::<f64>().ok()?;
    let new = after.trim().parse::<f64>().ok()?;
    if !old.is_finite() || !new.is_finite() {
        return None;
    }
    let direction = new.partial_cmp(&old).filter(|order| *order != Ordering::Equal)?;
    let amount = (new - old).abs();
    if !amount.is_finite() {
        return None;
    }
    let precision = decimal_places(before).max(decimal_places(after));
    let mut formatted = format!("{amount:.precision$}");
    if formatted.parse::<f64>().ok() == Some(0.0) {
        formatted = format!("{amount:e}");
    }
    let sign = if direction == Ordering::Greater { '+' } else { '−' };
    Some((direction, format!("{sign}{formatted}")))
}

fn data_text(bytes: &[u8]) -> String {
    let len = bytes.len();
    if len < 1024 {
        format!("{len} bytes of data")
    } else {
        format!("{:.1} KB of data", len as f64 / 1024.0)
    }
}

struct Builder<'n> {
    names: &'n TagNameIndex,
    changes: usize,
    nodes: usize,
    capped: bool,
}

impl<'n> Builder<'n> {
    fn new(names: &'n TagNameIndex) -> Self {
        Self {
            names,
            changes: 0,
            nodes: 0,
            capped: false,
        }
    }

    fn finish(self, mut nodes: Vec<DiffNode>, whole_tag: Option<DiffSide>) -> DiffTree {
        place_ids(&mut nodes, 0);
        DiffTree {
            nodes,
            changes: self.changes,
            capped: self.capped,
            whole_tag,
            generation: next_generation(),
        }
    }

    /// Room for one more node; once there isn't, the comparison is capped.
    fn room(&mut self) -> bool {
        if self.changes >= DIFF_CHANGE_LIMIT || self.nodes >= DIFF_NODE_LIMIT {
            self.capped = true;
            return false;
        }
        true
    }

    fn change(&mut self) {
        self.changes += 1;
        self.nodes += 1;
    }

    fn value(&self, field: &TagField<'_>) -> Option<DiffValue> {
        if let Some(data) = field.as_data() {
            return Some(DiffValue::Text(data_text(data)));
        }
        Some(self.value_of(field.value()?))
    }

    /// A decoded value as the diff shows it.
    fn value_of(&self, value: TagFieldData) -> DiffValue {
        match value {
            // The path as the field editor writes it, with the tag type's
            // extension, empty for none.
            TagFieldData::TagReference(reference) => DiffValue::Reference {
                group: reference.group_tag_and_name.as_ref().map(|(group, _)| *group),
                path: crate::app::editor::fields::format_foundation_scalar_value(
                    self.names,
                    &TagFieldData::TagReference(reference),
                ),
            },
            value => DiffValue::Text(
                crate::app::editor::fields::format_foundation_scalar_value(self.names, &value),
            ),
        }
    }

    /// Two values that store different bits, as the diff shows them: a
    /// reference by its path, anything else by [`changed_value_texts`], which
    /// keeps every digit when the editor's rounding would show both the same.
    fn changed_values(&self, before: TagFieldData, after: TagFieldData) -> (DiffValue, DiffValue) {
        if matches!(before, TagFieldData::TagReference(_)) || matches!(after, TagFieldData::TagReference(_)) {
            return (self.value_of(before), self.value_of(after));
        }
        let (before, after) = changed_value_texts(self.names, &before, &after);
        (DiffValue::Text(before), DiffValue::Text(after))
    }

    fn entry_side(&self, element: Option<TagStruct<'_>>, index: usize) -> EntrySide {
        EntrySide {
            index,
            label: crate::app::editor::fields::block_element_dropdown_label(
                element, self.names, index,
            ),
            // The dropdown's order: a name field first, then a reference.
            named_by_path: element.is_some_and(|element| {
                crate::app::editor::fields::first_named_string_label(element).is_none()
                    && crate::app::editor::fields::first_tag_reference_label(element, self.names)
                        .is_some()
            }),
        }
    }

    fn diff_struct(&mut self, a: &TagStruct<'_>, b: &TagStruct<'_>) -> Vec<DiffNode> {
        let mut out = Vec::new();
        for (fa, fb) in a.fields_all().zip(b.fields_all()) {
            if !self.room() {
                break;
            }
            // Named only for a row that is pushed: most fields of two similar
            // tags are the same, and naming each parsed its name for nothing.
            let label = || display_field_name(fa.name());
            if let (Some(ba), Some(bb)) = (fa.as_block(), fb.as_block()) {
                let pairs = pair_block_elements(&ba, &bb, self.names);
                // Looked up once per entry: a re-sorted block moves most.
                let moved: std::collections::HashSet<(usize, usize)> = pairs.moved.iter().copied().collect();
                let mut children = Vec::new();
                for (ai, bi) in pairs.pairs {
                    if !self.room() {
                        break;
                    }
                    match (ai, bi) {
                        (Some(ai), Some(bi)) => {
                            let (Some(ea), Some(eb)) = (ba.element(ai), bb.element(bi)) else {
                                continue;
                            };
                            let inner = self.diff_struct(&ea, &eb);
                            let moved = moved.contains(&(ai, bi));
                            if moved {
                                self.change();
                            }
                            if moved || !inner.is_empty() {
                                self.nodes += 1;
                                children.push(DiffNode::Entry(DiffEntry {
                                    id: 0,
                                    before: Some(self.entry_side(Some(ea), ai)),
                                    after: Some(self.entry_side(Some(eb), bi)),
                                    moved,
                                    fields: 0,
                                    children: inner,
                                }));
                            }
                        }
                        (None, Some(index)) | (Some(index), None) => {
                            let side = if ai.is_none() {
                                DiffSide::After
                            } else {
                                DiffSide::Before
                            };
                            let block = if side == DiffSide::After { &bb } else { &ba };
                            let Some(element) = block.element(index) else {
                                continue;
                            };
                            self.change();
                            let entry_side = self.entry_side(Some(element), index);
                            let (inner, fields) = self.one_sided(&element, side, false);
                            let (before, after) = match side {
                                DiffSide::After => (None, Some(entry_side)),
                                DiffSide::Before => (Some(entry_side), None),
                            };
                            children.push(DiffNode::Entry(DiffEntry {
                                id: 0,
                                before,
                                after,
                                moved: false,
                                fields,
                                children: inner,
                            }));
                        }
                        (None, None) => {}
                    }
                }
                let counts = (ba.len() != bb.len()).then_some((ba.len(), bb.len()));
                if !children.is_empty() || counts.is_some() {
                    self.nodes += 1;
                    out.push(DiffNode::Group(DiffGroup {
                        label: label(),
                        counts,
                        children,
                    }));
                }
            } else if let (Some(aa), Some(ab)) = (fa.as_array(), fb.as_array()) {
                // Arrays are fixed-count, so their elements always correspond.
                let mut children = Vec::new();
                for index in 0..aa.len().min(ab.len()) {
                    let (Some(ea), Some(eb)) = (aa.element(index), ab.element(index)) else {
                        continue;
                    };
                    let inner = self.diff_struct(&ea, &eb);
                    if !inner.is_empty() {
                        self.nodes += 1;
                        children.push(DiffNode::Entry(DiffEntry {
                            id: 0,
                            before: Some(self.entry_side(Some(ea), index)),
                            after: Some(self.entry_side(Some(eb), index)),
                            moved: false,
                            fields: 0,
                            children: inner,
                        }));
                    }
                }
                if !children.is_empty() {
                    self.nodes += 1;
                    out.push(DiffNode::Group(DiffGroup {
                        label: label(),
                        counts: None,
                        children,
                    }));
                }
            } else if let (Some(sa), Some(sb)) = (fa.as_struct(), fb.as_struct()) {
                let children = self.diff_struct(&sa, &sb);
                push_struct_group(&mut out, label(), children);
                self.nodes += 1;
            } else if let (Some(da), Some(db)) = (fa.as_data(), fb.as_data()) {
                // Raw data -- function curves, shader source, import info --
                // has no readable form here, so it is summarized by size.
                if da != db {
                    self.change();
                    let after = if da.len() == db.len() {
                        format!("{}, changed", data_text(db))
                    } else {
                        data_text(db)
                    };
                    out.push(DiffNode::Field(DiffField {
                        label: label(),
                        before: Some(DiffValue::Text(data_text(da))),
                        after: Some(DiffValue::Text(after)),
                        flags: Vec::new(),
                    }));
                }
            } else if let (Some(va), Some(vb)) = (fa.value(), fb.value()) {
                // Each side decoded once. Flags compare their bits, and are
                // named only when some flipped; anything else compares as the
                // editor shows it.
                if let (Some(ra), Some(rb)) = (flag_raw(&va), flag_raw(&vb)) {
                    if ra != rb {
                        self.change();
                        let names = flag_names(&fa, &va);
                        let flags = (0..64)
                            .filter(|bit| (ra ^ rb) >> bit & 1 == 1)
                            .map(|bit| FlagChange {
                                name: flag_name(&names, bit),
                                before: Some(ra >> bit & 1 == 1),
                                after: Some(rb >> bit & 1 == 1),
                            })
                            .collect();
                        out.push(DiffNode::Field(DiffField {
                            label: label(),
                            before: Some(self.value_of(va)),
                            after: Some(self.value_of(vb)),
                            flags,
                        }));
                    }
                } else if stored_values_differ(&va, &vb) {
                    // Decided on the stored values, not the text: an angle
                    // shows rounded to six digits, and a change below that
                    // is still a change.
                    self.change();
                    let (before, after) = self.changed_values(va, vb);
                    out.push(DiffNode::Field(DiffField {
                        label: label(),
                        before: Some(before),
                        after: Some(after),
                        flags: Vec::new(),
                    }));
                }
            }
        }
        out
    }

    /// Everything in `st`, on `side` only, and how many fields that is.
    /// Entries at the top of a whole tag are separate rows to open; entries
    /// inside an added or removed entry belong to its row.
    fn one_sided(
        &mut self,
        st: &TagStruct<'_>,
        side: DiffSide,
        whole_tag: bool,
    ) -> (Vec<DiffNode>, usize) {
        let mut out = Vec::new();
        let mut fields = 0;
        let place = |value: DiffValue| match side {
            DiffSide::Before => (Some(value), None),
            DiffSide::After => (None, Some(value)),
        };
        for field in st.fields_all() {
            if self.nodes >= DIFF_NODE_LIMIT {
                self.capped = true;
                break;
            }
            let label = display_field_name(field.name());
            let elements: Option<Vec<TagStruct<'_>>> = if let Some(block) = field.as_block() {
                Some((0..block.len()).filter_map(|index| block.element(index)).collect())
            } else {
                field
                    .as_array()
                    .map(|array| (0..array.len()).filter_map(|index| array.element(index)).collect())
            };
            if let Some(elements) = elements {
                if elements.is_empty() {
                    continue;
                }
                let mut children = Vec::new();
                for (index, element) in elements.iter().enumerate() {
                    let entry_side = self.entry_side(Some(*element), index);
                    let (inner, count) = self.one_sided(element, side, false);
                    fields += count;
                    if whole_tag {
                        self.changes += 1;
                    }
                    self.nodes += 1;
                    let (before, after) = match side {
                        DiffSide::Before => (Some(entry_side), None),
                        DiffSide::After => (None, Some(entry_side)),
                    };
                    children.push(DiffNode::Entry(DiffEntry {
                        id: 0,
                        before,
                        after,
                        moved: false,
                        fields: count,
                        children: inner,
                    }));
                }
                let counts = field.as_block().map(|_| match side {
                    DiffSide::Before => (elements.len(), 0),
                    DiffSide::After => (0, elements.len()),
                });
                self.nodes += 1;
                out.push(DiffNode::Group(DiffGroup {
                    label,
                    counts,
                    children,
                }));
            } else if let Some(inner) = field.as_struct() {
                let (children, count) = self.one_sided(&inner, side, whole_tag);
                fields += count;
                push_struct_group(&mut out, label, children);
                self.nodes += 1;
            } else if let Some(value) = self.value(&field) {
                fields += 1;
                self.nodes += 1;
                if whole_tag {
                    self.changes += 1;
                }
                let (before, after) = place(value);
                // A flags field lists the flags that are set.
                let flags = flag_bits(&field).map_or_else(Vec::new, |(raw, names)| {
                    (0..64)
                        .filter(|bit| raw >> bit & 1 == 1)
                        .map(|bit| FlagChange {
                            name: flag_name(&names, bit),
                            before: (side == DiffSide::Before).then_some(true),
                            after: (side == DiffSide::After).then_some(true),
                        })
                        .collect()
                });
                out.push(DiffNode::Field(DiffField {
                    label,
                    before,
                    after,
                    flags,
                }));
            }
        }
        (out, fields)
    }
}

/// Names every entry by its place: its parent's id, the heading it sits
/// under and its entry numbers on each side -- and, where siblings would share
/// that, how many came before it. Two block fields can show the same heading
/// (two fields whose display names match, or struct groups folded to the same
/// text), and an entry pair can repeat; without the count they shared an id,
/// so opening one opened the other and egui saw the clash. Counting in order
/// keeps the ids the same each time the tree is built, so what is open stays
/// open.
fn place_ids(nodes: &mut [DiffNode], parent: u64) {
    use std::hash::{Hash, Hasher};
    let mut seen = HashMap::<u64, u32>::new();
    let mut key = |parts: &dyn Fn(&mut std::hash::DefaultHasher)| {
        let mut hasher = std::hash::DefaultHasher::new();
        parent.hash(&mut hasher);
        parts(&mut hasher);
        let base = hasher.finish();
        let repeat = seen.entry(base).or_insert(0);
        let id = if *repeat == 0 {
            base
        } else {
            let mut hasher = std::hash::DefaultHasher::new();
            (base, *repeat).hash(&mut hasher);
            hasher.finish()
        };
        *repeat += 1;
        id
    };
    for node in nodes {
        match node {
            DiffNode::Group(group) => {
                let id = key(&|h| group.label.hash(h));
                place_ids(&mut group.children, id);
            }
            DiffNode::Entry(entry) => {
                let (before, after) = (
                    entry.before.as_ref().map(|side| side.index),
                    entry.after.as_ref().map(|side| side.index),
                );
                entry.id = key(&|h| (before, after).hash(h));
                place_ids(&mut entry.children, entry.id);
            }
            DiffNode::Field(_) => {}
        }
    }
}

/// A flags value's bits, or `None` for any other value. Reads the bits alone:
/// the names are wanted only for a flags field that changed.
fn flag_raw(value: &TagFieldData) -> Option<u64> {
    Some(match value {
        TagFieldData::ByteFlags { value, .. } => *value as u64,
        TagFieldData::WordFlags { value, .. } => *value as u64,
        TagFieldData::LongFlags { value, .. } => *value as u32 as u64,
        TagFieldData::ByteBlockFlags(value) => *value as u64,
        TagFieldData::WordBlockFlags(value) => *value as u64,
        TagFieldData::LongBlockFlags(value) => *value as u32 as u64,
        _ => return None,
    })
}

/// A flags field's bits and its flags' names, as the editor names them.
fn flag_bits(field: &TagField<'_>) -> Option<(u64, Vec<(u32, String)>)> {
    let value = field.value()?;
    let raw = flag_raw(&value)?;
    Some((raw, flag_names(field, &value)))
}

/// A flags field's names, as the editor names them: the schema's options, or
/// the names the decoded value carries.
fn flag_names(field: &TagField<'_>, value: &TagFieldData) -> Vec<(u32, String)> {
    let names = || crate::app::editor::fields::flag_value_parts(value).map(|(_, names)| names).unwrap_or_default();
    match field.options() {
        Some(blam_tags::TagOptions::Flags(options)) if !options.is_empty() => options
            .iter()
            .map(|option| (option.bit, display_field_name(option.name)))
            .collect(),
        _ => names()
            .iter()
            .map(|(bit, name)| (*bit, display_field_name(name)))
            .collect(),
    }
}

fn flag_name(names: &[(u32, String)], bit: u32) -> String {
    names
        .iter()
        .find(|(named, _)| *named == bit)
        .map_or_else(|| format!("bit {bit}"), |(_, name)| name.clone())
}

/// A block's entries are just one.
pub(in crate::app) fn is_lone(nodes: &[DiffNode]) -> bool {
    nodes.iter().filter(|node| matches!(node, DiffNode::Entry(_))).count() == 1
}

/// Adds a plain struct field's changes (`item`, `object`) under its name.
/// A struct holding only headings of its own gets no heading: its name
/// leads theirs instead (`item › object › attachments`), so no heading
/// sits empty above another. Nothing is added when nothing changed.
fn push_struct_group(out: &mut Vec<DiffNode>, label: String, children: Vec<DiffNode>) {
    if children.is_empty() {
        return;
    }
    if children.iter().all(|child| matches!(child, DiffNode::Group(_))) {
        out.extend(children.into_iter().map(|child| match child {
            DiffNode::Group(group) => DiffNode::Group(DiffGroup {
                label: format!("{label} › {}", group.label),
                ..group
            }),
            other => other,
        }));
    } else {
        out.push(DiffNode::Group(DiffGroup {
            label,
            counts: None,
            children,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::document::apply::add_block_element;

    fn group(label: &str, children: Vec<DiffNode>) -> DiffNode {
        DiffNode::Group(DiffGroup { label: label.to_owned(), counts: None, children })
    }

    fn field(label: &str) -> DiffNode {
        DiffNode::Field(DiffField {
            label: label.to_owned(),
            before: Some(DiffValue::Text("1".to_owned())),
            after: Some(DiffValue::Text("2".to_owned())),
            flags: Vec::new(),
        })
    }

    fn labels(nodes: &[DiffNode]) -> Vec<&str> {
        nodes
            .iter()
            .map(|node| match node {
                DiffNode::Group(group) => group.label.as_str(),
                DiffNode::Field(field) => field.label.as_str(),
                DiffNode::Entry(_) => "entry",
            })
            .collect()
    }

    #[test]
    fn a_struct_holding_only_headings_leads_their_names() {
        let mut out = Vec::new();
        push_struct_group(&mut out, "item".to_owned(), Vec::new());
        assert!(out.is_empty(), "an unchanged struct adds nothing");

        push_struct_group(
            &mut out,
            "item".to_owned(),
            vec![group("object › attachments", vec![field("a")]), group("barrels", vec![field("b")])],
        );
        assert_eq!(labels(&out), ["item › object › attachments", "item › barrels"]);

        let mut out = Vec::new();
        push_struct_group(&mut out, "item".to_owned(), vec![field("flags"), group("barrels", vec![field("b")])]);
        assert_eq!(labels(&out), ["item"], "a struct with its own fields keeps its heading");
    }

    const SOUND_CLASSES: &str = "definitions/halo3_mcc/sound_classes.json";

    fn entries(nodes: &[DiffNode]) -> Vec<&DiffEntry> {
        let mut out = Vec::new();
        fn walk<'a>(nodes: &'a [DiffNode], out: &mut Vec<&'a DiffEntry>) {
            for node in nodes {
                match node {
                    DiffNode::Group(group) => walk(&group.children, out),
                    DiffNode::Entry(entry) => {
                        out.push(entry);
                        walk(&entry.children, out);
                    }
                    DiffNode::Field(_) => {}
                }
            }
        }
        walk(nodes, &mut out);
        out
    }

    /// A changed reference reads as the field editor writes it, with its
    /// tag type's extension, which takes the kit's group names: with none
    /// (as every other test here passes) the extension cannot be found.
    #[test]
    fn a_changed_reference_reads_with_its_tag_types_extension() {
        use crate::app::loose_fixture::{LooseKit, definition, group_tag, set_reference};
        let kit = LooseKit::new("compare-named-reference", "halo3_mcc");
        let names = kit.names();
        let render = group_tag("halo3_mcc", "render_model");
        let mut a = TagFile::new(definition("halo3_mcc", "model")).unwrap();
        let mut b = TagFile::new(definition("halo3_mcc", "model")).unwrap();
        set_reference(&mut a, "render model", render, "objects\\a");
        set_reference(&mut b, "render model", render, "objects\\b");
        let text = DiffTree::between(&a, &b, &names).copy_text("Before", "After");
        assert!(text.contains("objects\\a.render_model"), "{text}");
        assert!(text.contains("objects\\b.render_model"), "{text}");
    }

    #[test]
    fn identical_tags_have_no_changes() {
        let names = TagNameIndex::default();
        let a = TagFile::new(SOUND_CLASSES).unwrap();
        let b = TagFile::new(SOUND_CLASSES).unwrap();
        let tree = DiffTree::between(&a, &b, &names);
        assert!(tree.is_empty());
        assert_eq!(tree.changes, 0);
        assert!(!tree.capped);
    }

    /// One added entry is one change and one row under its block, holding
    /// its fields, however many there are.
    #[test]
    fn an_added_entry_is_one_row_holding_its_fields() {
        let names = TagNameIndex::default();
        let a = TagFile::new(SOUND_CLASSES).unwrap();
        let mut b = TagFile::new(SOUND_CLASSES).unwrap();
        add_block_element(&mut b, "sound classes").unwrap();
        let tree = DiffTree::between(&a, &b, &names);
        assert_eq!(tree.changes, 1, "{tree:#?}");
        let [DiffNode::Group(group)] = tree.nodes.as_slice() else {
            panic!("one block heading: {tree:#?}");
        };
        assert_eq!(group.counts, Some((0, 1)));
        let [DiffNode::Entry(entry)] = group.children.as_slice() else {
            panic!("one entry row: {group:#?}");
        };
        assert_eq!(entry.only_side(), Some(DiffSide::After));
        assert!(entry.fields > 1, "an entry carries its fields");
        assert!(!entry.children.is_empty());
        assert_eq!(tree.collapsible_entries(), vec![entry.id]);

        // Swapped, the same entry reads as removed.
        assert_eq!(entry.only_side_shown(true), Some(DiffSide::Before));
        assert_eq!(group.counts_shown(true), Some((1, 0)));
        assert!(tree.copy_text_shown(true, "After", "Before").contains("− "), "read the other way round");
    }

    fn added(id: u64, index: usize, children: Vec<DiffNode>) -> DiffNode {
        DiffNode::Entry(DiffEntry {
            id,
            before: None,
            after: Some(EntrySide { index, label: format!("{index}."), named_by_path: false }),
            moved: false,
            fields: 1,
            children,
        })
    }

    #[test]
    fn entries_in_an_added_entrys_blocks_open_and_lone_ones_start_open() {
        use crate::app::compare::DiffViewState;
        // variants[4] added, holding regions[0] (alone) holding two
        // permutations; another top-level variant alone in its block.
        let tree = DiffTree {
            nodes: vec![group(
                "variants",
                vec![added(
                    1,
                    4,
                    vec![group(
                        "regions",
                        vec![added(2, 0, vec![group("permutations", vec![added(3, 0, vec![]), added(4, 1, vec![])])])],
                    )],
                )],
            )],
            ..Default::default()
        };
        assert_eq!(tree.collapsible_entries(), [1, 2, 3, 4], "nested entries open and close too");
        assert_eq!(tree.lone_entries(), [2], "only an entry alone in a block inside an added one");

        let mut view = DiffViewState::default();
        assert!(!view.is_open(1, false), "top-level rows start closed, even alone");
        assert!(view.is_open(2, true), "the lone region starts open");
        view.toggle(2, true);
        assert!(!view.is_open(2, true), "and can be closed");
        view.clear();
        assert!(view.is_open(2, true));
    }

    #[test]
    fn open_entries_stay_open_when_the_comparison_is_rebuilt() {
        use crate::app::compare::DiffViewState;
        let names = TagNameIndex::default();
        let a = TagFile::new(SOUND_CLASSES).unwrap();
        let mut b = TagFile::new(SOUND_CLASSES).unwrap();
        add_block_element(&mut b, "sound classes").unwrap();
        let first = DiffTree::between(&a, &b, &names);
        let mut view = DiffViewState::default();
        view.compare("a tag");
        view.follow(&first);
        view.expanded.extend(first.collapsible_entries());
        assert_eq!(view.expanded.len(), 1);

        // Git Review refreshing builds the same comparison again.
        let rebuilt = DiffTree::between(&a, &b, &names);
        assert_ne!(rebuilt.generation, first.generation);
        view.compare("a tag");
        view.follow(&rebuilt);
        assert_eq!(view.expanded.iter().copied().collect::<Vec<_>>(), rebuilt.collapsible_entries());

        // An entry that is gone is forgotten, and another tag starts closed.
        add_block_element(&mut b, "sound classes").unwrap();
        let mut grown = DiffTree::between(&a, &b, &names);
        view.follow(&grown);
        assert_eq!(view.expanded.len(), 1, "entry 0 is still there and open");
        view.compare("another tag");
        grown.generation += 1;
        view.follow(&grown);
        assert!(view.expanded.is_empty());
    }

    /// Siblings that would share an id -- two headings with the same text, an
    /// entry pair that repeats -- get ids of their own, and the same ones each
    /// time the tree is built.
    #[test]
    fn same_named_siblings_get_ids_of_their_own() {
        let side = |index| EntrySide { index, label: String::new(), named_by_path: false };
        let entry = || DiffNode::Entry(DiffEntry {
            id: 0,
            before: Some(side(0)),
            after: Some(side(0)),
            moved: false,
            fields: 0,
            children: Vec::new(),
        });
        let group = || DiffNode::Group(DiffGroup { label: "regions".to_owned(), counts: None, children: vec![entry(), entry()] });
        let ids = || {
            let mut nodes = vec![group(), group()];
            place_ids(&mut nodes, 7);
            nodes
                .iter()
                .flat_map(|node| match node {
                    DiffNode::Group(group) => group.children.iter().filter_map(|child| match child {
                        DiffNode::Entry(entry) => Some(entry.id),
                        _ => None,
                    }).collect::<Vec<_>>(),
                    _ => Vec::new(),
                })
                .collect::<Vec<_>>()
        };
        let first = ids();
        let distinct: std::collections::HashSet<_> = first.iter().collect();
        assert_eq!(distinct.len(), 4, "entries under same-named headings share ids: {first:?}");
        assert_eq!(ids(), first, "the ids changed from one build to the next");
    }

    #[test]
    fn flags_list_only_the_flags_that_flipped_by_name() {
        let names = TagNameIndex::default();
        let with_flags = |input: &str| {
            let mut tag = TagFile::new(SOUND_CLASSES).unwrap();
            add_block_element(&mut tag, "sound classes").unwrap();
            let applied = crate::core::document::apply::apply_pending_edits(
                &mut tag,
                vec![PendingFieldEdit {
                    path: "sound classes[0]/flags".to_owned(),
                    input: input.to_owned(),
                }],
                &mut Dirty::default(),
                Some(crate::core::game::GameId::Halo3),
            );
            assert!(applied.status.is_some(), "the edit has to land");
            tag
        };
        // Bit 0 cleared, bit 2 set; bit 1 stays set and isn't listed.
        let tree = DiffTree::between(&with_flags("3"), &with_flags("6"), &names);
        assert_eq!(tree.changes, 1, "one field changed: {tree:#?}");
        let [DiffNode::Field(field)] = entries(&tree.nodes)[0].children.as_slice() else {
            panic!("one field: {tree:#?}");
        };
        let flipped: Vec<_> = field
            .flags
            .iter()
            .map(|flag| (flag.name.as_str(), flag.before, flag.after))
            .collect();
        assert_eq!(
            flipped,
            [
                ("plays during pause", Some(true), Some(false)),
                ("no object obstruction", Some(false), Some(true)),
            ]
        );
        let text = tree.copy_text("Before", "After");
        assert!(text.contains("flags: plays during pause on → off"), "{text}");

        // Swapped, the boxes swap too.
        assert_eq!(field.flags[0].sides(true), (Some(false), Some(true)));
        let text = tree.copy_text_shown(true, "After", "Before");
        assert!(text.contains("flags: plays during pause off → on"), "{text}");

        // An added entry lists the flags it has set.
        let tree = DiffTree::between(&TagFile::new(SOUND_CLASSES).unwrap(), &with_flags("6"), &names);
        let fields = &entries(&tree.nodes)[0].children;
        let flags = fields
            .iter()
            .find_map(|node| match node {
                DiffNode::Field(field) if field.label == "flags" => Some(field),
                _ => None,
            })
            .expect("the flags field");
        let set: Vec<_> = flags.flags.iter().map(|flag| (flag.name.as_str(), flag.after)).collect();
        assert_eq!(set, [("bypass default dsp effects", Some(true)), ("no object obstruction", Some(true))]);
    }

    #[test]
    fn a_changed_value_lists_both_sides_under_its_entry() {
        let names = TagNameIndex::default();
        let mut a = TagFile::new(SOUND_CLASSES).unwrap();
        add_block_element(&mut a, "sound classes").unwrap();
        let mut b = TagFile::new(SOUND_CLASSES).unwrap();
        add_block_element(&mut b, "sound classes").unwrap();
        let path = "sound classes[0]/priority";
        let mut dirty = Dirty::default();
        let applied = crate::core::document::apply::apply_pending_edits(
            &mut b,
            vec![PendingFieldEdit {
                path: path.to_owned(),
                input: "7".to_owned(),
            }],
            &mut dirty,
            Some(crate::core::game::GameId::Halo3),
        );
        assert!(applied.status.is_some(), "the edit has to land");
        let tree = DiffTree::between(&a, &b, &names);
        assert_eq!(tree.changes, 1, "{tree:#?}");
        let entry = entries(&tree.nodes)[0];
        assert!(entry.only_side().is_none());
        let [DiffNode::Field(field)] = entry.children.as_slice() else {
            panic!("one field: {entry:#?}");
        };
        assert_eq!(field.after, Some(DiffValue::Text("7".to_owned())));
        let text = tree.copy_text("Before", "After");
        assert!(text.contains("sound classes\n  0."), "{text}");
        assert!(text.contains(": 0 → 7 (+7)"), "{text}");
    }

    #[test]
    fn numbers_show_a_signed_change() {
        assert_eq!(numeric_change("32", "36"), Some((Ordering::Greater, "+4".to_owned())));
        assert_eq!(numeric_change("1", "0.75"), Some((Ordering::Less, "−0.25".to_owned())));
        assert_eq!(numeric_change("1", "1"), None);
        assert_eq!(numeric_change("NONE", "1"), None);
        assert_eq!(numeric_change("inf", "1"), None);
    }

    /// An exponent at the integer limit parses as a finite number, and its
    /// precision must clamp rather than overflow.
    #[test]
    fn an_extreme_exponent_does_not_overflow_the_precision() {
        assert_eq!(decimal_places("1.5e-2147483647"), 15);
        assert_eq!(decimal_places("1.5e-9223372036854775808"), 15);
        assert_eq!(decimal_places("1.5e9223372036854775807"), 0);
        assert!(numeric_change("1.5e-2147483647", "1").is_some());
    }

    /// A new tag lists its blocks' entries as rows to open, not every field.
    #[test]
    fn a_whole_tag_on_one_side_lists_entries_as_rows() {
        let names = TagNameIndex::default();
        let mut tag = TagFile::new(SOUND_CLASSES).unwrap();
        add_block_element(&mut tag, "sound classes").unwrap();
        add_block_element(&mut tag, "sound classes").unwrap();
        let tree = DiffTree::one_sided(&tag, DiffSide::After, &names);
        assert_eq!(tree.whole_tag, Some(DiffSide::After));
        assert_eq!(tree.collapsible_entries().len(), 2);
        let text = tree.copy_text("Before", "After");
        assert!(text.contains("New tag"), "{text}");
        assert!(text.contains("+ 0."), "{text}");
        assert!(text.contains("+ 1."), "{text}");
    }

    #[test]
    fn moved_entries_say_which_way() {
        let entry = DiffEntry {
            id: 1,
            before: Some(EntrySide {
                index: 3,
                label: "3. ammo pack".to_owned(),
                named_by_path: false,
            }),
            after: Some(EntrySide {
                index: 1,
                label: "1. ammo pack".to_owned(),
                named_by_path: false,
            }),
            moved: true,
            fields: 0,
            children: Vec::new(),
        };
        assert_eq!(entry.moved_by().map(moved_text).as_deref(), Some("↑ 2"));
        let tree = DiffTree {
            nodes: vec![DiffNode::Entry(entry)],
            ..Default::default()
        };
        assert_eq!(
            tree.copy_text("Before", "After"),
            "Before → After\n3. ammo pack → 1. ammo pack (↑ 2)"
        );
        assert_eq!(
            tree.copy_text_shown(true, "Before", "After"),
            "Before → After\n1. ammo pack → 3. ammo pack (↓ 2)"
        );
    }
}

//! Block jumps: the parent-block path, breadcrumbs, and scrolling to a jumped-to block or field.

use super::*;

/// Nearest ancestor block/array, identified by its element index. Struct
/// segments have no header to jump to, so skip them (or return `None`).
pub(in crate::app) fn parent_block_path(path: &str) -> Option<String> {
    let cut = path.rfind('/')?;
    let ancestors = &path[..cut];
    let close = ancestors.rfind(']')?;
    let open = ancestors[..close].rfind('[')?;
    Some(ancestors[..open].to_owned())
}

/// A readable breadcrumb for a block path: cleaned segments (index/ordinal
/// suffixes dropped) joined with ` › `, e.g. `regions[0]/permutations` →
/// `regions › permutations`. Backed by the engine's `TagFieldPath`.
pub(in crate::app::editor::fields) fn breadcrumb_for_path(path: &str) -> String {
    blam_tags::TagFieldPath::parse(path).breadcrumb()
}

/// egui-memory key holding the block path that a pending jump into `tag_key`
/// should scroll into view on the next frame.
///
/// Keyed by the tag, so a pane showing another tag with a block at the same
/// path neither scrolls to it nor consumes the request meant for this one.
pub(in crate::app) fn jump_target_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("foundation_jump_to_block", tag_key))
}

/// A parent or index-reference jump belongs to the exact tag pane that initiated it. Matching
/// block paths in another pane or editing kit must never consume this request.
pub(in crate::app) fn parent_block_jump_id(view_scope: &str, tag_key: &str) -> egui::Id {
    egui::Id::unique(("foundation_parent_block_jump", view_scope, tag_key))
}

pub(super) const BLOCK_JUMP_SCROLL_LEAD: f32 = 80.0;
pub(super) const BLOCK_JUMP_HIGHLIGHT_SECONDS: f64 = 1.25;

/// Give the destination some visual context instead of pinning its header to
/// the very top edge. The leading area is roughly two ordinary field rows.
pub(super) fn block_jump_scroll_rect(header: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(header.left(), header.top() - BLOCK_JUMP_SCROLL_LEAD),
        header.max,
    )
}

/// Field paths produced by the renderer include exact `#ordinal` suffixes,
/// while a few older callers still provide readable paths without them.
/// Preserve concrete element indices while accepting either spelling.
pub(super) fn block_paths_match(left: &str, right: &str) -> bool {
    strip_field_ordinals(left) == strip_field_ordinals(right)
}

pub(super) fn strip_field_ordinals(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut ordinal = false;
    for ch in path.chars() {
        match ch {
            '#' => ordinal = true,
            '/' | '[' if ordinal => {
                ordinal = false;
                out.push(ch);
            }
            _ if ordinal => {}
            _ => out.push(ch),
        }
    }
    out
}

pub(super) fn block_jump_opens_path(target: &str, candidate: &str) -> bool {
    let target = strip_node_indices(target);
    let candidate = strip_node_indices(candidate);
    candidate.is_empty()
        || target == candidate
        || (target.len() > candidate.len()
            && target.starts_with(&candidate)
            && target.as_bytes()[candidate.len()] == b'/')
}

/// Consume a pending field jump aimed at `path`: when Find or a reference jump
/// targets this row, scroll a `row_height`-tall rect at the cursor to the
/// centre, clear the one-shot field target (and the block target when it names
/// the same path), and request a repaint so the scroll lands. Returns whether
/// the jump was for this row. Every row kind that can be a jump target (field
/// rows, injected explanations, HUD documentation) goes through here, so they
/// cannot drift apart.
pub(in crate::app::editor::fields) fn consume_field_jump(
    ui: &mut Ui,
    edit: &FieldEditContext<'_>,
    path: &str,
    row_height: f32,
) -> bool {
    if edit.field_nav.is_none() {
        return false;
    }
    let targeted = ui
        .data(|data| data.get_temp::<String>(field_jump_target_id(edit.tag_key)))
        .as_deref()
        == Some(path);
    if !targeted {
        return false;
    }
    let target = egui::Rect::from_min_size(
        ui.cursor().min,
        Vec2::new(ui.available_width().max(1.0), row_height),
    );
    ui.scroll_to_rect(target, Some(egui::Align::Center));
    ui.data_mut(|data| {
        data.remove::<String>(field_jump_target_id(edit.tag_key));
        if data.get_temp::<String>(jump_target_id(edit.tag_key)).as_deref() == Some(path) {
            data.remove::<String>(jump_target_id(edit.tag_key));
        }
    });
    ui.ctx().request_repaint();
    true
}

/// egui-memory key holding the exact (indexed) field path that a pending
/// reference-jump should scroll into view and pulse on the next frame. Consumed
/// by [`draw_field`] when it draws the matching leaf.
pub(in crate::app) fn field_jump_target_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("foundation_jump_to_field", tag_key))
}

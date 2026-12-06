//! How a workspace's tabs were laid out when the session was saved: their
//! order, how they were split, and which tab was in front of each group.
//!
//! A [`SessionLayout`] mirrors the kit's `egui_tiles` tree with its leaves
//! replaced by something that names a pane without a tile id: a tag key while
//! it is read off the tree, a [`SessionPaneRef`] in the session itself (an
//! index into the kit's saved tags or folders, or one of the libraries), and
//! a pane index in the file. Session format 7 writes it; older sessions read
//! back as one tab group in the order they used to restore in.

use eframe::egui;
use serde_json::{Value, json};
use std::collections::HashSet;

/// One pane of a saved workspace: the tag or folder at that index in the
/// kit's saved lists, or one of the libraries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum SessionPaneRef {
    Tag(usize),
    Folder(usize),
    BitmapLibrary,
    ModelLibrary,
}

/// Which way a split lays out its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SessionSplit {
    Horizontal,
    Vertical,
}

/// A saved tab layout, with leaves of type `P`.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum SessionLayout<P> {
    Pane(P),
    /// A tab group, and the index of the child in front of it.
    Tabs { children: Vec<SessionLayout<P>>, active: Option<usize> },
    /// A split, with each child's share of the space.
    Split { dir: SessionSplit, children: Vec<SessionLayout<P>>, shares: Vec<f32> },
    /// A grid, laid out automatically.
    Grid { children: Vec<SessionLayout<P>> },
}

impl<P> SessionLayout<P> {
    /// The leaves in tab order: depth first, children in order.
    pub(in crate::app) fn leaves(&self) -> Vec<&P> {
        let mut out = Vec::new();
        self.collect_leaves(&mut out);
        out
    }

    fn collect_leaves<'a>(&'a self, out: &mut Vec<&'a P>) {
        match self {
            SessionLayout::Pane(pane) => out.push(pane),
            SessionLayout::Tabs { children, .. }
            | SessionLayout::Split { children, .. }
            | SessionLayout::Grid { children } => {
                for child in children {
                    child.collect_leaves(out);
                }
            }
        }
    }

    /// The layout with each leaf mapped through `f`, leaves it returns `None`
    /// for dropped, and containers left empty dropped with them. A tab group
    /// whose front tab went shows the tab before it, as closing that tab does.
    pub(in crate::app) fn filter_map<Q>(&self, f: &mut impl FnMut(&P) -> Option<Q>) -> Option<SessionLayout<Q>> {
        match self {
            SessionLayout::Pane(pane) => f(pane).map(SessionLayout::Pane),
            SessionLayout::Tabs { children, active } => {
                let mut kept = Vec::new();
                let mut new_active = None;
                for (index, child) in children.iter().enumerate() {
                    if let Some(child) = child.filter_map(f) {
                        kept.push(child);
                    }
                    if Some(index) == *active {
                        new_active = Some(kept.len().saturating_sub(1));
                    }
                }
                (!kept.is_empty()).then(|| SessionLayout::Tabs {
                    active: new_active.map(|at| at.min(kept.len() - 1)),
                    children: kept,
                })
            }
            SessionLayout::Split { dir, children, shares } => {
                let mut kept = Vec::new();
                let mut kept_shares = Vec::new();
                for (index, child) in children.iter().enumerate() {
                    if let Some(child) = child.filter_map(f) {
                        kept.push(child);
                        kept_shares.push(shares.get(index).copied().unwrap_or(1.0));
                    }
                }
                (!kept.is_empty()).then_some(SessionLayout::Split { dir: *dir, children: kept, shares: kept_shares })
            }
            SessionLayout::Grid { children } => {
                let kept: Vec<_> = children.iter().filter_map(|child| child.filter_map(f)).collect();
                (!kept.is_empty()).then_some(SessionLayout::Grid { children: kept })
            }
        }
    }
}

impl<P: Clone + Eq + std::hash::Hash> SessionLayout<P> {
    /// `layout` holding every pane of `all` exactly once: leaves not in `all`
    /// and repeats are dropped, and panes it lacks are added in `all`'s order,
    /// to the root's tab group, or beside the root in a new group. With no
    /// layout at all the panes make one tab group with the last in front,
    /// which is how a session written before layouts restored: each pane
    /// opened in front of the one before.
    pub(in crate::app) fn complete(layout: Option<&SessionLayout<P>>, all: &[P]) -> Option<SessionLayout<P>> {
        let wanted: HashSet<&P> = all.iter().collect();
        let mut seen = HashSet::new();
        let layout = layout.and_then(|layout| {
            layout.filter_map(&mut |pane: &P| (wanted.contains(pane) && seen.insert(pane.clone())).then(|| pane.clone()))
        });
        let missing: Vec<SessionLayout<P>> = all
            .iter()
            .filter(|pane| seen.insert((*pane).clone()))
            .map(|pane| SessionLayout::Pane(pane.clone()))
            .collect();
        if missing.is_empty() {
            return layout;
        }
        let group = |children: Vec<SessionLayout<P>>, active: usize| SessionLayout::Tabs { children, active: Some(active) };
        Some(match layout {
            None => {
                let last = missing.len() - 1;
                group(missing, last)
            }
            Some(SessionLayout::Tabs { mut children, active }) => {
                children.extend(missing);
                SessionLayout::Tabs { children, active }
            }
            Some(pane @ SessionLayout::Pane(_)) => {
                let mut children = vec![pane];
                children.extend(missing);
                group(children, 0)
            }
            Some(SessionLayout::Split { dir, mut children, mut shares }) => {
                children.push(group(missing, 0));
                shares.push(1.0);
                SessionLayout::Split { dir, children, shares }
            }
            Some(SessionLayout::Grid { mut children }) => {
                children.push(group(missing, 0));
                SessionLayout::Grid { children }
            }
        })
    }
}

impl SessionLayout<String> {
    /// The layout of `tree`, leaves named by their pane keys; `None` when the
    /// tree is empty.
    pub(in crate::app) fn from_tree(tree: &egui_tiles::Tree<String>) -> Option<Self> {
        fn node(tiles: &egui_tiles::Tiles<String>, id: egui_tiles::TileId) -> Option<SessionLayout<String>> {
            match tiles.get(id)? {
                egui_tiles::Tile::Pane(key) => Some(SessionLayout::Pane(key.clone())),
                egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs)) => {
                    let mut children = Vec::new();
                    let mut active = None;
                    for &child in &tabs.children {
                        if let Some(layout) = node(tiles, child) {
                            if tabs.active == Some(child) {
                                active = Some(children.len());
                            }
                            children.push(layout);
                        }
                    }
                    (!children.is_empty()).then_some(SessionLayout::Tabs { children, active })
                }
                egui_tiles::Tile::Container(egui_tiles::Container::Linear(linear)) => {
                    let mut children = Vec::new();
                    let mut shares = Vec::new();
                    for &child in &linear.children {
                        if let Some(layout) = node(tiles, child) {
                            children.push(layout);
                            shares.push(linear.shares[child]);
                        }
                    }
                    let dir = match linear.dir {
                        egui_tiles::LinearDir::Horizontal => SessionSplit::Horizontal,
                        egui_tiles::LinearDir::Vertical => SessionSplit::Vertical,
                    };
                    (!children.is_empty()).then_some(SessionLayout::Split { dir, children, shares })
                }
                egui_tiles::Tile::Container(egui_tiles::Container::Grid(grid)) => {
                    let children: Vec<_> = grid.children().filter_map(|&child| node(tiles, child)).collect();
                    (!children.is_empty()).then_some(SessionLayout::Grid { children })
                }
            }
        }
        node(&tree.tiles, tree.root()?)
    }

    /// A tile tree laid out as this, with id `id`.
    pub(in crate::app) fn to_tree(&self, id: egui::Id) -> egui_tiles::Tree<String> {
        fn insert(layout: &SessionLayout<String>, tiles: &mut egui_tiles::Tiles<String>) -> egui_tiles::TileId {
            match layout {
                SessionLayout::Pane(key) => tiles.insert_pane(key.clone()),
                SessionLayout::Tabs { children, active } => {
                    let ids: Vec<_> = children.iter().map(|child| insert(child, tiles)).collect();
                    let mut tabs = egui_tiles::Tabs::new(ids.clone());
                    if let Some(&front) = active.and_then(|at| ids.get(at)) {
                        tabs.set_active(front);
                    }
                    tiles.insert_container(tabs)
                }
                SessionLayout::Split { dir, children, shares } => {
                    let ids: Vec<_> = children.iter().map(|child| insert(child, tiles)).collect();
                    let dir = match dir {
                        SessionSplit::Horizontal => egui_tiles::LinearDir::Horizontal,
                        SessionSplit::Vertical => egui_tiles::LinearDir::Vertical,
                    };
                    let mut linear = egui_tiles::Linear::new(dir, ids.clone());
                    for (&child, &share) in ids.iter().zip(shares) {
                        if share.is_finite() && share > 0.0 {
                            linear.shares.set_share(child, share);
                        }
                    }
                    tiles.insert_container(linear)
                }
                SessionLayout::Grid { children } => {
                    let ids: Vec<_> = children.iter().map(|child| insert(child, tiles)).collect();
                    tiles.insert_grid_tile(ids)
                }
            }
        }
        let mut tiles = egui_tiles::Tiles::default();
        let root = insert(self, &mut tiles);
        egui_tiles::Tree::new(id, root, tiles)
    }
}

impl SessionLayout<usize> {
    /// The layout as a session file writes it, leaves as pane indices.
    pub(in crate::app) fn to_json(&self) -> Value {
        match self {
            SessionLayout::Pane(index) => json!({ "pane": index }),
            SessionLayout::Tabs { children, active } => json!({
                "tabs": children.iter().map(Self::to_json).collect::<Vec<_>>(),
                "active": active,
            }),
            SessionLayout::Split { dir, children, shares } => {
                let key = match dir {
                    SessionSplit::Horizontal => "horizontal",
                    SessionSplit::Vertical => "vertical",
                };
                let mut object = serde_json::Map::new();
                object.insert(key.to_owned(), Value::Array(children.iter().map(Self::to_json).collect()));
                object.insert("shares".to_owned(), json!(shares));
                Value::Object(object)
            }
            SessionLayout::Grid { children } => json!({
                "grid": children.iter().map(Self::to_json).collect::<Vec<_>>(),
            }),
        }
    }

    /// The layout a session file wrote, or `None` for anything it cannot
    /// read. Children it cannot read are left out.
    pub(in crate::app) fn from_json(value: &Value) -> Option<Self> {
        let children = |key: &str| -> Option<Vec<Self>> {
            Some(value.get(key)?.as_array()?.iter().filter_map(Self::from_json).collect())
        };
        if let Some(index) = value.get("pane").and_then(Value::as_u64) {
            return usize::try_from(index).ok().map(SessionLayout::Pane);
        }
        if let Some(children) = children("tabs") {
            let active = value
                .get("active")
                .and_then(Value::as_u64)
                .and_then(|at| usize::try_from(at).ok())
                .filter(|&at| at < children.len());
            return (!children.is_empty()).then_some(SessionLayout::Tabs { children, active });
        }
        for (key, dir) in [("horizontal", SessionSplit::Horizontal), ("vertical", SessionSplit::Vertical)] {
            if let Some(children) = children(key) {
                let shares: Vec<f32> = value
                    .get("shares")
                    .and_then(Value::as_array)
                    .map(|shares| shares.iter().map(|share| share.as_f64().unwrap_or(1.0) as f32).collect())
                    .unwrap_or_default();
                let shares = (0..children.len()).map(|at| shares.get(at).copied().unwrap_or(1.0)).collect();
                return (!children.is_empty()).then_some(SessionLayout::Split { dir, children, shares });
            }
        }
        let children = children("grid")?;
        (!children.is_empty()).then_some(SessionLayout::Grid { children })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(key: &str) -> SessionLayout<String> {
        SessionLayout::Pane(key.to_owned())
    }

    fn split() -> SessionLayout<String> {
        SessionLayout::Split {
            dir: SessionSplit::Horizontal,
            children: vec![
                SessionLayout::Tabs { children: vec![pane("a"), pane("b"), pane("c")], active: Some(1) },
                pane("d"),
            ],
            shares: vec![2.0, 1.0],
        }
    }

    /// A split of a tab group and a pane comes back from its tile tree as it
    /// went in: the order, the front tab and the shares.
    #[test]
    fn a_layout_survives_the_tile_tree() {
        let layout = split();
        let tree = layout.to_tree(egui::Id::unique("session_layout_test"));
        assert_eq!(SessionLayout::from_tree(&tree), Some(layout));
    }

    /// A layout survives the session file, pane indices and all.
    #[test]
    fn a_layout_survives_the_session_file() {
        let mut index = 0;
        let layout = split().filter_map(&mut |_: &String| {
            index += 1;
            Some(index - 1)
        });
        let layout = layout.unwrap();
        assert_eq!(SessionLayout::from_json(&layout.to_json()), Some(layout));
    }

    /// Dropping the front tab shows the one before it; dropping every pane of
    /// a group drops the group, and its share with it.
    #[test]
    fn filtering_drops_empty_groups_and_moves_the_front_tab() {
        let without_b = split().filter_map(&mut |key: &String| (key != "b").then(|| key.clone()));
        assert_eq!(
            without_b,
            Some(SessionLayout::Split {
                dir: SessionSplit::Horizontal,
                children: vec![SessionLayout::Tabs { children: vec![pane("a"), pane("c")], active: Some(0) }, pane("d")],
                shares: vec![2.0, 1.0],
            })
        );
        let only_d = split().filter_map(&mut |key: &String| (key == "d").then(|| key.clone()));
        assert_eq!(
            only_d,
            Some(SessionLayout::Split { dir: SessionSplit::Horizontal, children: vec![pane("d")], shares: vec![1.0] })
        );
    }

    /// No layout completes to one tab group in the given order with the last
    /// in front; a layout missing a pane gets it, and loses one it should not
    /// hold or holds twice.
    #[test]
    fn completing_a_layout_holds_every_pane_once() {
        let all: Vec<String> = ["x", "y"].map(str::to_owned).to_vec();
        assert_eq!(
            SessionLayout::complete(None, &all),
            Some(SessionLayout::Tabs { children: vec![pane("x"), pane("y")], active: Some(1) })
        );
        let twice = SessionLayout::Tabs { children: vec![pane("y"), pane("y"), pane("gone")], active: Some(0) };
        assert_eq!(
            SessionLayout::complete(Some(&twice), &all),
            Some(SessionLayout::Tabs { children: vec![pane("y"), pane("x")], active: Some(0) })
        );
    }
}

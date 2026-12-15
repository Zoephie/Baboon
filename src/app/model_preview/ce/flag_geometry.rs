//! A Halo CE flag's cloth as preview geometry: the tag read, its cells
//! tessellated and appended to the model.

use blam_tags::{TagFile, TagStruct};
use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::object_block;
use crate::app::model_preview::data::ModelPreviewLayer;
use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::data::RenderModelPreviewBatch;
use crate::app::model_preview::data::RenderModelPreviewMaterial;
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
use crate::app::model_preview::data::RenderModelPreviewVertex;
use crate::app::model_preview::load::TagReader;
use blam_sim::objects::object_markers_halo1::CeObjectMarkers;
use blam_sim::physics::point_physics::PointPhysics;
use blam_sim::tag_files::tag_options_halo1::CeOption;
use blam_sim::objects::flags_halo1::*;
#[allow(unused_imports)]
use blam_sim::objects::flags_halo1::*;

pub fn read_flag(
    reader: &TagReader,
    path: &str,
    owner: u8,
    markers: &CeObjectMarkers,
    preview: &mut RenderModelPreview,
) -> Option<CeFlagAt> {
    let tag = reader.load(path, "flag", *b"flag").ok()?;
    let root = tag.root();
    let width = root.read_int_any("width").unwrap_or(0);
    let height = root.read_int_any("height").unwrap_or(0);
    // `flag_new`: one too big, or with no blue shader, does nothing.
    let blue = root
        .read_tag_ref_with_group("blue flag shader")
        .filter(|(_, path)| !path.is_empty());
    // Fewer than two points a side would have no cells; the game divides by zero.
    if width * height >= 225 || !(2..40).contains(&width) || height < 2 {
        return None;
    }
    let blue = blue?;
    // `flag_render_proper`: the red shader for an object of team 0, else
    // blue; the preview's object has no team.
    let (shader_group, shader_path) = root
        .read_tag_ref_with_group("red flag shader")
        .filter(|(_, path)| !path.is_empty())
        .unwrap_or(blue);
    let physics_path = root
        .read_tag_ref_path("physics")
        .filter(|path| !path.is_empty())?;
    let physics = reader.load(&physics_path, "point_physics", *b"pphy").ok()?;
    let attachments: Vec<FlagAttachment> = elements(root, "attachment points")
        .iter()
        .map(|point| {
            let name = point.read_string("marker name").unwrap_or_default();
            // `flag_update_attachment` reads the first slot, the origin when
            // the marker is not found.
            let at = markers.get(&name, 1).first();
            let (node, position) = (at.node, at.position);
            FlagAttachment {
                height_to_next: point.read_int_any("height_to_next_attachment").unwrap_or(0) as i32,
                node,
                position,
            }
        })
        .collect();
    if attachments.is_empty() {
        return None;
    }
    let (width, height) = (width as usize, height as usize);
    let cells = cell_shapes(root, width, height, &attachments);
    let first_vertex = preview.vertices.len();
    let index_start = preview.indices.len() as u32;
    // `flag_render_proper`: u across the width, v down the height.
    preview.vertices.extend((0..width).flat_map(|x| {
        (0..height).map(move |y| RenderModelPreviewVertex {
            texcoord: [
                x as f32 / (width - 1) as f32,
                y as f32 / (height - 1) as f32,
            ],
            ..Default::default()
        })
    }));
    let at = |x: usize, y: usize| (first_vertex + x * height + y) as u32;
    for x in 0..width - 1 {
        for y in 0..height - 1 {
            let triangles: &[[(usize, usize); 3]] = match cells[x * (height - 1) + y] {
                CellShape::Whole => &[
                    [(x, y), (x + 1, y), (x, y + 1)],
                    [(x, y + 1), (x + 1, y), (x + 1, y + 1)],
                ],
                CellShape::NoBottomRight => &[[(x, y), (x, y + 1), (x + 1, y)]],
                CellShape::NoTopRight => &[[(x, y), (x, y + 1), (x + 1, y + 1)]],
                CellShape::NoBottomLeft => &[[(x, y), (x + 1, y + 1), (x + 1, y)]],
                CellShape::NoTopLeft => &[[(x, y + 1), (x + 1, y + 1), (x + 1, y)]],
                CellShape::Empty => &[],
            };
            for triangle in triangles {
                preview
                    .indices
                    .extend(triangle.iter().map(|&(x, y)| at(x, y)));
            }
        }
    }
    preview.materials.push(RenderModelPreviewMaterial {
        shader_path,
        shader_group,
        object: owner,
        ..Default::default()
    });
    let name = path.rsplit('\\').next().unwrap_or(path).to_owned();
    let permutation = "flag".to_owned();
    preview.regions.push(RenderModelPreviewRegion {
        name: name.clone(),
        permutations: vec![permutation.clone()],
    });
    preview.batches.push(RenderModelPreviewBatch {
        region_name: name,
        permutation_name: permutation,
        material_index: (preview.materials.len() - 1) as u16,
        index_start,
        index_count: preview.indices.len() as u32 - index_start,
        flat_color: None,
        layer: ModelPreviewLayer::Render,
        outline: Default::default(),
        sort_position: None,
    });
    let real = |name: &str| root.read_real(name).unwrap_or(0.0);
    Some(CeFlagAt {
        width,
        height,
        cell: [real("cell width"), real("cell height")],
        physics: PointPhysics::read(&physics),
        wind_noise: real("wind noise"),
        attachments,
        first_vertex,
    })
}

/// How a cell of the flag's grid is cut, as the game numbers them (0 to 5):
/// whole (two triangles), empty, or one triangle, named by the corner it
/// leaves out, with x across the width and y down the height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellShape {
    #[default]
    Whole,
    Empty,
    NoBottomRight,
    NoTopRight,
    NoBottomLeft,
    NoTopLeft,
}

impl CellShape {
    /// Whole on the near side of a cut, empty on the far.
    pub fn whole_unless(cut: bool) -> Self {
        if cut { Self::Empty } else { Self::Whole }
    }
}

/// `flag_tesselate_region`: across a square of cells, the diagonal takes
/// `shape`, the cells past it none, and the rest stay whole.
pub fn tesselate_region(
    cells: &mut [CellShape],
    width: usize,
    height: usize,
    x: i32,
    y: i32,
    size: i32,
    shape: CellShape,
) {
    for at_x in x..x + size {
        for at_y in y..y + size {
            if at_x < 0 || at_y < 0 || at_x >= width as i32 - 1 || at_y >= height as i32 - 1 {
                continue;
            }
            let across = if matches!(shape, CellShape::NoBottomLeft | CellShape::NoTopLeft) {
                at_x - x
            } else {
                size - at_x + x - 1
            };
            let down = if matches!(shape, CellShape::NoBottomLeft | CellShape::NoBottomRight) {
                at_y - y
            } else {
                y - at_y + size - 1
            };
            cells[at_x as usize * (height - 1) + at_y as usize] = if across == down {
                shape
            } else {
                CellShape::whole_unless(down > across)
            };
        }
    }
}

/// Each cell's shape, as `flag_set_attachment_shape` and
/// `flag_set_trailing_shape` cut them.
pub fn cell_shapes(
    root: TagStruct<'_>,
    width: usize,
    height: usize,
    attachments: &[FlagAttachment],
) -> Vec<CellShape> {
    let mut cells = vec![CellShape::Whole; (width - 1) * (height - 1)];
    let (w, h) = (width as i32, height as i32);
    if AttachedEdge::read(root, "attached edge shape").unwrap_or_default() != AttachedEdge::Flat {
        let mut row = 0;
        for attachment in attachments {
            if row >= h {
                break;
            }
            let span = attachment.height_to_next.clamp(0, h - row) & !1;
            let size = span >> 1;
            for x in 0..size {
                for y in row..row + size {
                    if x < w - 1 && y < h - 1 {
                        let down = y - row;
                        cells[x as usize * (height - 1) + y as usize] = if x == down {
                            CellShape::NoBottomLeft
                        } else {
                            CellShape::whole_unless(down > x)
                        };
                    }
                }
            }
            tesselate_region(&mut cells, width, height, 0, size + row, size, CellShape::NoTopLeft);
            row += span;
        }
    }
    let trailing = TrailingEdge::read(root, "trailing edge shape").unwrap_or_default();
    let offset = root.read_int_any("trailing edge shape offset").unwrap_or(0) as i32;
    cut_trailing_edge(&mut cells, width, height, trailing, offset);
    cells
}

/// `flag_set_trailing_shape`: the cells of a `width` by `height` flag cut to
/// its `trailing edge shape`, moved by its `offset`.
pub fn cut_trailing_edge(
    cells: &mut [CellShape],
    width: usize,
    height: usize,
    trailing: TrailingEdge,
    offset: i32,
) {
    use CellShape::{NoBottomRight, NoTopRight};
    let (w, h) = (width as i32, height as i32);
    let size = match trailing {
        TrailingEdge::Flat => return,
        TrailingEdge::TrapezoidShortTop | TrailingEdge::TrapezoidShortBottom => h - 1,
        TrailingEdge::ConcaveTriangular | TrailingEdge::ConvexTriangular => h >> 1,
    };
    let x = (w + offset - size - 1).max(0);
    let mut region = |y: i32, shape: CellShape| tesselate_region(cells, width, height, x, y, size, shape);
    match trailing {
        TrailingEdge::ConcaveTriangular => {
            region(0, NoBottomRight);
            region(size, NoTopRight);
        }
        TrailingEdge::ConvexTriangular => {
            region(0, NoTopRight);
            region(size, NoBottomRight);
        }
        TrailingEdge::TrapezoidShortTop => region(0, NoTopRight),
        TrailingEdge::TrapezoidShortBottom => region(0, NoBottomRight),
        TrailingEdge::Flat => {}
    }
}

/// The flags among `object`'s widgets, added to `preview` as meshes.
/// `markers` are the object's own, in the preview's space; `owner` is 0 for
/// the opened object and 1 for the weapon it holds.
pub(in crate::app::model_preview) fn read_ce_flags(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &CeObjectMarkers,
    preview: &mut RenderModelPreview,
) -> Vec<CeFlagAt> {
    let Some(block) = object_block(object, "widgets") else {
        return Vec::new();
    };
    let group = u32::from_be_bytes(*b"flag");
    let paths: Vec<String> = elements(block, "widgets")
        .iter()
        .filter_map(|widget| widget.read_tag_ref_with_group("reference"))
        .filter(|(kind, path)| *kind == group && !path.is_empty())
        .map(|(_, path)| path)
        .collect();
    paths
        .iter()
        .filter_map(|path| read_flag(reader, path, owner, markers, preview))
        .collect()
}

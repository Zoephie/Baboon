//! The section chrome the panel cards share with the bitmap editor: headers, sizing and the loading shells.

use super::super::super::ui_kit::style::{
    bold_font, foundation_block_text, foundation_group_bg, foundation_group_edge,
    foundation_section_bar,
};
use super::layout::{PREVIEW_HEADER_HEIGHT, PanelRects, in_rect};
use eframe::egui;
use eframe::egui::{RichText, Sense, Stroke, Ui, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ModelPreviewSectionPart {
    Header,
    Body,
}

/// The stats footer's height: a button and its 6-point margins, as the
/// Strings Editor's footer is.
pub(in crate::app::model_preview) const MODEL_PREVIEW_STATS_FOOTER_HEIGHT: f32 = 36.0;

pub(in crate::app::model_preview) const MODEL_PREVIEW_SECTION_GAP: f32 = 8.0;

/// The viewport card's title. Its header draws it itself, at the left of its
/// actions, and only when it has no model toggles to show there instead.
pub(in crate::app::model_preview) const MODEL_PREVIEW_TITLE: &str = "Model Preview";

/// A section header's title text.
pub(in crate::app::model_preview) fn section_title(ui: &mut Ui, title: &str) -> egui::Response {
    ui.label(
        RichText::new(title)
            .font(bold_font(12.5))
            .color(foundation_block_text()),
    )
}

pub(in crate::app::model_preview) fn draw_loading_section_body(ui: &mut Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(1.0), height.max(1.0)),
        Sense::hover(),
    );
    crate::app::shell::loading::paint_loading_rings(ui, rect);
}

/// Draw the panel's cards, and loading rings where the sidebar's will be,
/// before any model parsing begins. The post-pane worker hook starts the
/// actual build after this frame, so a tab switch never has to wait for a
/// complex render model or BSP to be walked.
pub(in crate::app::model_preview) fn draw_model_preview_loading_shells(
    ui: &mut Ui,
    rects: &PanelRects,
) {
    in_rect(ui, rects.setup, "model_setup_loading", |ui| {
        draw_loading_section_body(ui, rects.setup.height());
    });
    let cards = [
        (rects.preview, MODEL_PREVIEW_TITLE, PREVIEW_HEADER_HEIGHT),
        (
            rects.animation,
            "Animation Player",
            PREVIEW_HEADER_HEIGHT + animation_extra_header_height(rects.animation.width()) + 16.0,
        ),
    ];
    for (rect, title, chrome) in cards {
        in_rect(ui, rect, title, |ui| {
            let body = (rect.height() - chrome).max(1.0);
            draw_model_preview_section(ui, title, Some(body), |ui, part| match part {
                ModelPreviewSectionPart::Body => draw_loading_section_body(ui, body),
                ModelPreviewSectionPart::Header if title == MODEL_PREVIEW_TITLE => {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        section_title(ui, title);
                    });
                }
                ModelPreviewSectionPart::Header => {}
            });
        });
    }
}

/// How tall a card's header row is. A header that stacks takes whole rows
/// of this height, a line between each.
pub(in crate::app) const HEADER_ROW_HEIGHT: f32 = 40.0;

/// The Animation Player header's extra rows at `width`: its picker and
/// transport wrap under the title as the page narrows.
pub(in crate::app::model_preview) fn animation_extra_header_height(width: f32) -> f32 {
    let rows = if width >= 800.0 {
        0.0
    } else if width < 320.0 {
        3.0
    } else if width < 560.0 {
        2.0
    } else {
        1.0
    };
    rows * HEADER_ROW_HEIGHT
}

/// How a preview section lays out its header and body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum SectionKind {
    /// The title, then the controls from the header's right.
    Trailing,
    /// The Animation Player: its picker and controls after the title, on
    /// rows under it as the card narrows.
    Animation,
    /// A sound player, or an untitled card: the controls start after the
    /// title, on a second row below the wrap width.
    Leading,
    /// The Bitmap Preview: no title, the controls from the header's left
    /// (two rows below the wrap width), and the body edge to edge.
    Bitmap,
    /// The Model Preview: no title of the section's own, the controls from
    /// the header's right, and the body edge to edge.
    Model,
}

impl SectionKind {
    /// The kind a card titled `title` has always been given.
    pub(in crate::app) fn of_title(title: &str) -> Self {
        match title {
            "Animation Player" => Self::Animation,
            "Sound Player" | "Sound Looping Player" | "" => Self::Leading,
            "Bitmap Preview" => Self::Bitmap,
            MODEL_PREVIEW_TITLE => Self::Model,
            _ => Self::Trailing,
        }
    }
}

/// A fixed, full-width section styled like the Tag Fields group headers, with
/// room for compact controls on the right side of the header bar, laid out
/// as its title's [`SectionKind::of_title`].
pub(in crate::app) fn draw_model_preview_section(
    ui: &mut Ui,
    title: &str,
    min_body_height: Option<f32>,
    add_contents: impl FnMut(&mut Ui, ModelPreviewSectionPart),
) -> egui::Rect {
    let kind = SectionKind::of_title(title);
    draw_model_preview_section_with_header_wrap(ui, kind, title, min_body_height, None, add_contents)
}

/// Draws a preview section whose header actions can move to a second row once
/// the section is narrower than `header_wrap_width`. `title` is only shown.
pub(in crate::app) fn draw_model_preview_section_with_header_wrap(
    ui: &mut Ui,
    kind: SectionKind,
    title: &str,
    min_body_height: Option<f32>,
    header_wrap_width: Option<f32>,
    mut add_contents: impl FnMut(&mut Ui, ModelPreviewSectionPart),
) -> egui::Rect {
    const RADIUS: f32 = 5.0;
    // `allocate_ui` inherits its parent's layout. At wide widths this section
    // lives inside the horizontal Preview/Setup row, so establish a vertical
    // layout here instead of allowing the header, body and footer to become
    // siblings in that outer row.
    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
        let width = ui.available_width().max(1.0);
        let animation_header = kind == SectionKind::Animation;
        // Cards whose header holds a picker and controls after the title; an
        // untitled card's start at its left.
        let leading_header = matches!(kind, SectionKind::Animation | SectionKind::Leading);
        let bitmap_header = kind == SectionKind::Bitmap;
        let wrapped_bitmap_header = bitmap_header
            && header_wrap_width
                .map(|wrap_width| width < wrap_width)
                .unwrap_or(false);
        let edge_to_edge = matches!(kind, SectionKind::Model | SectionKind::Bitmap);
        // A sound player's header: one row, or two below its wrap width.
        let wrapped_leading_header = leading_header
            && !animation_header
            && header_wrap_width.is_some_and(|wrap_width| width < wrap_width);
        let extra_header_height = if wrapped_bitmap_header || wrapped_leading_header {
            HEADER_ROW_HEIGHT
        } else if animation_header {
            animation_extra_header_height(width)
        } else {
            0.0
        };
        let header_height = HEADER_ROW_HEIGHT + extra_header_height;
        let (header_rect, _) =
            ui.allocate_exact_size(Vec2::new(width, header_height), Sense::hover());
        ui.painter().rect_filled(
            header_rect,
            egui::CornerRadius {
                nw: (RADIUS) as u8,
                ne: (RADIUS) as u8,
                sw: 0,
                se: 0,
            },
            foundation_section_bar(),
        );
        // A line under each of the header's rows, the last over the body.
        let mut row_top = header_rect.top() + HEADER_ROW_HEIGHT;
        while row_top < header_rect.bottom() + 1.0 {
            ui.painter().hline(
                header_rect.x_range(),
                row_top,
                Stroke::new(1.0_f32, foundation_group_edge()),
            );
            row_top += HEADER_ROW_HEIGHT;
        }

        let header_content_rect = header_rect.shrink(8.0);
        let title_rect = if extra_header_height > 0.0 {
            egui::Rect::from_min_max(
                header_content_rect.min,
                egui::pos2(header_content_rect.max.x, header_content_rect.min.y + 24.0),
            )
        } else {
            header_content_rect
        };
        let mut title_ui = ui.new_child(egui::UiBuilder::new().max_rect(title_rect));
        title_ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            if !matches!(kind, SectionKind::Bitmap | SectionKind::Model) {
                section_title(ui, title);
            }
        });
        let actions_rect = if bitmap_header {
            header_content_rect
        } else if extra_header_height > 0.0 && !wrapped_leading_header {
            // The rows under the title's, each centred in its own.
            egui::Rect::from_min_max(
                egui::pos2(
                    header_content_rect.min.x,
                    header_rect.top() + HEADER_ROW_HEIGHT + 8.0,
                ),
                header_content_rect.max,
            )
        } else if leading_header {
            let title_width = ui
                .painter()
                .layout_no_wrap(title.to_owned(), bold_font(12.5), foundation_block_text())
                .size()
                .x;
            egui::Rect::from_min_max(
                egui::pos2(
                    header_content_rect.min.x
                        + if title.is_empty() { 0.0 } else { title_width + 16.0 },
                    header_content_rect.min.y,
                ),
                header_content_rect.max,
            )
        } else {
            header_content_rect
        };
        let mut actions_ui = ui.new_child(egui::UiBuilder::new().max_rect(actions_rect));
        if wrapped_bitmap_header {
            actions_ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                // A row's controls, then the next row's a whole row lower.
                ui.spacing_mut().item_spacing = Vec2::new(8.0, HEADER_ROW_HEIGHT - 24.0);
                add_contents(ui, ModelPreviewSectionPart::Header);
            });
        } else if leading_header || bitmap_header {
            actions_ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                add_contents(ui, ModelPreviewSectionPart::Header);
            });
        } else {
            actions_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                add_contents(ui, ModelPreviewSectionPart::Header);
            });
        }

        ui.add_space(-ui.spacing().item_spacing.y);
        let body = egui::Frame::NONE
            .fill(foundation_group_bg())
            .corner_radius(egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: (RADIUS) as u8,
                se: (RADIUS) as u8,
            })
            .inner_margin(egui::Margin::same(if edge_to_edge { 0 } else { 8 }))
            .show(ui, |ui| {
                ui.set_min_width((width - if edge_to_edge { 0.0 } else { 16.0 }).max(1.0));
                if let Some(min_body_height) = min_body_height {
                    ui.set_min_height(min_body_height);
                }
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    if edge_to_edge {
                        ui.spacing_mut().item_spacing.y = 0.0;
                    }
                    add_contents(ui, ModelPreviewSectionPart::Body);
                });
            });
        let container_rect = egui::Rect::from_min_max(header_rect.min, body.response.rect.max);
        ui.painter().rect_stroke(
            container_rect,
            RADIUS,
            Stroke::new(1.0_f32, foundation_group_edge()),
            egui::StrokeKind::Middle,
        );
        container_rect
    })
    .inner
}

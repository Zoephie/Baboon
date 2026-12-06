//! Bitmap panel, reimport paths, and preview image processing.

use super::*;
use crate::app::ui_kit::wheel::{combo_box_with_wheel_step, combo_popup_just_opened, combo_scroll_next_index, viewport_wheel_zoom};
use super::bitmap_sprites::{
    SpriteCanvas, apply_selection, draw_sequence_sidebar, draw_sprite_view_options, frame_rect,
    paint_image_registration, paint_sprite_overlay, pan_to, playback_selection, selected_sprite,
    selection_rect, selection_summary, split_bitmap_page, tag_sequences,
};
use blam_tags::bitmap::BitmapDefinition;
use std::fmt::Write as _;

/// The bitmap tag a page draws: the document, its browser entry, the kit's
/// names, and its (document id, edit revision) stamp, which keys the
/// preview's decoded images.
#[derive(Clone, Copy)]
pub(in crate::app) struct BitmapPage<'a> {
    pub(in crate::app) tag: &'a TagFile,
    pub(in crate::app) entry: &'a TagEntry,
    pub(in crate::app) names: &'a TagNameIndex,
    pub(in crate::app) stamp: (u64, u64),
}

pub(in crate::app) fn draw_bitmap_tag(
    ui: &mut Ui,
    ctx: &egui::Context,
    page: BitmapPage<'_>,
    preview: &mut BitmapPreviewState,
    expert_mode: bool,
    edit: &mut FieldEditContext<'_>,
) {
    let BitmapPage { tag, entry, names, stamp } = page;
    if expert_mode {
        draw_tag_metadata(ui, tag, entry, names);
    }
    draw_preview_panel_toggle(
        ui,
        &mut preview.active_tab,
        BitmapPanelTab::Fields,
        BitmapPanelTab::Texture,
        "Bitmap Preview",
        ButtonIcon::Bitmap,
    );
    ui.add_space(6.0);

    match preview.active_tab {
        BitmapPanelTab::Fields => {
            ScrollArea::both()
                .id_salt(("bitmap_fields_scroll", edit.view_scope))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(TAG_FIELD_SCROLL_MIN_WIDTH);
                    draw_struct_fields(ui, tag.root(), 0, "", edit);
                });
        }
        BitmapPanelTab::Texture => draw_bitmap_preview(ui, ctx, tag, entry, preview, stamp),
    }
}

/// Extraction stays available for read-only and packed bitmap tags too.
/// Classic games additionally retain the source color plate used by Tool.
pub(in crate::app) fn draw_bitmap_extract_button(
    ui: &mut Ui,
    entry: &TagEntry,
    game: Option<GameId>,
) -> Option<crate::app::browser::BrowserAction> {
    use crate::app::browser::{BrowserAction, bitmaps_keep_source_images, BITMAP_SOURCE_HOVER};
    let mut action = None;
    if game.is_some_and(bitmaps_keep_source_images) {
        icon_text_dropdown_button(ui, ButtonIcon::Export, "Extract", |ui| {
            if icon_text_button(ui, ButtonIcon::Export, "Bitmap Images…", true).clicked() {
                action = Some(BrowserAction::ExtractBitmap(entry.key.clone()));
                close_menu(ui);
            }
            if icon_text_button(ui, ButtonIcon::Export, "Source Image…", true)
                .on_hover_text(BITMAP_SOURCE_HOVER).clicked()
            {
                action = Some(BrowserAction::ExtractBitmapSource(entry.key.clone()));
                close_menu(ui);
            }
        });
    } else if icon_text_button(ui, ButtonIcon::Export, "Extract", true).clicked() {
        action = Some(BrowserAction::ExtractBitmap(entry.key.clone()));
    }
    action
}

pub(in crate::app) fn bitmap_reimport_data_path(
    entry: &TagEntry,
    tags_root: Option<&Path>,
) -> Option<String> {
    let TagEntryLocation::LooseFile(path) = &entry.location else {
        return None;
    };
    let tags_root = tags_root?;
    let rel = path.strip_prefix(tags_root).ok()?;
    let mut source = rel.to_path_buf();
    source.set_extension("");
    Some(tag_path::relative_tag_path(&source))
}

/// What reimporting a bitmap tag runs: the game's `tool` verb on the tag's
/// source image in the kit's data folder, after recovering that image from
/// the tag when the data folder has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct BitmapReimport {
    pub(in crate::app) command: String,
    /// Where to write the source image recovered from the tag first.
    pub(in crate::app) recover_to: Option<PathBuf>,
}

/// The source images `tool` reads for a bitmap, in the order it looks for
/// them: Halo CE and Halo 2 take TIFFs; Halo 3 and later's `bitmap_single`
/// takes any of its image types.
fn bitmap_source_extensions(game: GameId) -> &'static [&'static str] {
    match game {
        GameId::HaloCe | GameId::Halo2 => &["tif", "tiff"],
        _ => &["tif", "tiff", "dds", "pfm", "bmp", "jpg", "jpeg", "tga", "png", "ppm", "dib", "hdr", "pic"],
    }
}

/// How to reimport the bitmap whose tag is at `data_path` (relative, `\`,
/// no extension) in a kit of `game` whose data folder is `data`.
///
/// Each game's tool imports one image with a different verb: Halo CE's
/// `bitmap <path>`, Halo 3 and later's `bitmap_single <path with its
/// extension>`. Halo 2's has none, so its `bitmaps` imports the image's
/// whole folder. `bitmaps` given one image's path, as this used to run,
/// looks for a folder of that name and imports nothing.
///
/// With no source image in the data folder, a Halo CE or Halo 2 tag's own
/// color plate is written there first; later games' tags keep none.
pub(in crate::app) fn bitmap_reimport_plan(game: GameId, data: &Path, data_path: &str) -> Result<BitmapReimport, String> {
    let on_disk = |relative: &str| data.join(tag_path::to_relative(relative));
    let existing = bitmap_source_extensions(game)
        .iter()
        .find(|extension| on_disk(&format!("{data_path}.{extension}")).is_file());
    let classic = matches!(game, GameId::HaloCe | GameId::Halo2);
    let (extension, recover_to) = match existing {
        Some(extension) => (*extension, None),
        None if classic => ("tif", Some(on_disk(&format!("{data_path}.tif")))),
        None => {
            return Err(format!(
                "No source image for {data_path} in the data folder, and this game's bitmap tags don't keep one to recover"
            ));
        }
    };
    let command = match game {
        GameId::HaloCe => format!("tool bitmap \"{data_path}\""),
        GameId::Halo2 => {
            let folder = tag_path::parent(data_path).unwrap_or("");
            format!("tool bitmaps \"{folder}\"")
        }
        _ => format!("tool bitmap_single \"{data_path}.{extension}\""),
    };
    Ok(BitmapReimport { command, recover_to })
}

/// `stamp` is the document's id and revision: the tag's sequences are read
/// again when it moves.
pub(in crate::app) fn draw_bitmap_preview(
    ui: &mut Ui,
    ctx: &egui::Context,
    tag: &TagFile,
    entry: &TagEntry,
    preview: &mut BitmapPreviewState,
    stamp: (u64, u64),
) {
    // Decoded on a worker: a full-size block-compressed image can take a
    // noticeable time to expand to RGBA, and it used to hold the frame. The
    // level's compressed bytes are read out here, since the tag cannot leave
    // this thread; turning them into pixels happens off it. Until the image
    // asked for lands, the one decoded before stays on screen, so stepping
    // images or playing a sequence across pages does not flash a spinner.
    // A decode started before the tag was edited reads bytes that are no
    // longer the tag's: drop it, and start again from the current bytes.
    if preview.decoding.is_some() && preview.decoding_stamp != Some(stamp) {
        preview.decoding = None;
        preview.decoding_for = None;
        preview.decoding_stamp = None;
    }
    if let Some(receiver) = &preview.decoding {
        match receiver.try_recv() {
            Ok(result) => {
                preview.decoded = Some(result);
                preview.decoded_for = preview.decoding_for.take();
                preview.decoded_stamp = preview.decoding_stamp.take();
                preview.decoding = None;
                preview.texture_dirty = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                preview.decoded = Some(Err("The bitmap decode stopped unexpectedly".to_owned()));
                preview.decoded_for = preview.decoding_for.take();
                preview.decoded_stamp = preview.decoding_stamp.take();
                preview.decoding = None;
            }
        }
    }
    let mut wanted = (preview.image_index, preview.mip_index);
    if preview.decoding.is_none()
        && (preview.decoded.is_none()
            || preview.decoded_for != Some(wanted)
            || preview.decoded_stamp != Some(stamp))
    {
        // The decode clamps an image past the end to the last one; ask for
        // that image by its own index, so what is recorded as decoded is
        // what was, and the selection doesn't stay on a page the tag lost
        // (after an undo, or a reimport with fewer images).
        if let Ok(bitmap) = Bitmap::new(tag) {
            wanted.0 = clamp_image_index(wanted.0, bitmap.len());
            preview.image_index = wanted.0;
        }
        match extract_bitmap_level(tag, wanted.0, wanted.1) {
            Ok(level) => {
                let (sender, receiver) = std::sync::mpsc::channel();
                spawn_worker(
                    &sender,
                    ctx,
                    move || decode_bitmap_level(level).map_err(|error| error.to_string()),
                    |_| Err("decoding the bitmap panicked".to_owned()),
                );
                preview.decoding = Some(receiver);
                preview.decoding_for = Some(wanted);
                preview.decoding_stamp = Some(stamp);
            }
            Err(error) => {
                preview.decoded = Some(Err(error.to_string()));
                preview.decoded_for = Some(wanted);
                preview.decoded_stamp = Some(stamp);
            }
        }
    }
    if preview.decoded.is_none() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Decoding…").color(subtle_dark()));
        });
        return;
    }

    // A failed decode draws only its error below, without the image and mip
    // steppers, which need a decoded image's counts. Offer a way to the other
    // images and mips from the tag itself, or one bad image would trap the
    // tab on it.
    if matches!(preview.decoded, Some(Err(_))) {
        draw_bitmap_error_selection(ui, tag, preview);
    }
    let sprites = tag_sequences(preview, tag, stamp);
    draw_bitmap_preview_data(ui, ctx, &entry.key, preview, true, "Bitmap", sprites.as_deref());
}

/// `image` within a bitmap of `count` images: the last one when past the end.
fn clamp_image_index(image: usize, count: usize) -> usize {
    image.min(count.saturating_sub(1))
}

/// Image and mip steppers for a bitmap whose selected image failed to
/// decode, counted from the tag rather than from a decode.
fn draw_bitmap_error_selection(ui: &mut Ui, tag: &TagFile, preview: &mut BitmapPreviewState) {
    let image_count = Bitmap::new(tag).map_or(0, |bitmap| bitmap.len());
    let mip_count = Bitmap::new(tag)
        .ok()
        .and_then(|bitmap| bitmap.image(preview.image_index.min(image_count.saturating_sub(1))).map(|image| (image.mipmap_levels() as usize).max(1)))
        .unwrap_or(1);
    if image_count <= 1 && mip_count <= 1 {
        return;
    }
    ui.horizontal(|ui| {
        if image_count > 1 {
            if ui.add_enabled(preview.image_index > 0, egui::Button::new("◀")).clicked() {
                step_bitmap_selection(preview, -1, 0, image_count, mip_count);
            }
            ui.label(format!("Image {} of {image_count}", preview.image_index.min(image_count - 1) + 1));
            if ui.add_enabled(preview.image_index + 1 < image_count, egui::Button::new("▶")).clicked() {
                step_bitmap_selection(preview, 1, 0, image_count, mip_count);
            }
        }
        if mip_count > 1 {
            if ui.add_enabled(preview.mip_index > 0, egui::Button::new("◀")).clicked() {
                step_bitmap_selection(preview, 0, -1, image_count, mip_count);
            }
            ui.label(format!("Mip {} of {mip_count}", preview.mip_index.min(mip_count - 1) + 1));
            if ui.add_enabled(preview.mip_index + 1 < mip_count, egui::Button::new("▶")).clicked() {
                step_bitmap_selection(preview, 0, 1, image_count, mip_count);
            }
        }
    });
}

/// Move the selected image or mip by one, within the counts. Changing image
/// starts at its largest mip, as the decoded header's stepper does.
fn step_bitmap_selection(
    preview: &mut BitmapPreviewState,
    image_step: isize,
    mip_step: isize,
    image_count: usize,
    mip_count: usize,
) {
    if image_step != 0 {
        preview.image_index = clamp_image_index(preview.image_index.saturating_add_signed(image_step), image_count);
        preview.mip_index = 0;
    } else {
        preview.mip_index = preview
            .mip_index
            .saturating_add_signed(mip_step)
            .min(mip_count.saturating_sub(1));
    }
}

/// Render an already-decoded RGBA preview with the same controls and canvas as
/// Baboon's bitmap editor. Other asset systems (such as Chimp's Texture2D
/// packages) use this entry point so channel toggles, zooming, backgrounds and
/// pixel inspection stay identical rather than drifting into parallel viewers.
/// `image_label` names the outer selection axis: bitmap tags step through images
/// in a sequence, while Chimp's virtual textures step through layers.
/// `sprites` are a bitmap tag's sequences, which add the Sequences sidebar and
/// draw over the image; none leaves the canvas the whole page.
pub(in crate::app) fn draw_bitmap_preview_data(
    ui: &mut Ui,
    ctx: &egui::Context,
    texture_key: &str,
    preview: &mut BitmapPreviewState,
    supports_image_selection: bool,
    image_label: &str,
    sprites: Option<&BitmapDefinition>,
) {
    // Move the decoded payload out while the panel is drawn. This lets the
    // shared header/body callbacks mutate the rest of the preview state
    // without cloning a potentially very large RGBA buffer.
    let Some(decoded) = preview.decoded.take() else {
        return;
    };
    let data = match decoded {
        Ok(data) => data,
        Err(error) => {
            ui.colored_label(bitmap_error_text(), &error);
            preview.decoded = Some(Err(error));
            return;
        }
    };

    if preview.texture_dirty || preview.texture.is_none() {
        let image = filtered_bitmap_image(&data, preview);
        if let Some(texture) = preview.texture.as_mut() {
            texture.set(image, egui::TextureOptions::NEAREST);
        } else {
            preview.texture = Some(ctx.load_texture(
                format!("bitmap_preview_{texture_key}"),
                image,
                egui::TextureOptions::NEAREST,
            ));
        }
        preview.texture_dirty = false;
    }

    let texture = preview
        .texture
        .as_ref()
        .expect("a valid bitmap preview always uploads a texture")
        .clone();
    let image_size = texture.size_vec2();
    // A pick in the sidebar or on the canvas, which stops playback; and the
    // frame playback is on, which does not.
    let mut picked = SpritePick::Keep;
    let played = sprites.and_then(|definition| playback_selection(ui, preview, definition));
    let page = sprites.map(|_| split_bitmap_page(ui, preview));
    if let (Some(definition), Some((_, sidebar))) = (sprites, page) {
        draw_sequence_sidebar(ui, sidebar, preview, definition, &mut picked);
    }
    let canvas = sprites.map(|definition| SpriteCanvas {
        definition,
        image: preview.decoded_for.map_or(preview.image_index, |(image, _)| image),
    });
    let has_selection = preview.sprite_selection.is_some();
    let mut draw_section = |ui: &mut Ui, preview: &mut BitmapPreviewState| {
        let header_wrap_width =
            bitmap_header_wrap_width(ui, &data, preview, supports_image_selection, image_label);

        draw_model_preview_section_with_header_wrap(
            ui,
            crate::app::model_preview::SectionKind::Bitmap,
            "Bitmap Preview",
            None,
            header_wrap_width,
            |ui, part| match part {
                ModelPreviewSectionPart::Header => {
                    draw_bitmap_selection_controls(
                        ui,
                        &data,
                        preview,
                        supports_image_selection,
                        image_label,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        draw_bitmap_view_menu(ui, preview, canvas.is_some());
                        draw_bitmap_camera_menu(ui, preview, has_selection);
                        draw_bitmap_refresh_button(ui, preview);
                        draw_bitmap_header_separator(ui);
                        let previous_spacing = ui.spacing().item_spacing.x;
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let before = (
                            preview.show_red,
                            preview.show_green,
                            preview.show_blue,
                            preview.show_alpha,
                        );
                        // Every toggle is drawn before any click is applied.
                        let actions = BitmapChannel::TOOLBAR.map(|channel| {
                            draw_bitmap_channel_toggle(ui, *channel.flag(preview), channel.icon(), channel.tooltip())
                        });
                        ui.spacing_mut().item_spacing.x = previous_spacing;

                        for (channel, action) in BitmapChannel::TOOLBAR.into_iter().zip(actions) {
                            apply_bitmap_channel_action(preview, channel, action);
                        }
                        preview.texture_dirty |= before
                            != (
                                preview.show_red,
                                preview.show_green,
                                preview.show_blue,
                                preview.show_alpha,
                            );
                    });
                }
                ModelPreviewSectionPart::Body => {
                    draw_bitmap_canvas_and_footer(
                        ui,
                        CanvasImage { texture: &texture, image_size },
                        &data,
                        preview,
                        canvas.as_ref(),
                        &mut picked,
                    );
                }
            },
        );
    };
    match page {
        Some((main, _)) => crate::app::ui_kit::dock::in_rect(ui, main, "bitmap_preview_canvas_card", |ui| {
            draw_section(ui, preview)
        }),
        None => draw_section(ui, preview),
    }

    // The steppers only move `image_index` and `mip_index`: the caller sees
    // the payload no longer matches them and decodes the new one.
    let image_count = data.image_count;
    preview.decoded = Some(Ok(data));
    if let Some(definition) = sprites {
        match picked {
            SpritePick::Select(selection) => {
                preview.sprite_playback = None;
                apply_selection(preview, definition, Some(selection), image_count);
            }
            SpritePick::Clear => {
                preview.sprite_playback = None;
                apply_selection(preview, definition, None, image_count);
            }
            SpritePick::Keep => {
                if let Some(selection) = played {
                    apply_selection(preview, definition, Some(selection), image_count);
                }
            }
        }
    }
}

const REFRESH_BITMAP_LABEL: &str = "Refresh Bitmap";

/// Refresh Bitmap, as Model Preview's Refresh Model: it reads the tag from
/// disk again, after a reimport outside Baboon. Only a bitmap tag's own
/// preview offers it.
fn draw_bitmap_refresh_button(ui: &mut Ui, preview: &mut BitmapPreviewState) {
    let Some(enabled) = preview.refresh else {
        return;
    };
    let response = icon_text_button(ui, ButtonIcon::Refresh, REFRESH_BITMAP_LABEL, enabled)
        .on_hover_text("Load the bitmap again from its tag on disk, as after a reimport outside Baboon.")
        .on_disabled_hover_text(
            "Save or undo your edits first: refreshing reads the tag from disk and would drop them.",
        );
    if response.clicked() {
        preview.refresh_clicked = true;
    }
}

fn bitmap_header_wrap_width(
    ui: &Ui,
    data: &BitmapPreviewData,
    preview: &BitmapPreviewState,
    supports_image_selection: bool,
    image_label: &str,
) -> Option<f32> {
    if !supports_image_selection {
        return None;
    }

    let image_selector = data.image_count > 1;
    let mip_selector = data.mip_count > 1;
    if !image_selector && !mip_selector {
        return None;
    }

    let label_width = |label: &str| {
        ui.painter()
            .layout_no_wrap(
                label.to_owned(),
                TextStyle::Body.resolve(ui.style()),
                foundation_block_text(),
            )
            .size()
            .x
    };
    // Label + two 24 px steppers + 64 px index menu + the three 4 px gaps.
    let selector_width = |label: &str| label_width(label) + 124.0;
    let mut selection_width = 0.0;
    if image_selector {
        selection_width += selector_width(image_label);
    }
    if image_selector && mip_selector {
        selection_width += 33.0; // 16 px + divider + 16 px.
    }
    if mip_selector {
        selection_width += selector_width("Mipmap");
    }

    let menu_width = |label: &str| {
        let text = format!("     {label}      ");
        ui.painter()
            .layout_no_wrap(
                text,
                TextStyle::Button.resolve(ui.style()),
                foundation_block_text(),
            )
            .size()
            .x
            + ui.spacing().button_padding.x * 2.0
    };
    let zoom_label = format!("Zoom: {:.0}%", preview.zoom * 100.0);
    let refresh_width = if preview.refresh.is_some() {
        menu_width(REFRESH_BITMAP_LABEL) + ui.spacing().item_spacing.x
    } else {
        0.0
    };
    let action_width = menu_width("View")
        + menu_width(&zoom_label)
        + refresh_width
        + 4.0 * BUTTON_HEIGHT
        + 3.0 * 4.0
        + 1.0
        + 24.0;

    // Include the section's 8 px inset on both sides and retain an 8 px gap
    // between the selector and action groups at the point where they wrap.
    Some(selection_width + action_width + 24.0)
}

fn draw_bitmap_selection_controls(
    ui: &mut Ui,
    data: &BitmapPreviewData,
    preview: &mut BitmapPreviewState,
    supports_image_selection: bool,
    image_label: &str,
) {
    if !supports_image_selection {
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if data.image_count > 1 {
            let next = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    draw_bitmap_index_control(
                        ui,
                        image_label,
                        "bitmap_image_selector",
                        preview.image_index,
                        data.image_count,
                    )
                })
                .inner;
            if next != preview.image_index {
                preview.image_index = next;
                preview.mip_index = 0;
            }
        }
        if data.image_count > 1 && data.mip_count > 1 {
            ui.add_space(16.0);
            draw_bitmap_header_separator(ui);
            ui.add_space(16.0);
        }
        if data.mip_count > 1 {
            let next = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    draw_bitmap_index_control(
                        ui,
                        "Mipmap",
                        "bitmap_mipmap_selector",
                        preview.mip_index,
                        data.mip_count,
                    )
                })
                .inner;
            if next != preview.mip_index {
                preview.mip_index = next;
            }
        }
    });
}

fn draw_bitmap_header_separator(ui: &mut Ui) {
    let (separator_rect, _) = ui.allocate_exact_size(Vec2::new(1.0, BUTTON_HEIGHT), Sense::hover());
    ui.painter().vline(
        separator_rect.center().x,
        separator_rect.y_range(),
        Stroke::new(1.0_f32, foundation_group_edge()),
    );
}

fn draw_bitmap_index_control(
    ui: &mut Ui,
    label: &str,
    id_salt: &'static str,
    selected: usize,
    count: usize,
) -> usize {
    let mut next = selected.min(count.saturating_sub(1));
    ui.label(RichText::new(label).color(foundation_block_text()));
    if foundation_header_stepper_clicked(ui, ButtonIcon::Left, "Previous element", next > 0) {
        next -= 1;
    }
    let mut selected_text = egui::text::LayoutJob::default();
    let font_id = TextStyle::Button.resolve(ui.style());
    selected_text.append(
        &next.to_string(),
        0.0,
        egui::TextFormat {
            font_id: font_id.clone(),
            color: foundation_block_text(),
            ..Default::default()
        },
    );
    selected_text.append(
        &format!("/ {}", count.saturating_sub(1)),
        8.0,
        egui::TextFormat {
            font_id,
            color: foundation_block_text().gamma_multiply(0.5),
            ..Default::default()
        },
    );
    let current = next;
    let (_, wheeled) = combo_box_with_wheel_step(
        ui,
        crate::app::ui_kit::ValueComboBox::from_id_salt((id_salt, count))
            .selected_text(selected_text)
            .width(64.0),
        |ui| {
            let just_opened = combo_popup_just_opened(ui);
            for index in 0..count {
                let row = ui.selectable_value(&mut next, index, format!("{index}"));
                if just_opened && index == selected {
                    row.scroll_to_me(Some(egui::Align::Center));
                }
            }
        },
        |delta| combo_scroll_next_index(current, count, delta),
    );
    if let Some(index) = wheeled {
        next = index;
    }
    if foundation_header_stepper_clicked(ui, ButtonIcon::Right, "Next element", next + 1 < count) {
        next += 1;
    }
    next
}

fn draw_bitmap_view_menu(ui: &mut Ui, preview: &mut BitmapPreviewState, has_sprites: bool) {
    const VIEW_SETTINGS_WIDTH: f32 = 240.0;
    right_aligned_icon_text_dropdown_button(
        ui,
        ButtonIcon::View,
        "View",
        VIEW_SETTINGS_WIDTH,
        |ui| {
            ui.set_width(VIEW_SETTINGS_WIDTH);
            ui.scope(|ui| {
                // The flat-list treatment makes the selected background read
                // like other menu selections. Keep it local: its transparent
                // inactive fill would otherwise erase the checkbox boxes in
                // the Options section below.
                style_list_menu(ui);
                ui.label(
                    RichText::new("Background Color")
                        .strong()
                        .color(text_dark()),
                );
                for bg in BitmapPreviewBg::ALL {
                    ui.selectable_value(&mut preview.bg, bg, bg.label());
                }
            });
            context_menu_separator(ui);
            ui.label(RichText::new("Options").strong().color(text_dark()));
            ui.baboon_checkbox(&mut preview.show_checkerboard, "Show Checkerboard")
                .on_hover_text(
                    "Draw a fixed 4 px checker behind the bitmap to make transparency visible.",
                );
            ui.baboon_checkbox(&mut preview.show_border, "Show Bitmap Border")
                .on_hover_text("Draw a two-pixel contrasting outline outside the bitmap edge.");
            if has_sprites {
                context_menu_separator(ui);
                draw_sprite_view_options(ui, &mut preview.sprite_view);
            }
        },
    );
}

fn draw_bitmap_channel_toggle(
    ui: &mut Ui,
    enabled: bool,
    icon: ButtonIcon,
    tooltip: &str,
) -> BitmapChannelAction {
    let response = ui
        .scope(|ui| {
            if enabled {
                let (active_fill, active_border) = bitmap_channel_colors(icon);
                let widgets = &mut ui.visuals_mut().widgets;
                widgets.inactive.weak_bg_fill = active_fill;
                widgets.hovered.weak_bg_fill = active_fill;
                widgets.active.weak_bg_fill = active_fill;
                widgets.inactive.bg_stroke = Stroke::new(1.0_f32, active_border);
                widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
                widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
            }
            icon_button(ui, icon, tooltip, true, text_dark())
        })
        .inner;
    if response.clicked() {
        let modifiers = ui.input(|input| input.modifiers);
        if modifiers.alt {
            BitmapChannelAction::Solo
        } else if modifiers.shift {
            BitmapChannelAction::Exclude
        } else {
            BitmapChannelAction::Toggle
        }
    } else {
        BitmapChannelAction::None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BitmapChannelAction {
    None,
    Toggle,
    Solo,
    Exclude,
}

fn apply_bitmap_channel_action(
    preview: &mut BitmapPreviewState,
    channel: BitmapChannel,
    action: BitmapChannelAction,
) {
    if action == BitmapChannelAction::None {
        return;
    }
    match action {
        BitmapChannelAction::Solo => {
            preview.show_red = false;
            preview.show_green = false;
            preview.show_blue = false;
            preview.show_alpha = false;
        }
        BitmapChannelAction::Exclude => {
            preview.show_red = true;
            preview.show_green = true;
            preview.show_blue = true;
            preview.show_alpha = true;
        }
        BitmapChannelAction::None | BitmapChannelAction::Toggle => {}
    }
    let channel = channel.flag(preview);
    *channel = match action {
        BitmapChannelAction::Solo => true,
        BitmapChannelAction::Exclude => false,
        BitmapChannelAction::Toggle => !*channel,
        BitmapChannelAction::None => *channel,
    };
}

/// One colour channel the preview can show or hide.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BitmapChannel {
    Red,
    Green,
    Blue,
    Alpha,
}

impl BitmapChannel {
    /// The toolbar's order, left to right.
    const TOOLBAR: [Self; 4] = [Self::Alpha, Self::Blue, Self::Green, Self::Red];

    fn icon(self) -> ButtonIcon {
        match self {
            Self::Red => ButtonIcon::ChannelRed,
            Self::Green => ButtonIcon::ChannelGreen,
            Self::Blue => ButtonIcon::ChannelBlue,
            Self::Alpha => ButtonIcon::ChannelAlpha,
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            Self::Red => "Red channel\nAlt-click: show only this channel\nShift-click: hide only this channel",
            Self::Green => "Green channel\nAlt-click: show only this channel\nShift-click: hide only this channel",
            Self::Blue => "Blue channel\nAlt-click: show only this channel\nShift-click: hide only this channel",
            Self::Alpha => "Alpha channel\nAlt-click: show only this channel\nShift-click: hide only this channel",
        }
    }

    /// Whether the preview shows this channel.
    fn flag(self, preview: &mut BitmapPreviewState) -> &mut bool {
        match self {
            Self::Red => &mut preview.show_red,
            Self::Green => &mut preview.show_green,
            Self::Blue => &mut preview.show_blue,
            Self::Alpha => &mut preview.show_alpha,
        }
    }
}

fn draw_bitmap_camera_menu(ui: &mut Ui, preview: &mut BitmapPreviewState, has_selection: bool) {
    let label = format!("Zoom: {:.0}%", preview.zoom * 100.0);
    const ZOOM_SETTINGS_WIDTH: f32 = 240.0;
    right_aligned_icon_text_dropdown_button(
        ui,
        ButtonIcon::Find,
        &label,
        ZOOM_SETTINGS_WIDTH,
        |ui| {
            ui.set_width(ZOOM_SETTINGS_WIDTH);
            if ui.selectable_label(false, "Fit to View").clicked() {
                preview.zoom_initialized = false;
                preview.pan = Vec2::ZERO;
            }
            if has_selection
                && ui
                    .selectable_label(false, "Frame Selection")
                    .on_hover_text("Zoom to the selected sprite, or the selected sequence's sprites on this image.")
                    .clicked()
            {
                preview.frame_selection = true;
            }
            ui.separator();
            for pct in [25u32, 50, 100, 200, 400] {
                if ui
                    .selectable_label(
                        preview.zoom_initialized && (preview.zoom * 100.0).round() as u32 == pct,
                        format!("{pct}%"),
                    )
                    .clicked()
                {
                    preview.zoom = pct as f32 / 100.0;
                    preview.zoom_initialized = true;
                    preview.pan = Vec2::ZERO;
                }
            }
            ui.separator();
            if ui.button("Reset View").clicked() {
                preview.zoom = 1.0;
                preview.zoom_initialized = true;
                preview.pan = Vec2::ZERO;
            }
        },
    );
}

/// The image a bitmap canvas shows: its texture, the checkerboard drawn
/// under it, and its size in pixels.
#[derive(Clone, Copy)]
struct CanvasImage<'a> {
    texture: &'a egui::TextureHandle,
    image_size: Vec2,
}

fn draw_bitmap_canvas_and_footer(
    ui: &mut Ui,
    image: CanvasImage<'_>,
    data: &BitmapPreviewData,
    preview: &mut BitmapPreviewState,
    sprites: Option<&SpriteCanvas<'_>>,
    picked: &mut SpritePick,
) {
    const FOOTER_HEIGHT: f32 = 32.0;
    let CanvasImage { texture, image_size } = image;

    // Allocate the whole remaining area as a fixed canvas and handle pan/zoom
    // manually. Using a ScrollArea here causes the scroll wheel to both zoom
    // (our code) and pan the viewport (egui), which fight and "teleport".
    let available = ui.available_size();
    let canvas_size = Vec2::new(available.x, (available.y - FOOTER_HEIGHT).max(1.0));
    let (canvas_rect, canvas_resp) = ui.allocate_exact_size(canvas_size, Sense::click_and_drag());

    // Fit zoom = the scale at which the whole texture fits the canvas (never
    // upscaling past 1:1). It is the initial zoom, but manual zooming may go
    // down to 25% even when a small bitmap already fits at 1:1.
    let fit_zoom = if canvas_rect.width() > 1.0
        && canvas_rect.height() > 1.0
        && image_size.x > 0.0
        && image_size.y > 0.0
    {
        let fit_w = canvas_rect.width() / image_size.x;
        let fit_h = canvas_rect.height() / image_size.y;
        fit_w.min(fit_h).clamp(0.001, 1.0)
    } else {
        0.001
    };

    // On first load, set zoom to fit and center.
    if !preview.zoom_initialized && fit_zoom > 0.001 {
        preview.zoom = fit_zoom;
        preview.pan = Vec2::ZERO;
        preview.zoom_initialized = true;
    }

    // Scroll-to-zoom, anchored at the cursor (the image pixel under the
    // pointer stays fixed). All math is self-contained in this frame, so
    // there's no one-frame feedback lag.
    if let Some(scroll) = viewport_wheel_zoom(ui, &canvas_resp) {
        let old_zoom = preview.zoom;
        let factor = (scroll / 240.0).exp();
        let min_zoom = fit_zoom.min(0.25);
        let new_zoom = (old_zoom * factor).clamp(min_zoom, 32.0);
        if (new_zoom - old_zoom).abs() > f32::EPSILON {
            if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
                // Image top-left in screen space at the current zoom.
                let center = canvas_rect.center();
                let img_tl = center + preview.pan - image_size * old_zoom * 0.5;
                // Pixel coordinate under the cursor.
                let img_px = (ptr - img_tl) / old_zoom;
                // Solve for the pan that keeps img_px under the cursor.
                let new_img_tl = ptr - img_px * new_zoom;
                preview.pan = new_img_tl - center + image_size * new_zoom * 0.5;
            }
            preview.zoom = new_zoom;
        }
    }

    // Drag to pan.
    if canvas_resp.dragged() {
        preview.pan += canvas_resp.drag_delta();
    }

    // Asked from the Camera menu: zoom to the selection.
    if std::mem::take(&mut preview.frame_selection)
        && let Some(canvas) = sprites
        && let Some(selection) = preview.sprite_selection
        && let Some(rect) = selection_rect(canvas.definition, selection, canvas.image)
    {
        let (zoom, pan) = frame_rect(image_size, canvas_rect.size(), rect);
        preview.zoom = zoom;
        preview.pan = pan;
        preview.zoom_initialized = true;
    }

    // A playing sequence held still: its registration point stays at the
    // canvas centre, as the game draws a sprite about it.
    let pinned = preview.sprite_playback.is_some()
        && preview.sprite_view.pin_registration
        && sprites.is_some_and(|canvas| {
            selected_sprite(canvas.definition, preview.sprite_selection).is_some_and(|sprite| {
                preview.pan = pan_to(image_size, preview.zoom, sprite.registration_uv());
                true
            })
        });

    // Clamp the pan so the image always covers the canvas — you can't drag
    // into empty background past the image edge. When the image is smaller
    // than the canvas on an axis (e.g. at fit zoom), it stays centered there.
    // A pinned sequence may sit by the image's edge, so it is left be.
    let draw_size = image_size * preview.zoom;
    if !pinned {
        let half_extra_x = ((draw_size.x - canvas_rect.width()) * 0.5).max(0.0);
        let half_extra_y = ((draw_size.y - canvas_rect.height()) * 0.5).max(0.0);
        preview.pan.x = preview.pan.x.clamp(-half_extra_x, half_extra_x);
        preview.pan.y = preview.pan.y.clamp(-half_extra_y, half_extra_y);
    }

    // Draw the canvas, then the screen-space alpha checker, the image, and an
    // optional outline. The checker UVs are based on screen coordinates so
    // its 4 px tiles never zoom with the bitmap.
    let painter = ui.painter();
    painter.rect_filled(canvas_rect, 0.0, preview.bg.color());
    painter.rect_stroke(
        canvas_rect,
        0.0,
        Stroke::new(1.0_f32, grid_line()),
        egui::StrokeKind::Middle,
    );

    let img_tl = canvas_rect.center() + preview.pan - draw_size * 0.5;
    let img_rect = egui::Rect::from_min_size(img_tl, draw_size);
    let clipped_img_rect = img_rect.intersect(canvas_rect);
    if preview.show_checkerboard && clipped_img_rect.is_positive() {
        paint_alpha_checker_tiles(painter, clipped_img_rect, egui::Pos2::ZERO);
    }
    painter.with_clip_rect(canvas_rect).image(
        texture.id(),
        img_rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    if preview.show_border {
        let color = if preview.bg == BitmapPreviewBg::White {
            // fixed: an image border, against the backdrop the user picked
            Color32::from_black_alpha(153)
        } else {
            // fixed: an image border, against the backdrop the user picked
            Color32::from_white_alpha(153)
        };
        painter.with_clip_rect(canvas_rect).rect_stroke(
            img_rect.expand(1.0),
            0.0,
            Stroke::new(2.0_f32, color),
            egui::StrokeKind::Middle,
        );
    }

    // The sequences over the image, and the sprite under the pointer, which a
    // click selects.
    let hovered = sprites.and_then(|canvas| {
        let clipped = painter.with_clip_rect(canvas_rect);
        if preview.sprite_view.show_image_registration {
            paint_image_registration(&clipped, img_rect, canvas.definition, canvas.image, preview.bg);
        }
        paint_sprite_overlay(&clipped, img_rect, canvas, preview, canvas_resp.hover_pos())
    });
    if canvas_resp.clicked()
        && let Some((sequence, sprite)) = hovered
    {
        preview.scroll_to_selection = true;
        *picked = SpritePick::Select(SpriteSelection {
            block: SequenceBlock::Processed,
            sequence,
            frame: Some(sprite),
        });
    }

    // Under-cursor pixel coordinate + RGBA readout (samples the original
    // decoded pixels, independent of the channel-view toggles).
    if let Some(ptr) = canvas_resp.hover_pos() {
        let img_px = (ptr - img_tl) / preview.zoom;
        let (px, py) = (img_px.x.floor() as i64, img_px.y.floor() as i64);

        if px >= 0 && py >= 0 && (px as u32) < data.width && (py as u32) < data.height {
            let idx = (py as usize * data.width as usize + px as usize) * 4;
            if let Some(rgba) = data.rgba.get(idx..idx + 4) {
                let (r, g, b, a) = (rgba[0], rgba[1], rgba[2], rgba[3]);
                let mut text = format!("({px}, {py})  R{r} G{g} B{b} A{a}");
                if let Some((sequence, sprite)) = hovered {
                    let _ = write!(text, "  ·  sequence {sequence}, sprite {sprite}");
                }
                let font = egui::FontId::monospace(12.0);
                let galley = painter.layout_no_wrap(text.clone(), font.clone(), text_dark());
                let pad = 5.0;
                let swatch = 12.0;
                let box_w = pad + swatch + 6.0 + galley.size().x + pad;
                let box_h = galley.size().y.max(swatch) + pad * 2.0;
                let box_min =
                    egui::pos2(canvas_rect.left() + 6.0, canvas_rect.bottom() - box_h - 6.0);
                let box_rect = egui::Rect::from_min_size(box_min, egui::vec2(box_w, box_h));
                painter.rect_filled(box_rect, 3.0, Color32::from_black_alpha(190)); // fixed: a label box over the image
                let swatch_rect = egui::Rect::from_min_size(
                    box_min + egui::vec2(pad, (box_h - swatch) * 0.5),
                    egui::vec2(swatch, swatch),
                );
                painter.rect_filled(swatch_rect, 2.0, Color32::from_rgb(r, g, b));
                painter.rect_stroke(
                    swatch_rect,
                    2.0,
                    Stroke::new(1.0_f32, grid_line()),
                    egui::StrokeKind::Middle,
                );
                painter.text(
                    swatch_rect.right_center() + egui::vec2(6.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    text,
                    font,
                    text_dark(),
                );
            }
        }
    }

    let summary = sprites.zip(preview.sprite_selection).and_then(|(canvas, selection)| {
        let image = canvas.definition.images.get(canvas.image)?;
        selection_summary(
            canvas.definition,
            selection,
            u32::from(image.width),
            u32::from(image.height),
        )
    });
    draw_bitmap_stats_footer(ui, data, summary.as_deref());
}

fn draw_bitmap_stats_footer(ui: &mut Ui, data: &BitmapPreviewData, selection: Option<&str>) {
    const FOOTER_HEIGHT: f32 = 32.0;
    let (footer_rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(1.0), FOOTER_HEIGHT),
        Sense::hover(),
    );
    ui.painter()
        .rect_filled(footer_rect, 0.0, foundation_section_bar());
    ui.painter().hline(
        footer_rect.x_range(),
        footer_rect.top(),
        Stroke::new(1.0_f32, foundation_group_edge()),
    );
    ui.painter().text(
        footer_rect.left_center() + Vec2::new(8.0, 0.0),
        Align2::LEFT_CENTER,
        match selection {
            Some(selection) => format!(
                "{} × {}  ·  {}  ·  {}    {selection}",
                data.width, data.height, data.format_name, data.type_name
            ),
            None => format!(
                "{} × {}  ·  {}  ·  {}",
                data.width, data.height, data.format_name, data.type_name
            ),
        },
        FontId::proportional(10.0),
        foundation_block_text(),
    );
}

pub(in crate::app) fn build_bitmap_preview(
    tag: &TagFile,
    image_index: usize,
    mip_index: usize,
) -> anyhow::Result<BitmapPreviewData> {
    decode_bitmap_level(extract_bitmap_level(tag, image_index, mip_index)?)
}

/// One level of one image, as compressed bytes plus what decoding them needs.
/// Owns its bytes, so it can go to another thread; the tag cannot.
pub(in crate::app) struct BitmapLevel {
    format: blam_tags::bitmap::BitmapFormat,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
    palette: blam_tags::bitmap::P8Palette,
    image_count: usize,
    mip_count: usize,
    format_name: String,
    type_name: String,
}

/// Read one mip of one image out of a bitmap tag.
pub(in crate::app) fn extract_bitmap_level(
    tag: &TagFile,
    image_index: usize,
    mip_index: usize,
) -> anyhow::Result<BitmapLevel> {
    let bitmap = Bitmap::new(tag)?;
    if bitmap.is_empty() {
        anyhow::bail!("bitmap tag has no images");
    }
    let image_count = bitmap.len();
    let image_index = image_index.min(image_count - 1);
    let image = bitmap
        .image(image_index)
        .ok_or_else(|| anyhow::anyhow!("bitmap tag has no image {image_index}"))?;
    let format = image.format()?;
    let base_width = image.width();
    let base_height = image.height();

    if base_width == 0 || base_height == 0 {
        anyhow::bail!("bitmap image has empty dimensions");
    }
    let mip_count = (image.mipmap_levels() as usize).max(1);
    let mip = mip_index.min(mip_count - 1);

    // A cube map keeps each level's six faces together, level after level
    // (the engine's layout rule), so a level past the first is not where a
    // single chain would put it: take face 0 of that level from the engine.
    // A volume keeps every slice of a level before the next level, so its
    // levels past the first are not where a single chain would put them
    // either: take slice 0 of that level from the engine.
    if image.is_cube() || image.is_volume() {
        let level = mip as u32;
        let bytes = (if image.is_cube() {
            image.cube_face_level_bytes(level, 0)?
        } else {
            image.volume_level_bytes(level, 0)?
        })
        .to_vec();
        return Ok(BitmapLevel {
            format,
            width: blam_tags::bitmap::format::mip_extent(base_width, level),
            height: blam_tags::bitmap::format::mip_extent(base_height, level),
            bytes,
            palette: bitmap.p8_palette(),
            image_count,
            mip_count,
            format_name: image.format_name().unwrap_or_else(|| format!("{format:?}")),
            type_name: image.type_name().unwrap_or_else(|| "2D texture".to_owned()),
        });
    }
    // Any other image is one mip chain per layer, and its first layer's
    // chain starts at offset 0: walk it to this level, offset = the bytes of
    // the larger levels, dims halving each step (floored at 1).
    let mut offset = 0usize;
    let (mut width, mut height) = (base_width, base_height);
    for _ in 0..mip {
        offset += format.level_bytes(width, height) as usize;
        width = (width / 2).max(1);
        height = (height / 2).max(1);
    }
    let mip_len = format.level_bytes(width, height) as usize;

    let pixel_bytes = image.pixel_bytes()?;
    if pixel_bytes.len() < offset + mip_len {
        anyhow::bail!(
            "bitmap image mip {mip} needs {} bytes at offset {offset} but only {} were available",
            mip_len,
            pixel_bytes.len()
        );
    }
    Ok(BitmapLevel {
        format,
        width,
        height,
        bytes: pixel_bytes[offset..offset + mip_len].to_vec(),
        palette: bitmap.p8_palette(),
        image_count,
        mip_count,
        format_name: image.format_name().unwrap_or_else(|| format!("{format:?}")),
        type_name: image.type_name().unwrap_or_else(|| "2D texture".to_owned()),
    })
}

/// Expand a level to RGBA. Needs no tag, so it can run on a worker.
pub(in crate::app) fn decode_bitmap_level(level: BitmapLevel) -> anyhow::Result<BitmapPreviewData> {
    let rgba = decode_to_rgba8(
        level.format,
        level.width,
        level.height,
        &level.bytes,
        level.palette,
    )?;
    Ok(BitmapPreviewData {
        width: level.width,
        height: level.height,
        image_count: level.image_count,
        mip_count: level.mip_count,
        format_name: level.format_name,
        type_name: level.type_name,
        rgba,
    })
}

#[cfg(test)]
pub(in crate::app) fn filtered_bitmap_rgba(
    data: &BitmapPreviewData,
    preview: &BitmapPreviewState,
) -> Vec<u8> {
    let filter = ChannelFilter::new(preview);
    let mut out = data.rgba.clone();
    for pixel in out.as_chunks_mut::<4>().0.iter_mut() {
        *pixel = filter.apply(*pixel);
    }
    out
}

/// The preview image with its channel toggles applied, built in one pass
/// straight into egui's pixels: no filtered copy of the RGBA first.
fn filtered_bitmap_image(data: &BitmapPreviewData, preview: &BitmapPreviewState) -> egui::ColorImage {
    let filter = ChannelFilter::new(preview);
    let pixels = data
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| {
            let [r, g, b, a] = filter.apply(*pixel);
            egui::Color32::from_rgba_unmultiplied(r, g, b, a)
        })
        .collect();
    egui::ColorImage::new([data.width as usize, data.height as usize], pixels)
}

/// Which channels the preview shows, as [`filtered_bitmap_rgba`] applies them
/// to one pixel.
#[derive(Clone, Copy)]
struct ChannelFilter {
    red: bool,
    green: bool,
    blue: bool,
    alpha: bool,
    alpha_only: bool,
}

impl ChannelFilter {
    fn new(preview: &BitmapPreviewState) -> Self {
        Self {
            red: preview.show_red,
            green: preview.show_green,
            blue: preview.show_blue,
            alpha: preview.show_alpha,
            alpha_only: !preview.show_red && !preview.show_green && !preview.show_blue && preview.show_alpha,
        }
    }

    fn apply(self, [r, g, b, a]: [u8; 4]) -> [u8; 4] {
        if self.alpha_only {
            [a, a, a, 255]
        } else {
            [
                if self.red { r } else { 0 },
                if self.green { g } else { 0 },
                if self.blue { b } else { 0 },
                if self.alpha { a } else { 255 },
            ]
        }
    }
}

/// Nearest-neighbour downscale of an RGBA8 image to fit within `max` px.
pub(in crate::app) fn downscale_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    max: u32,
) -> (Vec<u8>, usize, usize) {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return (Vec::new(), 0, 0);
    }
    let scale = (max as f32 / w.max(h) as f32).min(1.0);
    let nw = ((w as f32 * scale).round() as usize).max(1);
    let nh = ((h as f32 * scale).round() as usize).max(1);
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        let sy = (y * h / nh).min(h - 1);
        for x in 0..nw {
            let sx = (x * w / nw).min(w - 1);
            let si = (sy * w + sx) * 4;
            let di = (y * nw + x) * 4;
            out[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
    (out, nw, nh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::TagFile;
    use crate::app::editor::bitmap::build_bitmap_preview;
    use eframe::egui;
    use std::path::PathBuf;

    /// An edit moves the document revision, and the selected image is read
    /// again rather than the decode from before the edit staying on screen.
    #[test]
    fn an_edited_bitmap_is_decoded_again() {
        let tag = TagFile::new(crate::app::loose_fixture::definition("halo3_mcc", "bitmap")).unwrap();
        let entry = TagEntry {
            key: "bitmap_redecode_test".to_owned(), display_path: "ui/test.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"), group_name: Some("bitmap".to_owned()),
            location: crate::core::source::TagEntryLocation::LooseFile(PathBuf::from("test.bitmap")),
        };
        let mut preview = BitmapPreviewState {
            decoded: Some(Ok(BitmapPreviewData {
                width: 1, height: 1, image_count: 1, mip_count: 1,
                format_name: "a8r8g8b8".to_owned(), type_name: "2D texture".to_owned(),
                rgba: vec![255; 4],
            })),
            decoded_for: Some((0, 0)),
            decoded_stamp: Some((1, 0)),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            draw_bitmap_preview(ui, &ctx, &tag, &entry, &mut preview, (1, 1));
        });
        assert_eq!(preview.decoded_stamp, Some((1, 1)));
        assert!(matches!(preview.decoded, Some(Err(_))), "the edited tag (now empty) was read again");
    }

    #[test]
    fn an_image_past_the_end_is_asked_for_as_the_last_one() {
        assert_eq!(clamp_image_index(3, 1), 0);
        assert_eq!(clamp_image_index(1, 3), 1);
        assert_eq!(clamp_image_index(5, 0), 0);
    }

    /// From an image that failed to decode, the steppers still move to the
    /// others, and a new image starts at its largest mip.
    #[test]
    fn a_failed_image_can_be_stepped_away_from() {
        let mut preview = BitmapPreviewState { image_index: 2, mip_index: 3, ..Default::default() };
        step_bitmap_selection(&mut preview, -1, 0, 3, 5);
        assert_eq!((preview.image_index, preview.mip_index), (1, 0));
        step_bitmap_selection(&mut preview, 1, 0, 3, 5);
        step_bitmap_selection(&mut preview, 1, 0, 3, 5);
        assert_eq!(preview.image_index, 2, "stops at the last image");
        step_bitmap_selection(&mut preview, 0, 1, 3, 5);
        assert_eq!(preview.mip_index, 1);
    }

    #[test]
    fn bitmap_header_extract_dispatches_the_engines_available_options() {
        use crate::app::browser::BrowserAction;
        for (game, option) in [
            (Some(GameId::HaloCe), Some("Bitmap Images…")),
            (Some(GameId::HaloCe), Some("Source Image…")),
            (Some(GameId::Halo2), Some("Bitmap Images…")),
            (Some(GameId::Halo2), Some("Source Image…")),
            (Some(GameId::Halo3), None),
            (Some(GameId::HaloReach), None),
            (None, None),
        ] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let entry = TagEntry {
                key: "bitmap_header_test".to_owned(), display_path: "ui/test.bitmap".to_owned(),
                group_tag: u32::from_be_bytes(*b"bitm"), group_name: Some("bitmap".to_owned()),
                location: TagEntryLocation::LooseFile(PathBuf::from("ui/test.bitmap")),
            };
            let mut actions = Vec::new();
            let mut frame = |events| crate::app::run_ui_test(&ctx,
                egui::RawInput { events, ..Default::default() }, |ui| {
                    if let Some(action) = draw_bitmap_extract_button(ui, &entry, game) {
                        actions.push(action);
                    }
                });
            let center = |output: &egui::FullOutput, label: &str| output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().trim() == label =>
                    Some(text.pos + text.galley.rect.center().to_vec2()),
                _ => None,
            }).expect(label);
            let output = frame(vec![]);
            let trigger = center(&output, "Extract");
            let click = |pos, pressed| vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
            }];
            frame(click(trigger, true));
            frame(click(trigger, false));
            if let Some(option) = option {
                let output = frame(vec![]);
                let pos = center(&output, option);
                frame(click(pos, true));
                frame(click(pos, false));
            }
            assert_eq!(actions.len(), 1, "{game:?}, {option:?}");
            match &actions[0] {
                BrowserAction::ExtractBitmap(key) => {
                    assert_ne!(option, Some("Source Image…"));
                    assert_eq!(key, &entry.key);
                }
                BrowserAction::ExtractBitmapSource(key) => {
                    assert_eq!(option, Some("Source Image…"));
                    assert_eq!(key, &entry.key);
                }
                _ => panic!("unexpected bitmap header action"),
            }
        }
    }

    #[test]
    fn soloing_a_channel_enables_it_and_disables_the_rest() {
        let mut preview = BitmapPreviewState::default();
        apply_bitmap_channel_action(
            &mut preview,
            BitmapChannel::Blue,
            BitmapChannelAction::Solo,
        );

        assert!(!preview.show_red);
        assert!(!preview.show_green);
        assert!(preview.show_blue);
        assert!(!preview.show_alpha);
    }

    #[test]
    fn excluding_a_channel_disables_it_and_enables_the_rest() {
        let mut preview = BitmapPreviewState {
            show_red: false,
            show_green: false,
            show_blue: false,
            show_alpha: false,
            ..Default::default()
        };
        apply_bitmap_channel_action(
            &mut preview,
            BitmapChannel::Green,
            BitmapChannelAction::Exclude,
        );

        assert!(preview.show_red);
        assert!(!preview.show_green);
        assert!(preview.show_blue);
        assert!(preview.show_alpha);
    }

    #[test]
    fn active_channel_fills_are_explicitly_forty_percent() {
        assert_eq!(
            bitmap_channel_colors(ButtonIcon::ChannelRed)
                .0
                .to_array(),
            [102, 0, 0, 102]
        );
        assert_eq!(
            bitmap_channel_colors(ButtonIcon::ChannelGreen)
                .0
                .to_array(),
            [0, 102, 0, 102]
        );
        assert_eq!(
            bitmap_channel_colors(ButtonIcon::ChannelBlue)
                .0
                .to_array(),
            [0, 0, 102, 102]
        );
    }

    // The bitmap preview shows a bump map as a normal map, not as noise.
    //
    // `tool.exe` bakes bump/zbump sources into tangent-space normals stored as
    // `dxn` (BC5) with signed channels on PC. Reading them unsigned rotates
    // every texel by half the range, and until the engine reconstructed Z the
    // blue channel was a flat 128 — so the panel drew colour noise on a dead
    // plane and *Extract Bitmap* wrote the same thing to TIFF.
    //
    // The decode itself is the engine's, and `blam-tags` covers it directly.
    // What this asserts is Baboon's half: that `build_bitmap_preview` resolves
    // the format through `BitmapImage::format` (which is what distinguishes the
    // two `dxn` encodings) rather than re-deriving it from the schema name, and
    // that the mip-chain walk hands the decoder the bytes it expects.
    //
    // Skips silently when no H3 editing kit is present.

    /// A tag whose whole point is that it is a bump map, in a folder every
    /// H3EK install ships.
    const BUMP_TAG: &str = "levels/dlc/bunkerworld/bitmaps/nature/grassdirt_bump.bitmap";

    /// An H3EK install, via `BLAM_TEST_H3EK` or the conventional Steam roots.
    fn h3ek_tags() -> Option<PathBuf> {
        let tags = crate::core::test_kits::h3ek_tags();
        tags.is_dir().then_some(tags)
    }

    #[test]
    fn h3_bump_bitmap_previews_as_a_normal_map() {
        let Some(tags) = h3ek_tags() else {
            eprintln!("skipping: no H3 editing kit (set BLAM_TEST_H3EK to its `tags` directory)");
            return;
        };
        let path = tags.join(BUMP_TAG);
        if !path.is_file() {
            eprintln!("skipping: {BUMP_TAG} not in this kit");
            return;
        }

        let tag = TagFile::read(&path).expect("read bump bitmap tag");
        let preview = build_bitmap_preview(&tag, 0, 0).expect("build preview");

        // The panel's format label keeps showing what the tag says, even
        // though the decoder was handed the signed reading of it.
        assert_eq!(preview.format_name, "dxn");

        // Stored X/Y must fit inside the unit circle — the precondition for
        // the third component to mean anything. A wrongly-signed decode puts
        // most texels well outside it.
        let mut inside = 0usize;
        for px in preview.rgba.as_chunks::<4>().0.iter() {
            let x = px[0] as f32 / 127.5 - 1.0;
            let y = px[1] as f32 / 127.5 - 1.0;
            // Slack absorbs the byte round-trip on an exactly-flat texel.
            if x * x + y * y <= 1.02 {
                inside += 1;
            }
        }
        let texels = preview.rgba.len() / 4;
        let ratio = inside as f32 / texels as f32;
        assert!(
            ratio > 0.95,
            "only {:.1}% of texels form a valid normal — the preview is decoding \
         `dxn` with the wrong signedness",
            ratio * 100.0,
        );

        // Z is derived per texel, so a constant blue plane means it was never
        // derived — the symptom that made extracted normal maps unusable.
        let blues: Vec<u8> = preview.rgba.as_chunks::<4>().0.iter().map(|px| px[2]).collect();
        assert!(
            blues.iter().any(|&b| b != blues[0]),
            "blue channel is a constant {} — Z was not reconstructed",
            blues[0],
        );
    }

    /// The bitmap editor decodes on a worker: the first frame shows the
    /// decode running rather than blocking on it, and what lands is exactly the
    /// preview built directly.
    #[test]
    fn the_bitmap_editor_decodes_off_the_ui_thread() {
        let Some(tags) = h3ek_tags() else {
            eprintln!("skipping: no H3 editing kit (set BLAM_TEST_H3EK to its `tags` directory)");
            return;
        };
        let path = tags.join(BUMP_TAG);
        if !path.is_file() {
            eprintln!("skipping: {BUMP_TAG} not in this kit");
            return;
        }
        let tag = TagFile::read(&path).expect("read bump bitmap tag");
        let entry = crate::core::source::TagEntry {
            key: "file:bump".to_owned(),
            display_path: BUMP_TAG.to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: None,
            location: crate::core::source::TagEntryLocation::LooseFile(path),
        };
        let mut preview = crate::app::BitmapPreviewState::default();
        let ctx = egui::Context::default();
        let frame = |preview: &mut crate::app::BitmapPreviewState| {
            let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    crate::app::editor::bitmap::draw_bitmap_preview(ui, &ctx, &tag, &entry, preview, (0, 0));
                });
            });
        };
        frame(&mut preview);
        assert!(
            preview.decoded.is_none() && preview.decoding.is_some(),
            "decoding, not blocking"
        );
        let started = std::time::Instant::now();
        while preview.decoded.is_none() {
            assert!(started.elapsed().as_secs() < 30, "the decode never landed");
            std::thread::sleep(std::time::Duration::from_millis(5));
            frame(&mut preview);
        }
        let direct = build_bitmap_preview(&tag, 0, 0).expect("build preview");
        let decoded = preview.decoded.as_ref().unwrap().as_ref().expect("decoded");
        assert_eq!(
            (decoded.width, decoded.height),
            (direct.width, direct.height)
        );
        assert!(
            decoded.rgba == direct.rgba,
            "the worker decoded different pixels"
        );
    }

    #[test]
    fn bitmap_channel_filter_supports_rgb_and_alpha_views() {
        let data = BitmapPreviewData {
            width: 1,
            height: 1,
            image_count: 1,
            mip_count: 1,
            format_name: "RGBA8".to_owned(),
            type_name: "Texture2D".to_owned(),
            rgba: vec![10, 20, 30, 40],
        };
        let mut preview = BitmapPreviewState::default();
        assert!(preview.show_checkerboard);
        assert!(preview.show_border);
        assert_eq!(filtered_bitmap_rgba(&data, &preview), [10, 20, 30, 255]);
        apply_bitmap_channel_action(&mut preview, BitmapChannel::Alpha, BitmapChannelAction::Toggle);
        assert_eq!(filtered_bitmap_rgba(&data, &preview), [10, 20, 30, 40]);
        preview.show_green = false;
        preview.show_alpha = false;
        assert_eq!(filtered_bitmap_rgba(&data, &preview), [10, 0, 30, 255]);

        preview.show_red = false;
        preview.show_blue = false;
        preview.show_alpha = true;
        assert_eq!(filtered_bitmap_rgba(&data, &preview), [40, 40, 40, 255]);
    }

    /// A data folder holding `files` (relative, `/`-separated).
    fn data_folder(files: &[&str]) -> std::path::PathBuf {
        let data = crate::core::test_kits::unique_temp_dir("bitmap_reimport");
        for file in files {
            let path = data.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        data
    }

    /// Each game imports one bitmap with its own verb. `tool bitmaps` on
    /// one image's path, as reimport used to run, imports nothing: it looks
    /// for a folder of that name.
    #[test]
    fn each_game_reimports_one_bitmap_with_its_own_verb() {
        let data = data_folder(&["objects/rock/bitmaps/rock.tif", "objects/glass/bitmaps/glass.png"]);
        let plan = |game, path: &str| bitmap_reimport_plan(game, &data, path).unwrap();
        let rock = "objects\\rock\\bitmaps\\rock";
        assert_eq!(plan(GameId::HaloCe, rock).command, "tool bitmap \"objects\\rock\\bitmaps\\rock\"");
        assert_eq!(plan(GameId::Halo2, rock).command, "tool bitmaps \"objects\\rock\\bitmaps\"");
        assert_eq!(plan(GameId::Halo3, rock).command, "tool bitmap_single \"objects\\rock\\bitmaps\\rock.tif\"");
        assert_eq!(plan(GameId::HaloReach, "objects\\glass\\bitmaps\\glass").command, "tool bitmap_single \"objects\\glass\\bitmaps\\glass.png\"");
        for game in [GameId::HaloCe, GameId::Halo2, GameId::Halo3, GameId::HaloReach] {
            assert_eq!(plan(game, rock).recover_to, None, "{game:?}: the source is there");
            assert_ne!(plan(game, rock).command, "tool bitmaps \"objects\\rock\\bitmaps\\rock\"");
        }
        std::fs::remove_dir_all(&data).ok();
    }

    /// A Halo CE or Halo 2 source image missing from the data folder is
    /// recovered from the tag into it first; a later game's tag keeps none.
    #[test]
    fn a_missing_source_is_recovered_only_where_the_tag_keeps_one() {
        let data = data_folder(&[]);
        let rock = "objects\\rock\\bitmaps\\rock";
        for game in [GameId::HaloCe, GameId::Halo2] {
            let plan = bitmap_reimport_plan(game, &data, rock).unwrap();
            assert_eq!(plan.recover_to, Some(data.join("objects").join("rock").join("bitmaps").join("rock.tif")), "{game:?}");
        }
        let error = bitmap_reimport_plan(GameId::Halo3, &data, rock).unwrap_err();
        assert!(error.contains("don't keep one"), "{error}");
        std::fs::remove_dir_all(&data).ok();
    }

    #[test]
    fn downscale_rgba_caps_dimensions_and_preserves_corners() {
        // 4×2 image, two colors per row; downscale to fit within 2px.
        let red = [255u8, 0, 0, 255];
        let blue = [0u8, 0, 255, 255];
        let mut rgba = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                rgba.extend_from_slice(if x < 2 { &red } else { &blue });
            }
        }
        let (out, w, h) = downscale_rgba(&rgba, 4, 2, 2);
        assert_eq!((w, h), (2, 1), "scaled to fit within 2px, aspect kept");
        assert_eq!(out.len(), w * h * 4);
        // left sample is red, right sample is blue.
        assert_eq!(&out[0..4], &red);
        assert_eq!(&out[4..8], &blue);
        // malformed input yields an empty image.
        assert_eq!(downscale_rgba(&[], 4, 2, 2).1, 0);
    }

    /// One frame of the image-index control over `count` images at `selected`,
    /// with the pointer at `pointer` and, when `wheel` is set, one notch down
    /// the list. Returns the index the control gives back, whether the notch
    /// was left in the input for the panel, and where it painted `0/ {count-1}`.
    fn index_control_frame(
        ctx: &egui::Context,
        pointer: Option<egui::Pos2>,
        wheel: bool,
        selected: usize,
        count: usize,
    ) -> (usize, bool, Option<egui::Rect>) {
        let mut events = Vec::new();
        if let Some(pointer) = pointer {
            events.push(egui::Event::PointerMoved(pointer));
        }
        if wheel {
            events.push(egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Line,
                delta: egui::Vec2::new(0.0, -1.0),
                modifiers: Default::default(),
            });
        }
        let (mut next, mut wheel_left) = (selected, false);
        let output = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(400.0, 200.0))),
                events,
                ..Default::default()
            },
            |ui| {
                crate::app::ui_kit::wheel::begin_wheel_gesture(ctx);
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        next = draw_bitmap_index_control(ui, "Image", "index_control_wheel", selected, count);
                    });
                    wheel_left = ui.input(|input| {
                        input.events.iter().any(|event| matches!(event, egui::Event::MouseWheel { .. }))
                    });
                });
                crate::app::ui_kit::wheel::end_wheel_gesture(ctx);
            },
        );
        let shown = format!("{selected}/ {}", count.saturating_sub(1));
        (next, wheel_left, crate::app::text_rect(&output, &shown))
    }

    /// A bitmap with one image leaves a wheel turned over its index control to
    /// the panel: the control used to claim and swallow the gesture before it
    /// knew it had nowhere to step (the audit's WP05a-S2-03). The same notch
    /// over a three-image control steps it, the disagreeing case.
    #[test]
    fn a_single_image_index_control_leaves_the_wheel_to_the_panel() {
        for (count, stepped, left) in [(1, 0, true), (3, 1, false)] {
            let ctx = egui::Context::default();
            let (_, _, shown) = index_control_frame(&ctx, None, false, 0, count);
            let pointer = shown.expect("the control paints its index").center();
            index_control_frame(&ctx, Some(pointer), false, 0, count);
            let (next, wheel_left, _) = index_control_frame(&ctx, Some(pointer), true, 0, count);
            assert_eq!(next, stepped, "{count} image(s): the notch stepped to the wrong index");
            assert_eq!(wheel_left, left, "{count} image(s): the notch went to the wrong owner");
        }
    }
}

//! Chimp document panes: the tile tree, texture previews and JSON views.
//! It owns drawing an open document; property and header editing live in `property_editor` and `header_ui`.

use super::*;

struct ChimpPaneBehavior<'a, 'c> {
    cx: &'a Ctx<'c>,
    /// The kit's view, its tile tree taken out while the tree draws.
    view: &'a mut ChimpView,
    kit_index: usize,
    /// A save is running for this kit, so another cannot start.
    writing: bool,
    close_requests: Vec<String>,
    focused: Option<String>,
    close_all: bool,
    close_all_but: Option<String>,
    extract_texture: Option<String>,
    extract_mesh: Option<(String, ChimpMeshFormat)>,
    export_level: Option<(String, ChimpLevelFormat)>,
}

impl ChimpPaneBehavior<'_, '_> {
    fn document(&self, package: &str) -> Option<&ChimpDocument> {
        self.cx.model.kits[self.kit_index].chimp.documents.get(package)
    }
}

impl egui_tiles::Behavior<String> for ChimpPaneBehavior<'_, '_> {
    fn pane_ui(
        &mut self,
        ui: &mut Ui,
        tile_id: egui_tiles::TileId,
        pane: &mut String,
    ) -> egui_tiles::UiResponse {
        if ui.input(|input| input.pointer.any_pressed()) && ui.rect_contains_pointer(ui.max_rect())
        {
            self.focused = Some(pane.clone());
        }
        draw_chimp_document_pane(
            ui,
            self.cx,
            self.view,
            self.kit_index,
            pane,
            &format!("chimp_tile_{}", tile_id.0),
            self.writing,
        );
        egui_tiles::UiResponse::None
    }

    fn tab_title_for_pane(&mut self, pane: &String) -> egui::WidgetText {
        let dirty = self.document(pane).is_some_and(|document| document.dirty);
        let label = pane.rsplit('/').next().unwrap_or(pane);
        RichText::new(if dirty {
            format!("• {label}")
        } else {
            label.to_owned()
        })
        .color(text_dark())
        .into()
    }

    fn is_tab_closable(
        &self,
        _tiles: &egui_tiles::Tiles<String>,
        _tile_id: egui_tiles::TileId,
    ) -> bool {
        true
    }

    fn on_tab_close(
        &mut self,
        tiles: &mut egui_tiles::Tiles<String>,
        tile_id: egui_tiles::TileId,
    ) -> bool {
        if let Some(egui_tiles::Tile::Pane(package)) = tiles.get(tile_id) {
            self.close_requests.push(package.clone());
        }
        false
    }

    fn on_tab_button(
        &mut self,
        tiles: &mut egui_tiles::Tiles<String>,
        tile_id: egui_tiles::TileId,
        button_response: egui::Response,
    ) -> egui::Response {
        let Some(egui_tiles::Tile::Pane(package)) = tiles.get(tile_id) else {
            return button_response;
        };
        let package = package.clone();
        if button_response.clicked() {
            self.focused = Some(package.clone());
        }
        // A middle-click closes the tab through egui_tiles, which asks
        // `on_tab_close` as the close button does; queuing it here as well
        // closed it twice.
        let has_texture = self
            .view
            .documents
            .get(&package)
            .is_some_and(|pane| !pane.texture_previews.is_empty());
        let has_mesh = self
            .document(&package)
            .is_some_and(|document| document.mesh_kind.is_some());
        context_menu(&button_response, |ui| {
            if ui.button("Close").clicked() {
                self.close_requests.push(package.clone());
                close_menu(ui);
            }
            if ui.button("Close all but this").clicked() {
                self.close_all_but = Some(package.clone());
                close_menu(ui);
            }
            if ui.button("Close all").clicked() {
                self.close_all = true;
                close_menu(ui);
            }
            if has_texture {
                ui.separator();
                chimp_texture_export_menu(ui, &package, &mut self.extract_texture);
            }
            if has_mesh {
                ui.separator();
                chimp_mesh_export_menu(ui, &package, &mut self.extract_mesh);
            }
            if chimp_looks_like_level(&package) {
                ui.separator();
                chimp_level_export_menu(ui, &package, &mut self.export_level);
            }
        });
        button_response
    }

    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..Default::default()
        }
    }

    fn tab_bar_color(&self, _visuals: &egui::Visuals) -> Color32 {
        row_type()
    }

    fn tab_bg_color(
        &self,
        _visuals: &egui::Visuals,
        tiles: &egui_tiles::Tiles<String>,
        tile_id: egui_tiles::TileId,
        state: &egui_tiles::TabState,
    ) -> Color32 {
        let base = if state.active {
            active_tab()
        } else {
            row_type()
        };
        let dirty = matches!(tiles.get(tile_id), Some(egui_tiles::Tile::Pane(package))
            if self.document(package).is_some_and(|document| document.dirty));
        if dirty {
            chimp_tint_toward(base, dirty_tab_tint(), 0.20)
        } else {
            base
        }
    }

    fn tab_text_color(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &egui_tiles::Tiles<String>,
        _tile_id: egui_tiles::TileId,
        _state: &egui_tiles::TabState,
    ) -> Color32 {
        text_dark()
    }
}

fn chimp_tint_toward(base: Color32, accent: Color32, amount: f32) -> Color32 {
    let mix =
        |base: u8, accent: u8| (base as f32 + (accent as f32 - base as f32) * amount).round() as u8;
    Color32::from_rgba_premultiplied(
        mix(base.r(), accent.r()),
        mix(base.g(), accent.g()),
        mix(base.b(), accent.b()),
        base.a(),
    )
}

/// Draw a kit's open packages as tiles. What the tiles ask for — focus,
/// closes, extractions — is sent as [`ChimpCommand`]s.
pub(super) fn draw_chimp_tiles(
    ui: &mut Ui,
    cx: &Ctx,
    view: &mut ChimpView,
    kit_index: usize,
    writing: bool,
) {
    let Some(mut tree) = view.document_tree.take() else {
        crate::app::shell::frame::pane_header::centered_empty_state(ui, "Select a package to inspect it.");
        return;
    };
    if tree.is_empty() {
        view.document_tree = Some(tree);
        crate::app::shell::frame::pane_header::centered_empty_state(ui, "Select a package to inspect it.");
        return;
    }

    let mut behavior = ChimpPaneBehavior {
        cx,
        view,
        kit_index,
        writing,
        close_requests: Vec::new(),
        focused: None,
        close_all: false,
        close_all_but: None,
        extract_texture: None,
        extract_mesh: None,
        export_level: None,
    };
    tree.ui(&mut behavior, ui);
    let ChimpPaneBehavior {
        view,
        close_requests,
        focused,
        close_all,
        close_all_but,
        extract_texture,
        extract_mesh,
        export_level,
        ..
    } = behavior;
    view.document_tree = Some(tree);

    let kit = cx.model.kits[kit_index].id;
    cx.send(ChimpCommand::SyncOpenPackages { kit });
    if let Some(package) = focused {
        cx.send(ChimpCommand::Focus { kit, package });
    }
    let close = if close_all {
        Some(ChimpClose::All)
    } else if let Some(keep) = close_all_but {
        Some(ChimpClose::AllBut(keep))
    } else {
        (!close_requests.is_empty()).then_some(ChimpClose::These(close_requests))
    };
    if let Some(which) = close {
        cx.send(ChimpCommand::Close { kit, which });
    }
    send_chimp_extractions(cx, kit, extract_texture, extract_mesh, export_level);
}

/// Go to another view or export of a package pane. With a text box holding
/// focus, its focus is given up now and the switch waits a frame, so the box
/// is drawn once more, sees the loss and commits what was typed.
fn switch_chimp_pane(ui: &Ui, pane: &mut ChimpDocumentUi, switch: ChimpPaneSwitch) {
    let unchanged = match switch {
        ChimpPaneSwitch::View(view) => view == pane.view,
        ChimpPaneSwitch::Export(index) => index == pane.selected_export,
    };
    if unchanged {
        return;
    }
    let focused = ui.ctx().memory(|memory| memory.focused());
    let Some(focused) = focused else {
        match switch {
            ChimpPaneSwitch::View(view) => pane.view = view,
            ChimpPaneSwitch::Export(index) => pane.selected_export = index,
        }
        return;
    };
    ui.ctx().memory_mut(|memory| memory.surrender_focus(focused));
    pane.pending_switch = Some(switch);
    ui.ctx().request_repaint();
}

/// Draw one open package's pane: its header line, its views, and whichever
/// view is chosen. Every frame it sends [`ChimpCommand::PaneDrawn`] with the
/// edit it made, if any.
fn draw_chimp_document_pane(
    ui: &mut Ui,
    cx: &Ctx,
    view: &mut ChimpView,
    kit_index: usize,
    package: &str,
    scope: &str,
    writing: bool,
) {
    let kit = &cx.model.kits[kit_index];
    let Some(document) = kit.chimp.documents.get(package) else {
        ui.label("This package is no longer loaded.");
        return;
    };
    let ChimpMount::Ready(world) = &kit.chimp.mount else {
        return;
    };
    let Some(pane) = view.documents.get_mut(package) else {
        return;
    };
    let package = package.to_owned();
    let extract = |what| {
        cx.send(ChimpCommand::Extract {
            kit: kit.id,
            package: package.clone(),
            what,
        })
    };
    ui.horizontal(|ui| {
        ui.heading(&document.package);
        ui.separator();
        if ui
            .add_enabled(
                document.dirty && !writing,
                egui::Button::new("Save Chimp changes…"),
            )
            .on_hover_text("Save every modified Chimp package in one operation")
            .clicked()
        {
            cx.send(ChimpCommand::OpenSaveDialog { kit: kit.id });
        }
        if ui.button("Extract package…").clicked() {
            extract(ChimpExtraction::Package);
        }
        if ui.button("Export JSON…").clicked() {
            extract(ChimpExtraction::Json);
        }
        if ui.button("Extract selected export…").clicked() {
            extract(ChimpExtraction::Export);
        }
    });

    let expert = cx.model.prefs.expert_mode;
    let mut scan_referrers = false;
    let container = chimp_document_container_label(document, world.containers());
    ui.label(
        RichText::new(format!(
            "{} exports • {} imports • {} bytes • {}",
            document.header.export_map.len(),
            document.header.import_map.len(),
            document.original.len(),
            container
        ))
        .color(subtle_dark()),
    );
    if document.orphaned {
        ui.label(
            RichText::new(
                "No mounted container provides this package any more. It can still be read and \
                 extracted, but not written back.",
            )
            .color(header_notice_text()),
        );
    }
    match pane.pending_switch.take() {
        Some(ChimpPaneSwitch::View(view)) => pane.view = view,
        Some(ChimpPaneSwitch::Export(index)) => pane.selected_export = index,
        None => {}
    }
    let mut view = pane.view;
    ui.horizontal(|ui| {
        let pane_view = &mut view;
        ui.selectable_value(pane_view, ChimpDocumentView::Document, "Document")
            .on_hover_text("Readable JSON representation of the complete decoded package");
        if !pane.texture_previews.is_empty() {
            ui.selectable_value(pane_view, ChimpDocumentView::Texture, "Texture")
                .on_hover_text("Decoded Texture2D image preview");
        }
        if document.mesh_kind.is_some() {
            ui.selectable_value(pane_view, ChimpDocumentView::Mesh, "Mesh")
                .on_hover_text("Decoded Unreal mesh in Baboon's 3D viewer");
        }
        ui.selectable_value(
            pane_view,
            ChimpDocumentView::Properties,
            "Properties",
        )
        .on_hover_text("Inspect exports and edit supported reflected scalar properties");
        ui.selectable_value(pane_view, ChimpDocumentView::Header, "Header")
            .on_hover_text("The package's name map, imports and exports, and what uses each");
        ui.selectable_value(pane_view, ChimpDocumentView::Metadata, "Metadata")
            .on_hover_text("Package dependencies and physical archive providers");
    });
    switch_chimp_pane(ui, pane, ChimpPaneSwitch::View(view));
    ui.separator();

    let edit = match pane.view {
        ChimpDocumentView::Document => {
            if pane.document_text_dirty {
                refresh_chimp_document_text(document, pane);
            }
            draw_chimp_json_document(
                ui,
                ("chimp_document_text", scope.to_owned(), package.clone()),
                "Decoded Unreal package document",
                "Copy JSON",
                &pane.document_text,
                &mut pane.document_lines,
            );
            None
        }
        ChimpDocumentView::Texture => {
            let settings = cx.model.prefs.bitmap_preview_view;
            let mut edited = settings;
            draw_chimp_texture_preview(ui, document, pane, &mut edited);
            if edited != settings {
                cx.edit_prefs(move |prefs| prefs.bitmap_preview_view = edited);
            }
            None
        }
        ChimpDocumentView::Mesh => {
            match pane.mesh_preview.as_ref() {
                Some(Ok(preview)) => model_preview::draw_standalone_mesh_preview(
                    ui,
                    preview,
                    &mut pane.mesh_preview_state,
                ),
                Some(Err(error)) => {
                    ui.colored_label(panel_error_text(), error);
                }
                None => {
                    ui.label(RichText::new("No mesh geometry found.").color(subtle_dark()));
                }
            }
            None
        }
        ChimpDocumentView::Properties => {
            // Scoped by the pane's own ui: tile ids restart in each kit's
            // tree, so two kits showing one package in the same slot would
            // otherwise share this panel.
            egui::Panel::left(ui.make_persistent_id((
                "chimp_exports",
                scope.to_owned(),
                package.clone(),
            )))
            .resizable(true)
            .default_size(220.0)
            .show(ui, |ui| {
                ui.label(RichText::new("Exports").strong());
                // Only the rows in view are laid out: a level package has
                // thousands of exports, and building every row each frame
                // was several milliseconds of it.
                let row_height = ui.spacing().interact_size.y;
                crate::app::ScrollArea::vertical().show_rows(
                    ui,
                    row_height,
                    document.exports.len(),
                    |ui, rows| {
                        for index in rows {
                            let export = &document.exports[index];
                            let supported = export.decoded.is_ok();
                            let label = format!(
                                "{}  {}",
                                if supported { "●" } else { "○" },
                                export.object
                            );
                            if ui
                                .selectable_label(pane.selected_export == index, label)
                                .on_hover_text(export.class.as_deref().unwrap_or("Unknown class"))
                                .clicked()
                                && index != pane.selected_export
                            {
                                switch_chimp_pane(ui, pane, ChimpPaneSwitch::Export(index));
                            }
                        }
                    },
                );
            });
            egui::CentralPanel::default()
                .show(ui, |ui| {
                    // The package's own resolver, for the user-defined structs it
                    // declares: the same one the save validates against.
                    let names = document.header.name_map.names();
                    let resolver = world.resolver(&document.header, document.decoded_bytes(), names);
                    let types = super::property_editor::ChimpTypes { usmap: world.usmap(), resolver: Some(&resolver) };
                    draw_chimp_export_editor(ui, document, pane, types)
                })
                .inner
        }
        ChimpDocumentView::Header => {
            draw_chimp_header_view(ui, document, pane, world, expert, &mut scan_referrers)
                .map(ChimpEdit::Header)
        }
        ChimpDocumentView::Metadata => {
            if pane.metadata_text_dirty {
                refresh_chimp_metadata_text(document, pane, world);
            }
            draw_chimp_json_document(
                ui,
                ("chimp_metadata_text", scope.to_owned(), package.clone()),
                "Decoded package metadata",
                "Copy metadata JSON",
                &pane.metadata_text,
                &mut pane.metadata_lines,
            );
            None
        }
    };
    // Every frame, so a frame without an edit closes the run of edits
    // coalescing into one undo step.
    cx.send(ChimpCommand::PaneDrawn {
        kit: kit.id,
        package: package.clone(),
        edit,
    });
    if scan_referrers {
        cx.send(ChimpCommand::ScanReferrers {
            kit: kit.id,
            package,
        });
    }
}

/// Where a document's package is served from, for its header line.
///
/// An orphaned document keeps the container index it had before a remount,
/// and that index now addresses a different list: it can name the wrong
/// container, or run past the end if the list shrank, which indexing with it
/// directly turned into a panic every frame the pane was drawn.
fn chimp_document_container_label(
    document: &ChimpDocument,
    containers: &[blam_tags::iostore::world::WorldContainer],
) -> String {
    if document.orphaned {
        return "(no container)".to_owned();
    }
    containers
        .get(document.provider.container)
        .map(|container| container.path.display().to_string())
        .unwrap_or_else(|| "(no container)".to_owned())
}

fn draw_chimp_texture_preview(
    ui: &mut Ui,
    document: &ChimpDocument,
    pane: &mut ChimpDocumentUi,
    view_settings: &mut BitmapPreviewViewSettings,
) {
    let label = |index: usize| {
        document
            .exports
            .get(index)
            .map_or_else(|| format!("Export {index}"), |export| export.object.clone())
    };
    let mut selected_export = pane.shown_texture_export().unwrap_or(0);
    if pane.texture_previews.len() > 1 {
        // Labels for the list are built only while it is open, not every frame.
        crate::app::ui_kit::ValueComboBox::from_id_salt(("chimp_texture_export", &document.package))
            .selected_text(label(selected_export))
            .show_ui(ui, |ui| {
                for preview in &pane.texture_previews {
                    ui.selectable_value(&mut selected_export, preview.export_index, label(preview.export_index));
                }
            });
    }
    // Only a pick made here is remembered; the Properties selection is left
    // where the user put it.
    if pane.shown_texture_export() != Some(selected_export) {
        pane.selected_texture_export = Some(selected_export);
    }
    let Some(preview) = pane
        .texture_previews
        .iter_mut()
        .find(|preview| preview.export_index == selected_export)
    else {
        ui.label("This package has no Texture2D export to preview.");
        return;
    };
    let texture_key = format!(
        "chimp_texture_{}_{}",
        document.package, preview.export_index
    );
    let ctx = ui.ctx().clone();

    // A replacement GPU can have a smaller texture limit. Choose the
    // layer's usable mip *before* decoding, so this very pass replaces the
    // old texture and never asks egui to upload the oversized level.
    if let Ok(surfaces) = &preview.surfaces {
        let max_side = ctx.input(|input| input.max_texture_side);
        let layer_index = preview.preview.image_index.min(surfaces.layers.len().saturating_sub(1));
        preview.preview.image_index = layer_index;
        let first = first_displayable_mip(surfaces, layer_index, max_side);
        if let Some(layer) = surfaces.layers.get(layer_index) {
            preview.preview.mip_index = preview.preview.mip_index.max(first).min(layer.mips.len().saturating_sub(1));
            if first > 0
                && let Some(base) = layer.mips.first()
            {
                ui.label(
                    RichText::new(format!(
                        "Mip 0 is {}x{}, larger than the display limit ({max_side} px). Showing mip {first} and smaller. Export keeps all mips.",
                        base.width, base.height,
                    ))
                    .color(subtle_dark()),
                );
            }
        }
    }

    // When the layer or mip stepper moves, the payload is no longer the one
    // selected; refill it from the surfaces already in hand rather than
    // re-reading the package. This mirrors `draw_bitmap_preview` for bitmap
    // tags.
    let wanted = (preview.preview.image_index, preview.preview.mip_index);
    if preview.preview.decoded.is_none() || preview.preview.decoded_for != Some(wanted) {
        preview.preview.decoded_for = Some(wanted);
        preview.preview.decoded = Some(match &preview.surfaces {
            Ok(surfaces) => chimp_texture_mip_data(
                surfaces,
                preview.preview.image_index,
                preview.preview.mip_index,
            ),
            Err(error) => Err(error.clone()),
        });
        preview.preview.texture_dirty = true;
    }

    preview.preview.apply_view_settings(*view_settings);
    draw_bitmap_preview_data(ui, &ctx, &texture_key, &mut preview.preview, true, "Layer", None);
    *view_settings = preview.preview.view_settings();
}

fn chimp_json_layout_job(text: &str, font_id: &egui::FontId) -> egui::text::LayoutJob {
    let palette = json_syntax_colors();
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let bytes = text.as_bytes();
    let mut offset = 0;
    let mut active_key = String::new();

    while offset < bytes.len() {
        let start = offset;
        let (end, color) = match bytes[offset] {
            b'"' => {
                offset += 1;
                while offset < bytes.len() {
                    match bytes[offset] {
                        b'\\' => offset = (offset + 2).min(bytes.len()),
                        b'"' => {
                            offset += 1;
                            break;
                        }
                        _ => offset += 1,
                    }
                }
                let mut after = offset;
                while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                    after += 1;
                }
                if after < bytes.len() && bytes[after] == b':' {
                    if offset >= start + 2 {
                        text[start + 1..offset - 1].clone_into(&mut active_key);
                    }
                    (offset, palette.key)
                } else {
                    let path_value = active_key.to_ascii_lowercase().contains("path")
                        || active_key.to_ascii_lowercase().contains("package");
                    (
                        offset,
                        if path_value {
                            palette.path
                        } else {
                            palette.string
                        },
                    )
                }
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                offset += 1;
                (offset, palette.punctuation)
            }
            b'-' | b'0'..=b'9' => {
                offset += 1;
                while offset < bytes.len()
                    && matches!(
                        bytes[offset],
                        b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
                    )
                {
                    offset += 1;
                }
                (offset, palette.number)
            }
            _ if text[start..].starts_with("true") => {
                offset += 4;
                (offset, palette.literal)
            }
            _ if text[start..].starts_with("false") => {
                offset += 5;
                (offset, palette.literal)
            }
            _ if text[start..].starts_with("null") => {
                offset += 4;
                (offset, palette.literal)
            }
            byte if byte.is_ascii_whitespace() => {
                offset += 1;
                while offset < bytes.len() && bytes[offset].is_ascii_whitespace() {
                    offset += 1;
                }
                (offset, palette.plain)
            }
            _ => {
                offset += text[start..].chars().next().map_or(1, char::len_utf8);
                (offset, palette.plain)
            }
        };
        job.append(
            &text[start..end],
            0.0,
            egui::TextFormat {
                font_id: font_id.clone(),
                color,
                ..Default::default()
            },
        );
    }
    job
}

/// A JSON pane's text, highlighted and split into one layout job per line.
///
/// Built the first time the pane is drawn and again only when the theme or
/// font changes; replacing the text resets it. The pane draws just the lines
/// in view from it. It used to hand egui the whole document as one label every
/// frame, which for a 100,000-line package was 18 ms a frame in a release
/// build, spent hashing, copying and laying out text nobody could see.
#[derive(Default)]
pub(super) struct ChimpJsonLines {
    /// The theme generation and font the lines were laid out for.
    key: Option<(u64, egui::FontId)>,
    /// Shared, so a visible row hands egui its line without copying the
    /// text and sections every frame.
    lines: Vec<std::sync::Arc<egui::text::LayoutJob>>,
}

impl ChimpJsonLines {
    pub(super) fn lines(&mut self, text: &str, font_id: &egui::FontId) -> &[std::sync::Arc<egui::text::LayoutJob>] {
        let key = (crate::app::ui_kit::themes::generation(), font_id.clone());
        if self.key.as_ref() != Some(&key) {
            self.lines = split_layout_job_lines(&chimp_json_layout_job(text, &font_id.clone()))
                .into_iter()
                .map(std::sync::Arc::new)
                .collect();
            self.key = Some(key);
        }
        &self.lines
    }
}

/// Split a single-block layout job at its newlines, keeping every section's
/// format. The highlighter works over the whole text because a key's colour
/// carries onto the values on the lines after it; splitting after it keeps
/// that. Counts lines as `str::lines` does, with at least one.
fn split_layout_job_lines(job: &egui::text::LayoutJob) -> Vec<egui::text::LayoutJob> {
    let new_line = || {
        let mut line = egui::text::LayoutJob::default();
        line.wrap.max_width = f32::INFINITY;
        line
    };
    let mut lines = Vec::new();
    let mut current = new_line();
    for section in &job.sections {
        let mut text = &job.text[section.byte_range.start.0..section.byte_range.end.0];
        loop {
            let (piece, rest) = match text.find('\n') {
                Some(end) => (&text[..end], Some(&text[end + 1..])),
                None => (text, None),
            };
            if !piece.is_empty() {
                current.append(piece, 0.0, section.format.clone());
            }
            let Some(rest) = rest else {
                break;
            };
            lines.push(std::mem::replace(&mut current, new_line()));
            text = rest;
        }
    }
    if !current.text.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

fn draw_chimp_json_document(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    copy_label: &str,
    text: &str,
    lines: &mut ChimpJsonLines,
) {
    let font_id = TextStyle::Monospace.resolve(ui.style());
    let lines = lines.lines(text, &font_id);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong().color(subtle_dark()));
        if ui.small_button(copy_label).clicked() {
            ui.copy_text(text.to_owned());
        }
        ui.label(
            RichText::new(format!("{} lines", lines.len()))
                .small()
                .color(subtle_dark()),
        );
    });
    let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font_id));
    let digits = lines.len().to_string().len();
    let gutter_width =
        ui.fonts_mut(|fonts| fonts.glyph_width(&font_id, '0')) * digits as f32 + 14.0;
    let gutter_fill = ui.visuals().faint_bg_color;
    let number_color = ui.visuals().weak_text_color();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        crate::app::ScrollArea::both()
            .id_salt(id)
            .auto_shrink([false, false])
            .show_rows(ui, row_height, lines.len(), |ui, rows| {
                for index in rows {
                    ui.horizontal(|ui| {
                        let (gutter, _) = ui.allocate_exact_size(
                            egui::vec2(gutter_width, row_height),
                            Sense::hover(),
                        );
                        ui.painter().rect_filled(gutter, 0.0, gutter_fill);
                        ui.painter().text(
                            gutter.right_center() - egui::vec2(8.0, 0.0),
                            egui::Align2::RIGHT_CENTER,
                            index + 1,
                            font_id.clone(),
                            number_color,
                        );
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(std::sync::Arc::clone(&lines[index]))
                                .selectable(true)
                                .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    });
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::iostore::world::CE_TOC_VERSION;
    use std::fmt::Write as _;
    use std::io::Cursor;

    #[test]
    fn a_smaller_device_uses_the_stored_chimp_mip_on_its_first_pass() {
        use blam_tags::bitmap::unreal::UePixelFormat;
        use blam_tags::iostore::asset::texture2d::{TextureLayerSurfaces, TextureSurface};

        let install = SyntheticInstall::new();
        let document = install.document(THING);
        let mut pane = install.pane(&document);
        let mip = |width, height, color: [u8; 4]| TextureSurface {
            width, height, pixel_format: UePixelFormat::R8G8B8A8,
            data: Ok(color.repeat((width * height) as usize)), missing_tiles: Vec::new(), tile_size: 0,
        };
        let original = Texture2dSurfaces {
            width: 4096, height: 2, width_in_blocks: 1, height_in_blocks: 1, is_virtual: false,
            layers: vec![TextureLayerSurfaces {
                pixel_format: UePixelFormat::R8G8B8A8,
                mips: vec![mip(4096, 2, [255, 0, 0, 255]), mip(2048, 1, [0, 0, 255, 255])],
            }],
        };
        pane.texture_previews = vec![ChimpTexturePreview { export_index: 0, preview: Default::default(), surfaces: Ok(original.clone()) }];
        let mut settings = BitmapPreviewViewSettings::default();
        let ctx = egui::Context::default();
        ctx.tex_manager().write().set_retain_images(true);
        let mut id = None;
        for (limit, expected_mip, size, color) in [
            (4096, 0, [4096, 2], egui::Color32::RED),
            (2048, 1, [2048, 1], egui::Color32::BLUE),
        ] {
            let input = egui::RawInput { max_texture_side: Some(limit), ..Default::default() };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| draw_chimp_texture_preview(ui, &document, &mut pane, &mut settings));
            let view = &pane.texture_previews[0];
            assert_eq!(view.surfaces.as_ref().unwrap(), &original);
            assert_eq!(view.preview.mip_index, expected_mip);
            assert_eq!(view.preview.decoded_for, Some((0, expected_mip)));
            let texture = view.preview.texture.as_ref().expect("an image is shown on this pass");
            assert_eq!(texture.id(), *id.get_or_insert(texture.id()));
            assert_eq!(texture.resolution(), size);
            let manager = ctx.tex_manager();
            let manager = manager.read();
            let egui::ImageData::Color(image) = manager.retained_image(texture.id()).unwrap();
            assert!(image.pixels().iter().all(|pixel| *pixel == color));
        }
    }

    /// Draw `package`'s pane and apply what it sent, as a frame does.
    fn draw_pane<'a>(app: &'a mut Baboon, package: &'a str) -> impl FnMut(&mut egui::Ui) + 'a {
        move |ui| {
            let ctx = ui.ctx().clone();
            let kit = app.model.kits[0].id;
            let writing = app.chimp.chimp_writes.contains_key(&kit);
            egui::CentralPanel::default().show(ui, |ui| {
                draw_chimp_document_pane(
                    ui,
                    &cx!(app, &ctx),
                    &mut app.views[kit].chimp,
                    0,
                    package,
                    "test",
                    writing,
                );
            });
            app.apply_commands(&ctx);
        }
    }

    /// Draw the kit's tiles and apply what they sent, as a frame does.
    fn draw_tiles(app: &mut Baboon) -> impl FnMut(&mut egui::Ui) + '_ {
        move |ui| {
            let ctx = ui.ctx().clone();
            let kit = app.model.kits[0].id;
            let writing = app.chimp.chimp_writes.contains_key(&kit);
            egui::CentralPanel::default().show(ui, |ui| {
                draw_chimp_tiles(ui, &cx!(app, &ctx), &mut app.views[kit].chimp, 0, writing);
            });
            app.apply_commands(&ctx);
        }
    }

    /// A clean package's pane: what it is, where it lives, its views, and a
    /// save button that does nothing until something changes.
    #[test]
    fn a_clean_pane_describes_the_package_and_offers_its_views() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let bytes = app.model.kits[0].chimp.documents[THING].original.len();
        let mut frames = Frames::new();
        frames.frame(Vec::new(), &mut draw_pane(&mut app, THING));
        let utoc = install.root.join("Paks").join("pakchunk0-Windows.utoc");
        for text in [
            THING.to_owned(),
            format!("1 exports • 2 imports • {bytes} bytes • {}", utoc.display()),
            "Document".to_owned(),
            "Properties".to_owned(),
            "Header".to_owned(),
            "Metadata".to_owned(),
            "Decoded Unreal package document".to_owned(),
            "Copy JSON".to_owned(),
        ] {
            assert!(frames.shows(&text), "{text}");
        }
        assert!(!frames.shows("Texture") && !frames.shows("Mesh"));
        frames.click("Save Chimp changes…", &mut draw_pane(&mut app, THING));
        assert!(!app.has_chimp_save_dialog(), "disabled while clean");
        assert_eq!(app.model.kits[0].chimp.documents[THING].edits, 0);
    }

    /// An edit made in the pane marks the document modified, counts it,
    /// stales the derived views, and schedules a checkpoint a second out —
    /// pushed back by the next edit.
    #[test]
    fn an_edit_in_the_pane_marks_counts_and_schedules_a_checkpoint() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let mut frames = Frames::new();
        frames.click_exact("Properties", 0, &mut draw_pane(&mut app, THING));
        assert_eq!(
            app.chimp_pane(0, THING).view,
            ChimpDocumentView::Properties
        );
        assert!(frames.shows("●  Thing"));
        assert!(!app.model.kits[0].chimp.documents[THING].dirty);

        // The editor sits in a panel nested inside the pane's own.
        frames.value_x = VALUE_X - 8.0;
        let before = frames.time();
        frames.enter_value_of("Count", "42", &mut draw_pane(&mut app, THING));
        let document = &app.model.kits[0].chimp.documents[THING];
        assert!(matches!(first_value(document, "Count"), PropValue::Int(42)));
        assert!(document.dirty);
        assert_eq!(document.edits, 1);
        let pane = app.chimp_pane(0, THING);
        assert!(pane.document_text_dirty && pane.metadata_text_dirty);
        assert!(pane.header_usage.is_none());
        let first = document.checkpoint_due.expect("a checkpoint is scheduled");
        assert!(
            first > before + CHIMP_CHECKPOINT_DELAY && first <= frames.time() + CHIMP_CHECKPOINT_DELAY,
            "{first} is a second after the edit"
        );

        frames.enter_value_of("Count", "43", &mut draw_pane(&mut app, THING));
        let document = &app.model.kits[0].chimp.documents[THING];
        assert_eq!(document.edits, 2);
        assert!(document.checkpoint_due.unwrap() > first, "pushed back");

        frames.click("Save Chimp changes…", &mut draw_pane(&mut app, THING));
        assert!(app.has_chimp_save_dialog());
    }

    /// A name typed into a property and left by switching to another view
    /// is committed. The view switched on that click, so the box was never
    /// drawn again to see itself lose focus, and the name was dropped.
    #[test]
    fn a_name_typed_then_left_by_switching_view_is_kept() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let mut frames = Frames::new();
        frames.click_exact("Properties", 0, &mut draw_pane(&mut app, THING));
        frames.click_exact("Rocket", 0, &mut draw_pane(&mut app, THING));
        frames.replace_text("Comet", &mut draw_pane(&mut app, THING));
        frames.click_exact("Header", 0, &mut draw_pane(&mut app, THING));
        frames.frame(Vec::new(), &mut draw_pane(&mut app, THING));
        assert_eq!(app.chimp_pane(0, THING).view, ChimpDocumentView::Header);
        let document = &app.model.kits[0].chimp.documents[THING];
        assert!(
            matches!(first_value(document, "Tag"), PropValue::Name(name) if name.as_str() == "Comet"),
            "the typed name was kept"
        );
    }

    /// The Header view through the pane: a rename counts as an edit, and the
    /// referrer button starts the sweep on a worker.
    #[test]
    fn the_header_view_edits_and_scans_through_the_pane() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let mut frames = Frames::new();
        frames.click_exact("Header", 0, &mut draw_pane(&mut app, THING));
        assert_eq!(
            app.chimp_pane(0, THING).view,
            ChimpDocumentView::Header
        );
        frames.click_exact("Rocket", 0, &mut draw_pane(&mut app, THING));
        frames.replace_text("Comet", &mut draw_pane(&mut app, THING));
        frames.key(
            egui::Key::Enter,
            egui::Modifiers::NONE,
            &mut draw_pane(&mut app, THING),
        );
        let document = &app.model.kits[0].chimp.documents[THING];
        assert_eq!(document.header.name_map.names()[2], "Comet");
        assert!(document.dirty);
        assert_eq!(document.edits, 1);

        frames.click("Referenced by", &mut draw_pane(&mut app, THING));
        frames.click(
            "Find packages that import this",
            &mut draw_pane(&mut app, THING),
        );
        assert!(matches!(
            app.chimp_pane(0, THING).referrers,
            ChimpReferrerState::Scanning
        ));
        apply_until(&mut app, |app| {
            matches!(
                app.chimp_pane(0, THING).referrers,
                ChimpReferrerState::Done(_)
            )
        });
        frames.frame(Vec::new(), &mut draw_pane(&mut app, THING));
        assert!(frames.shows("No hard import, of 1 packages read"));
    }

    /// The Metadata view renders the header dump; an orphaned document says
    /// it cannot be written back; an unloaded package says so.
    #[test]
    fn the_metadata_view_and_the_orphaned_and_unloaded_states() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let mut frames = Frames::new();
        frames.click_exact("Metadata", 0, &mut draw_pane(&mut app, THING));
        assert_eq!(
            app.chimp_pane(0, THING).view,
            ChimpDocumentView::Metadata
        );
        assert!(frames.shows("Decoded package metadata"));
        assert!(frames.shows("Copy metadata JSON"));

        app.model.kits[0]
            .chimp
            .documents
            .get_mut(THING)
            .unwrap()
            .orphaned = true;
        frames.frame(Vec::new(), &mut draw_pane(&mut app, THING));
        assert!(frames.shows("No mounted container provides this package any more."));
        assert!(frames.shows("1 exports • 2 imports •"));
        assert!(
            frames
                .labels
                .iter()
                .any(|(label, _)| label.ends_with("• (no container)"))
        );

        frames.frame(Vec::new(), &mut draw_pane(&mut app, "/Game/Test/Missing"));
        assert!(frames.shows("This package is no longer loaded."));
    }

    /// The tab strip marks a modified package, and its menu closes what it
    /// can: a modified package stays and the status says why.
    #[test]
    fn the_tab_menu_closes_clean_packages_and_keeps_modified_ones() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING, OTHER]);
        app.model.kits[0].chimp.documents.get_mut(THING).unwrap().dirty = true;
        let mut frames = Frames::new();
        frames.frame(Vec::new(), &mut draw_tiles(&mut app));
        assert!(frames.shows("• Thing"));
        assert!(frames.shows("Other"));

        frames.right_click_exact("• Thing", &mut draw_tiles(&mut app));
        frames.click_exact("Close", 0, &mut draw_tiles(&mut app));
        assert!(app.model.kits[0].chimp.documents.contains_key(THING));
        assert_eq!(
            app.model.status,
            "Save or discard modified Chimp packages before closing them."
        );

        frames.right_click_exact("• Thing", &mut draw_tiles(&mut app));
        frames.click("Close all but this", &mut draw_tiles(&mut app));
        assert!(!app.model.kits[0].chimp.documents.contains_key(OTHER));
        assert_eq!(app.model.kits[0].chimp.open_packages, [THING]);

        app.model.kits[0].chimp.documents.get_mut(THING).unwrap().dirty = false;
        frames.right_click_exact("Thing", &mut draw_tiles(&mut app));
        frames.click_exact("Close all", 0, &mut draw_tiles(&mut app));
        assert!(app.model.kits[0].chimp.documents.is_empty());
        assert!(app.model.kits[0].chimp.open_packages.is_empty());
        frames.frame(Vec::new(), &mut draw_tiles(&mut app));
        assert!(frames.shows("Select a package to inspect it."));
    }

    /// Frame time of the JSON pane on a 100,000-line document. Run with
    /// `--release --ignored --nocapture`. The single-label pane took 18 ms a
    /// frame; the row-virtualized one takes about 60 µs.
    #[test]
    #[ignore]
    fn bench_json_viewer_frame() {
        let mut text = String::from("{\n");
        let mut lines = ChimpJsonLines::default();
        for i in 0..100_000 {
            let _ = writeln!(text, "  \"Key{i}\": \"/Game/Some/Path/Asset_{i}\",");
        }
        text.push('}');
        eprintln!("text {} bytes", text.len());
        let ctx = egui::Context::default();
        let mut frame = |ctx: &egui::Context| {
            let started = std::time::Instant::now();
            let _ = crate::app::run_ui_test(
                ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1600.0, 1000.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_chimp_json_document(ui, "bench", "t", "c", &text, &mut lines);
                    });
                },
            );
            started.elapsed()
        };
        for i in 0..6 {
            eprintln!("frame {i}: {:?}", frame(&ctx));
        }
    }

    /// An orphaned document's stored container index addresses a list that a
    /// remount may have shrunk: the header line indexed with it directly, a
    /// panic on every frame the pane was drawn.
    #[test]
    fn an_orphaned_documents_header_names_no_container() {
        let container = |index: usize| blam_tags::iostore::world::WorldContainer {
            index,
            path: PathBuf::from(format!("pakchunk{index}.utoc")),
            read_order: index as u32,
            recovered_directory_index: false,
            package_count: 1,
        };
        let mut document = rename_fixture();
        document.provider.container = 3;
        document.orphaned = true;
        assert_eq!(
            chimp_document_container_label(&document, &[container(0)]),
            "(no container)"
        );
        document.provider.container = 0;
        assert_eq!(
            chimp_document_container_label(&document, &[container(0)]),
            "(no container)",
            "an orphan's old index names some other container now"
        );
        document.orphaned = false;
        assert_eq!(
            chimp_document_container_label(&document, &[container(0)]),
            "pakchunk0.utoc"
        );
    }

    #[test]
    fn json_documents_have_line_numbers_and_semantic_colours() {
        let text = "{\n  \"Name\": \"Probe\",\n  \"ObjectPath\": \"/Game/Probe.0\",\n  \"Count\": 3,\n  \"Enabled\": true,\n  \"Missing\": null\n}";
        let job = chimp_json_layout_job(text, &egui::FontId::monospace(12.0));
        let lines = split_layout_job_lines(&job);
        assert_eq!(lines.len(), 7);
        for (line, expected) in lines.iter().zip(text.lines()) {
            assert_eq!(line.text, expected);
        }
        // Split, every piece keeps the colour it had in the whole document.
        let pieces = |jobs: &[&egui::text::LayoutJob]| {
            jobs.iter()
                .flat_map(|job| {
                    job.sections.iter().flat_map(|section| {
                        job.text[section.byte_range.start.0..section.byte_range.end.0]
                            .split('\n')
                            .filter(|piece| !piece.is_empty())
                            .map(|piece| (piece.to_owned(), section.format.color))
                            .collect::<Vec<_>>()
                    })
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(pieces(&lines.iter().collect::<Vec<_>>()), pieces(&[&job]));
        assert_eq!(job.text, text);
        let mut colors = Vec::new();
        for section in &job.sections {
            if !colors.contains(&section.format.color) {
                colors.push(section.format.color);
            }
        }
        assert!(
            colors.len() >= 7,
            "keys, strings, paths, numbers, literals, punctuation, and whitespace need distinct colours"
        );
    }

    #[test]
    #[ignore = "requires a Campaign Evolved install; set BLAM_TEST_CE_PAKS"]
    fn real_package_rebuilds_into_a_readable_overlay() {
        let root = std::env::var_os("BLAM_TEST_CE_PAKS").expect("set BLAM_TEST_CE_PAKS");
        let world = World::open(root, Usmap::meteorite().unwrap()).unwrap();
        let mut browser = ChimpView::default();
        browser.refresh_filter(&world);
        assert_eq!(browser.filtered_packages.len(), world.packages().len());
        assert_eq!(browser.filtered_files.len(), world.pak_files().len());
        assert_eq!(
            browser.content_tree.package_count,
            browser.filtered_packages.len()
        );
        assert_eq!(
            browser.content_tree.file_count,
            browser.filtered_files.len()
        );
        let container = world
            .containers()
            .iter()
            .find(|container| container.package_count > 0)
            .expect("an IoStore container with packages");
        browser.selected_archive = Some(ChimpArchive::IoStore(container.index));
        browser.reset_filter();
        browser.refresh_filter(&world);
        assert!(!browser.filtered_packages.is_empty());
        assert!(browser.filtered_packages.iter().all(|&index| {
            world.packages()[index]
                .providers
                .iter()
                .any(|provider| provider.container == container.index)
        }));
        let pak = world
            .pak_containers()
            .iter()
            .find(|container| container.file_count > 0)
            .expect("a legacy pak with files");
        browser.selected_archive = Some(ChimpArchive::Pak(pak.index));
        browser.reset_filter();
        browser.refresh_filter(&world);
        assert!(browser.filtered_packages.is_empty());
        assert!(!browser.filtered_files.is_empty());
        assert!(browser.filtered_files.iter().all(|&index| {
            world.pak_files()[index]
                .providers
                .iter()
                .any(|provider| provider.container == pak.index)
        }));
        assert!(
            !world.pak_files().is_empty(),
            "the real mount should index legacy .pak files too"
        );
        let package = world
            .packages()
            .iter()
            .find(|package| package.name.starts_with("/Game/"))
            .expect("a /Game package")
            .name
            .clone();
        let (document, mut pane) = load_chimp_document_with_pane(&world, &package).unwrap();
        assert_eq!(pane.view, ChimpDocumentView::Document);
        assert!(!pane.document_text_dirty);
        assert!(
            !document.exports.is_empty(),
            "the real package should expose at least one readable export"
        );
        let readable: Value =
            serde_json::from_str(&pane.document_text).expect("readable document is valid JSON");
        assert_eq!(readable["Package"], package);
        assert_eq!(
            readable["Exports"].as_array().map(Vec::len),
            Some(document.exports.len())
        );
        let export = readable["Exports"]
            .as_array()
            .and_then(|exports| exports.first())
            .expect("the JSON document should contain its first export");
        assert!(export.get("Type").is_some());
        assert!(export.get("Name").is_some());
        assert!(export.get("Properties").is_some());
        assert_eq!(
            pane.document_lines
                .lines(&pane.document_text, &egui::FontId::monospace(12.0))
                .len(),
            pane.document_text.lines().count()
        );
        let metadata: Value =
            serde_json::from_str(&pane.metadata_text).expect("metadata document is valid JSON");
        assert_eq!(metadata["Summary"]["Package"], package);
        assert_eq!(
            metadata["NameMap"].as_array().map(Vec::len),
            Some(document.header.name_map.len())
        );
        assert_eq!(
            metadata["ExportMap"].as_array().map(Vec::len),
            Some(document.header.export_map.len())
        );
        assert!(
            metadata["PhysicalProviders"]
                .as_array()
                .is_some_and(|providers| !providers.is_empty())
        );
        assert_eq!(
            pane.metadata_lines
                .lines(&pane.metadata_text, &egui::FontId::monospace(12.0))
                .len(),
            pane.metadata_text.lines().count()
        );
        let (bytes, store) = rebuild_chimp_document(&world, &document).unwrap();
        FZenPackageHeader::deserialize(
            &mut Cursor::new(&bytes),
            Some(store.clone()),
            CE_TOC_VERSION,
            CE_HEADER_VERSION,
            None,
        )
        .expect("rebuilt package parses");

        let directory = std::env::temp_dir().join(format!("baboon-chimp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let output = directory.join("ChimpTest_P.utoc");
        let override_ = PackageOverride {
            archive: &world.archives()[document.provider.container],
            uasset_path: &document.provider.entry_path,
            bytes: bytes.clone(),
            store,
        };
        write_package_mod_container(&[override_], &output).unwrap();
        let mut overlay = blam_tags::iostore::IoStoreArchive::open(&output).unwrap();
        let bases: Vec<&blam_tags::iostore::IoStoreArchive> = world.archives().iter().collect();
        overlay.recover_entries(&bases, Some("Meteorite/Content/"));
        assert_eq!(overlay.read(&document.provider.entry_path).unwrap(), bytes);
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// An open package that nobody touches does not keep the window drawing.
    /// The pane and the tile tree send a command every frame; applying one
    /// that changed nothing used to ask for the next frame, which sent them
    /// again, for as long as any package was open.
    #[test]
    fn an_open_package_left_alone_lets_the_window_sleep() {
        use crate::app::loose_fixture::repaint_delay_after;
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let draw = |app: &mut Baboon, ui: &mut egui::Ui| {
            let ctx = ui.ctx().clone();
            let kit = app.model.kits[0].id;
            let writing = app.chimp.chimp_writes.contains_key(&kit);
            egui::CentralPanel::default().show(ui, |ui| {
                draw_chimp_tiles(ui, &cx!(app, &ctx), &mut app.views[kit].chimp, 0, writing);
            });
            app.apply_commands(&ctx);
        };

        let idle = repaint_delay_after(&mut app, draw, |_| {});
        assert!(
            idle > std::time::Duration::from_millis(100),
            "an idle open package repaints every {idle:?}"
        );

        // The same measurement sees a frame that did change something.
        let changed = repaint_delay_after(&mut app, draw, |app| {
            app.commands
                .send(crate::app::context::Command::Status(crate::app::status::Status::info("Changed")));
        });
        assert_eq!(changed, std::time::Duration::ZERO, "a change applied after drawing is drawn");
    }
}

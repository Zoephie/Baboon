//! The tag editor: the tag pane, the generic field editor (`fields`), the
//! panels for particular groups (shader, material, function, sound, bitmap,
//! model), the edits they collect and how the app applies them.

use super::*;
use crate::app::browser::keyword_bar::draw_keyword_bar;
use crate::app::shell::{draw_scenario_launcher_buttons, spawn_worker};
use crate::app::documents::{DiskChoice, DiskNotice, DocumentsCommand, PendingCloseAction};
use crate::app::kits::{KitId, KitView, KitsCommand};
use crate::app::references::ReferencesCommand;
use crate::app::search::{
    FindDialogState, FindLookIn, FindPlans, FindRenderCell, FindRenderSnapshot, FindTargetKind, mark_find_render_cell,
    FindWithin, SearchCommand, find_render_cell_id, find_render_snapshot_id, find_text_ranges,
};
use crate::app::help::{
    DefDocs, DefEntry, TagGroupTable, SectionTint, build_def_docs, bundled_group_hierarchy, documentation_path,
    group_hierarchy,
};
use crate::app::export::{ExportCommand, load_referenced_tag_from_source};
use crate::app::references::FieldNav;
use crate::app::browser::{
    BrowserAction, BrowserCommand, CONTEXT_MENU_WIDTH, DraggedTagRef,
    begin_bitmap_hovers, bitmap_hover_preview_ui, bitmap_hover_texture, context_menu_separator,
    draw_tag_context_menu_contents, entry_reference_input, entry_rel_path,
    is_bitmap_tag, paint_bitmap_hover_preview, queue_bitmap_hover_thumbnails, style_list_menu,
    tag_file_name,
};

mod sound;
mod disk_banner;
pub(super) use sound::*;
mod apply_doc;
pub(in crate::app) mod hud_messages;
pub(in crate::app) mod objectives;
pub(in crate::app) mod actions;
mod field_meta;
pub(super) use crate::core::document::apply::*;
pub(super) use blam_tags::tag_files::tag_group_editing::block_index_targets::IndexTarget;
pub(super) use blam_tags::tag_files::tag_group_editing::block_index_value;
pub(super) use crate::core::document::value::*;
pub(super) use field_meta::*;
mod bitmap;
pub(in crate::app) mod bitmap_sprites;
pub(in crate::app) mod bitmap_state;
pub(super) use bitmap::*;
mod model;
pub(super) use model::*;
pub(in crate::app) mod string_list;
pub(in crate::app) mod string_groups;
mod string_picker;
mod string_group_edit;
pub(in crate::app) mod string_row_clipboard;
use string_list::draw_string_list_tag;
mod layout_diff;
pub(in crate::app) use layout_diff::*;
mod held_card;
mod material_editor;
mod hud_details;
pub(in crate::app) use held_card::{CardSlot, HeldCardCommand};
pub(in crate::app) use hud_details::HudDetailsCommand;
pub(in crate::app) use material_editor::*;

use crate::app::export::sound_extract::{
    ExtractItem, ExtractRequest, ExtractSource, reimport_base_dir_lang, sanitize_component,
};

/// What a tag's drawing caches were built from, as the editor passes it: the
/// document and its edit revision, the kit's generation and the render-method
/// epoch. Any of them moving means the tag, or what it is read against, may
/// have changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct DrawRevision {
    /// The open document's id.
    pub(in crate::app) document: u64,
    /// Its dirty revision.
    pub(in crate::app) edit: u64,
    pub(in crate::app) kit_generation: u64,
    pub(in crate::app) render_method_epoch: u64,
}

impl DrawRevision {
    /// The revision `doc`, open in `kit`, is drawn at, its shader grids read against
    /// the kit's render-method caches at `render_method_epoch`. A template open in
    /// another tab feeds the shader grid its unsaved values, so its edits move the
    /// revision too.
    pub(in crate::app) fn of(kit: &crate::app::kits::Kit, render_method_epoch: u64, doc: &TagDocument) -> Self {
        let game = kit.source.as_ref().and_then(|source| source.game);
        let open_render_methods = kit
            .parsed_tags
            .values()
            .filter(|open| crate::app::kits::is_shader_grid_template_group(open.tag().header.group_tag, game))
            .fold(0u64, |sum, open| {
                sum.wrapping_add(open.id.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ open.dirty.revision())
            });
        Self {
            document: doc.id,
            edit: doc.dirty.revision(),
            kit_generation: kit.generation,
            render_method_epoch: render_method_epoch.wrapping_add(open_render_methods),
        }
    }
}

/// The tag a page draws and what it is read against: the document, its
/// draw revision, its browser entry, the kit's names, and the source it came
/// from with that source's game.
#[derive(Clone, Copy)]
pub(in crate::app) struct DrawnTag<'a> {
    pub(in crate::app) tag: &'a TagFile,
    pub(in crate::app) revision: DrawRevision,
    pub(in crate::app) entry: &'a TagEntry,
    pub(in crate::app) names: &'a TagNameIndex,
    pub(in crate::app) source: Option<&'a TagSource>,
    pub(in crate::app) source_game: Option<GameId>,
}

/// The shader grid built for one revision of a document, kept so it is not
/// rebuilt every frame. A failed build is kept too, with its reason, so a
/// definition that does not load is not retried every frame.
#[derive(Clone)]
pub(in crate::app) struct ShaderModelMemo {
    pub(in crate::app) revision: DrawRevision,
    pub(in crate::app) model: Option<Arc<ShaderEditorModel>>,
    pub(in crate::app) failure: Option<Arc<str>>,
    /// The grids of the shaders the tag embeds (a particle's, each beam's), by the path
    /// of the struct or field they are drawn at: built for this revision as they are
    /// first drawn. `None` where no grid could be built.
    pub(in crate::app) embedded: Vec<(String, Option<Arc<ShaderEditorModel>>)>,
}

/// Shader grid memos by tag key, dropped with their document.
pub(in crate::app) type ShaderModelCache = HashMap<String, ShaderModelMemo>;

/// What a shader or material page keeps between frames: the render-method
/// caches the shader grid is built from, and the grid's open colour and
/// function popups.
pub(in crate::app) struct ShaderPageState<'a> {
    pub(in crate::app) shader_models: &'a mut ShaderModelCache,
    pub(in crate::app) render_methods: &'a mut RenderMethodCaches,
    pub(in crate::app) color_popup: &'a mut Option<MaterialColorPopup>,
    pub(in crate::app) function_popup: &'a mut Option<FunctionPopup>,
}

/// The shader pages' caches and the source they read templates and definitions from,
/// lent to a tag page's fields so the shader a tag embeds is drawn as a shader grid.
pub(in crate::app) struct EmbeddedShaders<'a> {
    pub(in crate::app) state: ShaderPageState<'a>,
    pub(in crate::app) source: Option<&'a TagSource>,
    pub(in crate::app) revision: DrawRevision,
    /// The tag the page draws, which the grids are built from.
    pub(in crate::app) tag: &'a TagFile,
}

/// The group pages a tag page can switch to, and what each keeps between
/// frames: a model's preview and its setup column's width, and a scenario's
/// AI objectives (`None` for any other tag).
pub(in crate::app) struct GroupPages<'a> {
    pub(in crate::app) model_preview: &'a mut ModelPreviewState,
    pub(in crate::app) model_setup_width: &'a mut f32,
    pub(in crate::app) objectives: Option<&'a mut objectives::ObjectivesViewState>,
}

/// How a tag page is drawn.
#[derive(Clone, Copy)]
pub(in crate::app) struct TagPageMode {
    pub(in crate::app) expert_mode: bool,
    /// Drawn as a pane of its own (a tab): the tag's header line (group,
    /// version, endian), which expert mode shows over its fields, and a
    /// scroll area of its own. Drawn inside another view (the Material
    /// Editor's card), neither: it takes the height it needs, and that view
    /// scrolls.
    pub(in crate::app) own_pane: bool,
}

pub(super) fn draw_tag(
    ui: &mut Ui,
    drawn: DrawnTag<'_>,
    pages: GroupPages<'_>,
    mode: TagPageMode,
    edit: &mut FieldEditContext<'_>,
) {
    let DrawnTag { tag, revision: document_revision, entry, names, source_game, .. } = drawn;
    let GroupPages { model_preview, model_setup_width, objectives: objectives_page } = pages;
    let TagPageMode { expert_mode, own_pane } = mode;
    let is_object_family = is_object_family_group(entry.group_tag, source_game);
    let is_shaderish = !supports_field_search(entry, &bundled_group_hierarchy(source_game));
    let is_model = is_previewable_geometry_group_for_game(entry.group_tag, names, source_game);

    if expert_mode && own_pane {
        draw_tag_metadata(ui, tag, entry, names);
    }

    if crate::app::editor::string_list::supports_group(entry.group_tag)
        && draw_string_list_tag(ui, tag, document_revision, source_game, expert_mode, edit)
    {
        return;
    }
    if crate::app::model_preview::hud::has_hud_preview(entry.group_tag, source_game) {
        draw_preview_panel_toggle(
            ui,
            &mut model_preview.hud.open,
            false,
            true,
            "HUD Preview",
            HeaderIcon::Tag(crate::app::ui_kit::tag_icons::tag_icon(Some(entry.group_tag), source_game)),
        );
        ui.add_space(6.0);
        if model_preview.hud.open {
            crate::app::model_preview::hud::draw_hud_preview(
                ui,
                tag,
                &entry.display_path,
                drawn.source,
                document_revision,
                &mut model_preview.hud,
            );
            return;
        }
    }
    // A weapon, vehicle or biped previews the HUDs
    // it references.
    let has_huds = is_model
        && matches!(source_game, Some(GameId::HaloReach | GameId::Halo3 | GameId::Halo3Odst | GameId::Halo2 | GameId::HaloCe))
        && crate::app::model_preview::hud::may_reference_huds(entry.group_tag)
        && drawn.source.is_some_and(|source| {
            crate::app::model_preview::hud::has_object_huds(
                &mut model_preview.hud,
                tag,
                &entry.display_path,
                entry.group_tag == u32::from_be_bytes(*b"bipd"),
                source,
                document_revision,
            )
        });
    if !has_huds && model_preview.active_tab == ModelTagPanelTab::HudPreview {
        model_preview.active_tab = ModelTagPanelTab::Fields;
    }
    // A scenario in its own pane has AI Objectives as a third tab, in the
    // same row as Tag Fields and Scenario Geometry.
    let mut objectives_page = objectives_page.filter(|_| own_pane);
    match (is_model, objectives_page.as_deref_mut()) {
        (true, Some(page)) => draw_scenario_tabs(ui, model_preview, page, entry.group_tag),
        (true, None) => draw_model_tag_panel_tabs(ui, model_preview, entry.group_tag, has_huds),
        (false, Some(page)) => objectives::draw_objectives_tabs(ui, page),
        (false, None) => {}
    }
    if let Some(page) = objectives_page.as_deref_mut()
        && page.active
    {
        ui.add_space(6.0);
        objectives::draw_objectives_page(ui, tag, page, edit);
        return;
    }
    // A shader page's view: Simplified (one Value column) or Classic
    // (Default and Override columns). Not in the Material Editor, which is
    // always Simplified.
    if own_pane && is_shaderish && uses_shader_grid(entry, &bundled_group_hierarchy(edit.game)) {
        draw_shader_view_tabs(ui, &mut edit.shader_grid_classic);
    }
    ui.add_space(6.0);

    if has_huds && model_preview.active_tab == ModelTagPanelTab::HudPreview {
        crate::app::model_preview::hud::draw_object_hud_preview(
            ui,
            tag,
            drawn.source,
            document_revision,
            &mut model_preview.hud,
        );
        // The Widgets card's Open button: the HUD (or a held weapon's) in a
        // tab of its own.
        if let Some((rel_path, group_tag)) = model_preview.hud.take_open_request() {
            edit.out.open_request = Some(crate::app::editor::state::OpenTagRequest {
                group_tag,
                rel_path,
                float: false,
            });
        }
        return;
    }
    if is_model && model_preview.active_tab == ModelTagPanelTab::ModelPreview {
        draw_model_preview_panel(
            ui,
            crate::app::model_preview::PreviewedTag {
                tag,
                entry,
                names,
                source_game,
            },
            model_preview,
            model_setup_width,
            edit,
            objectives_page,
        );
        return;
    }

    draw_tag_fields_scroll(ui, drawn, mode, edit, is_object_family, is_shaderish);
}

fn draw_model_tag_panel_tabs(ui: &mut Ui, model_preview: &mut ModelPreviewState, group_tag: u32, has_huds: bool) {
    if !has_huds {
        draw_preview_panel_toggle(
            ui,
            &mut model_preview.active_tab,
            ModelTagPanelTab::Fields,
            ModelTagPanelTab::ModelPreview,
            preview_panel_title(group_tag),
            ButtonIcon::RenderModel,
        );
        return;
    }
    let active = &mut model_preview.active_tab;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let tabs = [
            (ModelTagPanelTab::Fields, HeaderIcon::Button(ButtonIcon::DefaultTag), "Tag Fields"),
            (ModelTagPanelTab::ModelPreview, HeaderIcon::Button(ButtonIcon::RenderModel), preview_panel_title(group_tag)),
            (
                ModelTagPanelTab::HudPreview,
                HeaderIcon::Tag(crate::app::ui_kit::tag_icons::tag_icon(
                    Some(u32::from_be_bytes(*b"chdt")),
                    Some(GameId::HaloReach),
                )),
                "HUD Preview",
            ),
        ];
        for (tab, icon, label) in tabs {
            if view_tab_button_optional_icon(ui, Some(icon), label, None, *active == tab).clicked() {
                *active = tab;
            }
        }
    });
}

/// A scenario's Tag Fields | Scenario Geometry | AI Objectives tabs, in one
/// row. AI Objectives is its page's own switch; the other two are the model
/// panel's.
fn draw_scenario_tabs(
    ui: &mut Ui,
    model_preview: &mut ModelPreviewState,
    objectives_page: &mut objectives::ObjectivesViewState,
    group_tag: u32,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let fields = !objectives_page.active && model_preview.active_tab == ModelTagPanelTab::Fields;
        if view_tab_button(ui, ButtonIcon::DefaultTag, "Tag Fields", fields).clicked() {
            objectives_page.active = false;
            model_preview.active_tab = ModelTagPanelTab::Fields;
        }
        let geometry = !objectives_page.active && model_preview.active_tab == ModelTagPanelTab::ModelPreview;
        if view_tab_button(ui, ButtonIcon::RenderModel, preview_panel_title(group_tag), geometry).clicked() {
            objectives_page.active = false;
            model_preview.active_tab = ModelTagPanelTab::ModelPreview;
        }
        if view_tab_button(ui, ButtonIcon::Group, "AI Objectives", objectives_page.active).clicked() {
            objectives_page.active = true;
        }
    });
}

/// The Simplified | Classic tabs over a shader page, where a model page has
/// Tag Fields | Model Preview.
fn draw_shader_view_tabs(ui: &mut Ui, classic: &mut bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if view_text_tab_button(ui, "Simplified", !*classic)
            .on_hover_text("One Value column: values left at their default show it dimmed, ready to change.")
            .clicked()
        {
            *classic = false;
        }
        if view_text_tab_button(ui, "Classic", *classic)
            .on_hover_text("Default Value and Override Value columns side by side.")
            .clicked()
        {
            *classic = true;
        }
    });
}

pub(in crate::app) fn draw_preview_panel_toggle<T: Copy + PartialEq>(
    ui: &mut Ui,
    active: &mut T,
    fields: T,
    preview: T,
    preview_label: &str,
    preview_icon: impl Into<HeaderIcon>,
) {
    let preview_icon = preview_icon.into();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if view_tab_button(ui, ButtonIcon::DefaultTag, "Tag Fields", *active == fields).clicked() {
            *active = fields;
        }
        if view_tab_button_optional_icon(ui, Some(preview_icon), preview_label, None, *active == preview).clicked() {
            *active = preview;
        }
    });
}

pub(in crate::app) fn view_tab_button(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: &str,
    selected: bool,
) -> egui::Response {
    view_tab_button_optional_icon(ui, Some(HeaderIcon::Button(icon)), label, None, selected)
}

pub(in crate::app) fn view_text_tab_button(
    ui: &mut Ui,
    label: &str,
    selected: bool,
) -> egui::Response {
    view_tab_button_optional_icon(ui, None, label, None, selected)
}

/// A text view tab with a count after its label, in the selection colour.
pub(in crate::app) fn view_counted_tab_button(
    ui: &mut Ui,
    label: &str,
    count: usize,
    selected: bool,
) -> egui::Response {
    view_tab_button_optional_icon(ui, None, label, Some(count), selected)
}

fn view_tab_button_optional_icon(
    ui: &mut Ui,
    icon: Option<HeaderIcon>,
    label: &str,
    count: Option<usize>,
    selected: bool,
) -> egui::Response {
    const PADDING_X: f32 = 20.0;
    const PADDING_Y: f32 = 10.0;
    const COUNT_GAP: f32 = 8.0;
    let font_id = egui::TextStyle::Button.resolve(ui.style());
    let count = count.map(|count| {
        ui.painter().layout_no_wrap(count.to_string(), font_id.clone(), ui.visuals().selection.stroke.color)
    });
    let count_width = count.as_ref().map_or(0.0, |count| COUNT_GAP + count.size().x);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font_id, text_dark());
    let content_height = BUTTON_ICON_SIZE.max(galley.size().y);
    let icon_width = if icon.is_some() {
        BUTTON_ICON_SIZE + BUTTON_ICON_TEXT_GAP
    } else {
        0.0
    };
    let size = Vec2::new(
        PADDING_X * 2.0 + icon_width + galley.size().x + count_width,
        PADDING_Y * 2.0 + content_height,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let emphasized = selected || response.hovered();
    let color = if emphasized {
        text_dark()
    } else {
        text_dark().gamma_multiply(0.75)
    };

    if response.hovered() {
        let hover = ui.visuals().widgets.hovered.bg_fill;
        ui.painter().rect_filled(
            rect,
            ui.visuals().widgets.hovered.corner_radius,
            Color32::from_rgba_unmultiplied(hover.r(), hover.g(), hover.b(), 72),
        );
    }
    if selected {
        let stroke = Stroke::new(2.0_f32, ui.visuals().selection.stroke.color);
        ui.painter()
            .hline(rect.x_range(), rect.bottom() - stroke.width / 2.0, stroke);
    }

    let content_width = icon_width + galley.size().x + count_width;
    let content_rect = egui::Align2::CENTER_CENTER
        .align_size_within_rect(Vec2::new(content_width, content_height), rect);
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(
            content_rect.left(),
            content_rect.center().y - BUTTON_ICON_SIZE / 2.0,
        ),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    match icon {
        Some(HeaderIcon::Button(icon)) => paint_button_icon_at(ui, icon, icon_rect, color),
        Some(HeaderIcon::Tag(icon)) => {
            crate::app::ui_kit::tag_icons::tag_icon_image_in(ui.ctx(), icon, BUTTON_ICON_SIZE, color)
                .paint_at(ui, icon_rect);
        }
        None => {}
    }
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(content_rect.left() + icon_width, content_rect.top()),
        content_rect.right_bottom(),
    );
    let text_pos = egui::Align2::LEFT_CENTER
        .align_size_within_rect(galley.size(), text_rect)
        .min;
    let label_right = text_pos.x + galley.size().x;
    ui.painter().galley(text_pos, galley, color);
    if let Some(count) = count {
        let pos = egui::pos2(label_right + COUNT_GAP, text_pos.y);
        ui.painter().galley(pos, count, ui.visuals().selection.stroke.color);
    }
    response
}

fn draw_tag_fields_scroll(
    ui: &mut Ui,
    drawn: DrawnTag<'_>,
    // As `draw_tag`'s: `own_pane` false draws the fields at their full height.
    mode: TagPageMode,
    edit: &mut FieldEditContext<'_>,
    is_object_family: bool,
    is_shaderish: bool,
) {
    let DrawnTag { tag, entry, .. } = drawn;
    let TagPageMode { expert_mode, own_pane } = mode;
    let scroll_height = ui.available_height().max(0.0);
    if is_shaderish {
        // The Guerilla-style shader grid is the single editing surface — no
        // separate field tab. The grid's bitmap/scalar/int/function/category
        // cells are editable inline; when the grid can't be built it falls
        // back to the standard editable field tree (inside draw_material_tag).
        let is_shader = uses_shader_grid(entry, &bundled_group_hierarchy(edit.game));
        let simplified = !edit.shader_grid_classic;
        let scope = (edit.view_scope, "fields");
        let marks = edit.rows.find_marks.filter(|_| own_pane && is_shader);
        let mut contents = |ui: &mut Ui| {
            scroll_during_drag(ui);
                if marks.is_some() && let Some(heights) = edit.rows.heights.as_deref_mut() {
                    heights.set_origin(ui.max_rect().top());
                }
                if !is_shader {
                    ui.set_min_width(TAG_FIELD_SCROLL_MIN_WIDTH);
                }
                // The pane lends its shader caches through `edit`; a view without them
                // (a test) builds its grid without a cache.
                match edit.shaders.take() {
                    Some(mut embedded) => {
                        draw_material_tag(ui, drawn, &mut embedded.state, expert_mode, edit);
                        edit.shaders = Some(embedded);
                    }
                    None => {
                        let state = &mut ShaderPageState {
                            shader_models: &mut HashMap::new(),
                            render_methods: &mut RenderMethodCaches::default(),
                            color_popup: &mut None,
                            function_popup: &mut None,
                        };
                        draw_material_tag(ui, drawn, state, expert_mode, edit);
                    }
                }
        };
        if !own_pane {
            if is_shader {
                draw_shader_unscrolled(ui, scope, simplified, &mut contents);
            } else {
                contents(ui);
            }
        } else if is_shader {
            // Find's matches mark the grid's scroll bar as they do the field tree's.
            let previous_scroll = ui.spacing().scroll;
            if marks.is_some() {
                show_find_scroll_bar(ui);
            }
            let output = draw_shader_scroll_area(ui, scope, simplified, &mut contents);
            ui.spacing_mut().scroll = previous_scroll;
            if let (Some(marks), Some(heights)) = (marks, edit.rows.heights.as_deref_mut()) {
                paint_find_scroll_marks(ui, &output, marks, edit.tag_key, heights);
            }
        } else {
            ScrollArea::both().id_salt(("tag_scroll", scope)).max_height(scroll_height)
                .auto_shrink([false, false]).show(ui, &mut contents);
        }
        return;
    }

    // Generic fields reflow to the pane's width. A minimum-width, horizontally
    // scrolling canvas prevents their narrow layouts from ever being reached.
    if !own_pane {
        draw_group_summaries(ui, tag, entry, edit);
        if is_object_family {
            draw_inherited_object_fields(ui, tag.root(), edit);
        } else {
            draw_struct_fields(ui, tag.root(), 0, "", edit);
        }
        return;
    }
    let marks = edit.rows.find_marks;
    let previous_scroll = ui.spacing().scroll;
    if marks.is_some() {
        show_find_scroll_bar(ui);
    }
    let output = ScrollArea::vertical()
        .id_salt(("tag_scroll", edit.view_scope))
        .max_height(scroll_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(heights) = edit.rows.heights.as_deref_mut() {
                heights.set_origin(ui.max_rect().top());
            }
            scroll_during_drag(ui);
            draw_group_summaries(ui, tag, entry, edit);
            if is_object_family {
                draw_inherited_object_fields(ui, tag.root(), edit);
            } else {
                draw_struct_fields(ui, tag.root(), 0, "", edit);
            }
        });
    ui.spacing_mut().scroll = previous_scroll;
    if let (Some(marks), Some(heights)) = (marks, edit.rows.heights.as_deref_mut()) {
        paint_find_scroll_marks(ui, &output, marks, edit.tag_key, heights);
    }
}

/// While Find's field holds text, a scroll bar it marks stays at full
/// width over its track. Set on `ui` before the scroll area is shown.
pub(in crate::app) fn show_find_scroll_bar(ui: &mut Ui) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating_width = scroll.bar_width;
    scroll.dormant_background_opacity = 1.0;
    scroll.active_background_opacity = 1.0;
    scroll.dormant_handle_opacity = scroll.active_handle_opacity;
}

/// Find's matches along the tag pane's scroll bar: a mark per matching row,
/// its share of the bar tall, and the match Find is on over them.
fn paint_find_scroll_marks<R>(
    ui: &Ui,
    output: &egui::scroll_area::ScrollAreaOutput<R>,
    marks: FindScrollMarks<'_>,
    tag_key: &str,
    heights: &mut RowHeights,
) {
    let content_height = output.content_size.y;
    let track = output.inner_rect.height();
    let active = marks
        .active
        .and_then(|index| marks.occurrences.get(index))
        .filter(|active| active.tag_key == tag_key)
        .and_then(|active| heights.locate(&active.field_path))
        .map(|(top, height)| find_mark_span(top, height, content_height, track));
    let spans = heights.find_marks(marks.occurrences, marks.generation, tag_key, content_height, track);
    paint_find_marks_on_bar(ui, output, spans, active);
}

/// Paint Find's marks, as spans from the top of the bar of the scroll area
/// `output` describes, and the active match's over them; nothing when the
/// content fits and there is no bar.
pub(in crate::app) fn paint_find_marks_on_bar<R>(
    ui: &Ui,
    output: &egui::scroll_area::ScrollAreaOutput<R>,
    spans: &[(f32, f32)],
    active: Option<(f32, f32)>,
) {
    let inner = output.inner_rect;
    if output.content_size.y <= inner.height() + 0.5 {
        return;
    }
    let scroll = ui.spacing().scroll;
    let right = inner.right() - scroll.bar_outer_margin;
    let across = egui::Rangef::new(right - scroll.bar_width, right);
    let track = inner.y_range();
    let painter = ui.painter();
    let mark = |(start, end): (f32, f32), color| {
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(across, egui::Rangef::new(track.min + start, track.min + end)),
            0.0,
            color,
        );
    };
    for &span in spans {
        mark(span, search_match_bg());
    }
    if let Some(span) = active {
        mark(span, search_active_match_bg());
    }
}

/// What a sound, dialogue, looping sound or material effects tag shows above
/// its fields: its player or overview, scrolling with them.
fn draw_group_summaries(ui: &mut Ui, tag: &TagFile, entry: &TagEntry, edit: &mut FieldEditContext<'_>) {
    // The summaries draw before any row: none of their cells is a field row
    // Find matched, whatever row the last frame marked.
    crate::app::search::clear_find_render_cell(ui);
    if is_sound_classes_group(entry.group_tag) {
        draw_sound_classes_summary(ui, tag);
    }
    if is_sound_group(entry.group_tag) {
        draw_sound_player(ui, tag, edit);
    }
    if is_dialogue_group(entry.group_tag) {
        draw_dialogue_summary(ui, tag, edit);
    }
    if is_sound_looping_group(entry.group_tag) {
        draw_sound_looping_player(ui, tag, edit);
    }
    if is_material_effects_group(entry.group_tag) {
        draw_material_effects_summary(ui, tag, edit);
    }
}

const TAG_FIELD_SCROLL_MIN_WIDTH: f32 = 980.0;

#[cfg(test)]
mod scroll_during_drag_tests {
    use super::*;

    /// How far a scroll area scrolled under a mouse wheel turned while a drag
    /// from outside it is held over it.
    fn scroll_while_dragging(take_wheel: bool, payload: bool, edge: bool) -> f32 {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let mut time = 0.0;
        let mut offset = 0.0;
        let mut frame = |events: Vec<egui::Event>, offset: &mut f32| {
            time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    // The drag starts above the scroll area, as one from the
                    // browser starts outside the editor.
                    let (_, source) = ui.allocate_exact_size(egui::vec2(100.0, 60.0), egui::Sense::drag());
                    if payload { source.dnd_set_drag_payload(7_u32); }
                    let output = crate::app::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        if take_wheel {
                            scroll_during_drag(ui);
                        }
                        for row in 0..200 {
                            ui.label(format!("row {row}"));
                        }
                    });
                    *offset = output.state.clamped_offset().y;
                });
            });
        };
        let source = egui::pos2(50.0, 30.0);
        let over = egui::pos2(300.0, if edge { 350.0 } else { 200.0 });
        for _ in 0..3 {
            frame(vec![egui::Event::PointerMoved(source)], &mut offset);
        }
        frame(
            vec![egui::Event::PointerButton { pos: source, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }],
            &mut offset,
        );
        for step in 1..=6 {
            frame(vec![egui::Event::PointerMoved(source + (over - source) * step as f32 / 6.0)], &mut offset);
        }
        for _ in 0..10 {
            frame(
                if edge { Vec::new() } else { vec![egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -40.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                }] },
                &mut offset,
            );
        }
        offset
    }

    /// The wheel scrolls the tag editor while a tag is dragged over it. egui
    /// (0.36 and later) stops scroll areas taking the wheel during any drag, so a field
    /// below the fold couldn't be reached to drop on.
    #[test]
    fn the_wheel_scrolls_while_a_tag_is_dragged() {
        assert_eq!(scroll_while_dragging(false, true, false), 0.0, "control: egui ignores the wheel mid-drag");
        assert!(scroll_while_dragging(true, true, false) > 0.0, "the editor takes it");
    }

    #[test]
    fn edge_scrolling_requires_dragged_content_rather_than_a_window_or_control() {
        assert_eq!(scroll_while_dragging(true, false, true), 0.0,
            "moving a window or control near the edge must not scroll the pane");
        assert!(scroll_while_dragging(true, true, true) > 0.0,
            "dragging content to the edge still scrolls");
    }
}

#[cfg(test)]
mod responsive_page_tests {
    use super::*;

    /// Draws a tag's fields page in its own pane, with no shader caches, names
    /// or source, as `draw_tag` would.
    fn draw_test_fields_page(ui: &mut Ui, tag: &TagFile, entry: &TagEntry, edit: &mut FieldEditContext<'_>, is_shaderish: bool) {
        let names = TagNameIndex::default();
        let drawn = DrawnTag { tag, revision: DrawRevision::default(), entry, names: &names, source: None, source_game: None };
        let mode = TagPageMode { expert_mode: false, own_pane: true };
        draw_tag_fields_scroll(ui, drawn, mode, edit, false, is_shaderish);
    }

    #[test]
    fn field_page_scroll_survives_a_tag_path_change_in_the_same_pane() {
        let tag =
            TagFile::new(locate_definitions_root().join("halo3_mcc/damage_effect.json")).unwrap();
        let mut entry = TagEntry {
            key: "old.damage_effect".into(),
            display_path: "old.damage_effect".into(),
            group_tag: u32::from_be_bytes(*b"jpt!"),
            group_name: None,
            location: TagEntryLocation::LooseFile(PathBuf::from("old.damage_effect")),
        };
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut time = 0.0;
        let mut frame = |entry: &TagEntry, events| {
            time += 0.1;
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 240.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        fields::with_test_edit_context(|edit| {
                            edit.tag_key = if entry.key.starts_with("old") {
                                "old.damage_effect"
                            } else {
                                "moved.damage_effect"
                            };
                            draw_test_fields_page(ui, &tag, entry, edit, false);
                        });
                    });
                },
            );
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "radius" => Some(text.pos.y),
                    _ => None,
                })
                .expect("field page rendered")
        };
        let initial = frame(&entry, vec![]);
        frame(
            &entry,
            vec![
                egui::Event::PointerMoved(egui::pos2(400.0, 120.0)),
                egui::Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -140.0),
                    modifiers: egui::Modifiers::default(),
                },
            ],
        );
        let mut scrolled = initial;
        for _ in 0..12 {
            scrolled = frame(&entry, vec![]);
        }
        assert!(scrolled < initial - 20.0, "the real field page must scroll");
        entry.key = "moved.damage_effect".into();
        entry.display_path = entry.key.clone();
        let moved = frame(&entry, vec![]);
        assert!(
            (moved - scrolled).abs() < 1.0,
            "moving reset the field page scroll: {scrolled} -> {moved}"
        );
    }

    #[test]
    fn shader_page_wrapper_fits_split_panes() {
        let mut tag = TagFile::new(locate_definitions_root().join("halo2_mcc/shader.json")).unwrap();
        tag.container = blam_tags::tag_files::single_tag_file::TagContainer::Classic {
            engine: blam_tags::tag_files::tag_files_dx9::ClassicEngine::Halo2V4,
            header: vec![0; 64],
        };
        let entry = TagEntry {
            key: "responsive.shader".into(), display_path: "responsive.shader".into(),
            group_tag: tag.header.group_tag, group_name: Some("shader".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from("responsive.shader")),
        };
        for width in [480.0, 700.0, 1000.0] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            for _ in 0..3 {
                let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0))),
                    ..Default::default()
                }, |ui| {
                    fields::with_test_edit_context(|edit| {
                        edit.game = Some(GameId::Halo2);
                        draw_test_fields_page(ui, &tag, &entry, edit, true);
                    });
                });
                let lines: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::LineSegment { points, .. } if points[0].y == points[1].y =>
                        Some((points[1].x - points[0].x).abs()),
                    _ => None,
                }).collect();
                assert!(!lines.is_empty(), "the actual shader page must render rows");
                assert!(lines.iter().all(|length| *length <= width),
                    "Shader row widths {lines:?} must fit the {width}px page");
            }
        }
    }

    #[test]
    fn regression_breakpoints_reach_the_scrolling_tag_fields_page() {
        let tag = TagFile::new(locate_definitions_root().join("halo3_mcc/damage_effect.json")).unwrap();
        let entry = TagEntry {
            key: "responsive.damage_effect".to_owned(),
            display_path: "responsive.damage_effect".to_owned(),
            group_tag: u32::from_be_bytes(*b"jpt!"),
            group_name: None,
            location: TagEntryLocation::LooseFile(PathBuf::from("responsive.damage_effect")),
        };
        for width in [360.0, 600.0, 1200.0] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let mut positions = Vec::new();
            for _ in 0..4 {
                let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0))),
                    ..Default::default()
                }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        fields::with_test_edit_context(|edit| {
                            draw_test_fields_page(ui, &tag, &entry, edit, false);
                        });
                    });
                });
                positions = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.galley.rect.translate(text.pos.to_vec2()))),
                    _ => None,
                }).collect();
            }
            let label = positions.iter().find(|(text, _)| text == "radius").unwrap().1;
            let controls = positions.iter().find(|(text, _)| text == "to")
                .expect("the bounds inputs must be visible within the field page").1;
            if width < 760.0 {
                assert!(controls.top() > label.bottom(),
                    "the real {width}px field page must put inputs below labels: label={label:?}, controls={controls:?}");
            } else {
                assert!((controls.center().y - label.center().y).abs() < 3.0);
            }
        }
    }
}

pub(in crate::app) mod tag_path_completion;
pub(in crate::app) use tag_path_completion::{Offer, Picked, TagPathCompletion, add_completing, completion_list_open};
pub(in crate::app) mod fields;
pub(in crate::app) use fields::*;
pub(in crate::app) mod shader;
pub(in crate::app) use shader::*;
pub(in crate::app) mod material;
pub(in crate::app) use material::*;
// Explicit: `import` re-exports a different one from `blam_tags::convert`.
use material::clean_field_key;
pub(in crate::app) mod function_editor;
pub(in crate::app) use function_editor::*;
pub(in crate::app) mod state;
pub(in crate::app) use state::*;
pub(in crate::app) mod pane;
pub(in crate::app) use pane::{PaneDrawn, PaneInputs, PaneTag, draw_tag_body, draw_tag_pane};
pub(in crate::app) mod tsv_paste_window;
mod block_table;
mod block_table_window;
pub(in crate::app) use block_table::block_table_for;
pub(in crate::app) mod dialogs;
pub(in crate::app) use dialogs::{LivePreviewTarget, 
    ColorPopupWindow, EditorCommand, FunctionPopupWindow, TagReferencePickerWindow,
};

/// The tag editor's requests: the block clipboard, a deferred file action and
/// a Campaign Evolved sound reference. Its windows — the colour and function
/// popups, the reference picker, TSV paste and block confirmation — are
/// dialogs in the host.
pub(in crate::app) struct EditorFeature {
    pub(in crate::app) string_row_links: Vec<crate::app::documents::undo::LinkedStep>,
    /// Clipboard for copy/paste of a block element between identical tags.
    pub(in crate::app) block_clipboard: Option<BlockClipboard>,
    /// Pending play/extract of a `.sound` a container-source tag only refers
    /// to, with the kit whose containers resolve it and the tab whose player
    /// asked (which owns the playback). Resolved after rendering, since the
    /// referenced tag's audio has to be walked out to Wwise first.
    pub(in crate::app) pending_ce_sound_ref: Option<(KitId, String, CeSoundRefRequest)>,
    /// File-menu actions run after the editor has rendered, so an edit being
    /// committed by focus loss is applied before its save/export snapshot.
    /// Stamped with the kit that was active when it was asked for: a worker
    /// result handled before it runs can move focus to another kit.
    pub(in crate::app) deferred_file_action: Option<(KitId, DeferredFileAction)>,
}

/// What the editor derives from this kit's documents and keeps between frames:
/// bitmap and model previews, render-method definitions and options with the
/// epoch that invalidates the shader grid, Halo 2 templates, and Campaign
/// Evolved sound bindings.
#[derive(Default)]
pub(in crate::app) struct EditorCaches {
    pub(in crate::app) bitmap_previews: HashMap<String, BitmapPreviewState>,
    pub(in crate::app) model_previews: HashMap<String, ModelPreviewState>,
    /// Each open scenario's Objectives page: the tab showing, the objective
    /// and task picked, and the tasks folded away.
    pub(in crate::app) objectives: HashMap<String, objectives::ObjectivesViewState>,
    /// Each open shader's grid, built once per revision; forgotten with the
    /// document and carried by a rename.
    pub(in crate::app) shader_models: ShaderModelCache,
    /// What the shader grid is built from.
    pub(in crate::app) render_methods: RenderMethodCaches,
    /// Moves on whenever `render_methods` drops its definitions, options or
    /// templates, so the shader grid, which memoises its model per document
    /// revision, rebuilds from them as they are now.
    pub(in crate::app) render_method_epoch: u64,
    /// Campaign Evolved Wwise bindings, cached per tag key because resolving
    /// one walks several packages.
    pub(in crate::app) ce_sound_bindings: HashMap<String, Arc<crate::core::source::ce_audio::CeSoundBinding>>,
}

impl EditorCaches {
    /// Drop every cached render-method definition and option, and move the
    /// epoch on so open shader grids rebuild.
    ///
    /// The caches are keyed by the referenced path and never checked against
    /// the file again, so saving a definition or option (or creating one that
    /// was a cached miss) left the grid showing the old parameters until the
    /// source was reloaded. They are pure caches: dropping them costs one
    /// re-read each and cannot be wrong.
    pub(in crate::app) fn forget_render_methods(&mut self) {
        self.render_methods.forget_render_methods();
        self.render_method_epoch = self.render_method_epoch.wrapping_add(1);
    }

    /// Drop the cached Reach shader templates, and move the epoch on so open
    /// shader grids rebuild: a render method was saved or changed on disk,
    /// and any of them may be a template other shaders read.
    pub(in crate::app) fn forget_shader_templates(&mut self) {
        self.render_methods.forget_shader_templates();
        self.render_method_epoch = self.render_method_epoch.wrapping_add(1);
    }
}

/// Scroll the enclosing scroll area while content is dragged over it.
///
/// egui 0.36 stops a scroll area taking the mouse wheel while any drag is in
/// progress, so a tag dragged from the browser could no longer be carried to
/// a reference field below the fold. This takes the wheel itself, and scrolls
/// while the pointer is held near the area's top or bottom edge. Called first
/// inside the scroll area's contents.
pub(in crate::app) fn scroll_during_drag(ui: &mut Ui) {
    const EDGE: f32 = 32.0;
    const EDGE_SPEED: f32 = 14.0;
    let ctx = ui.ctx().clone();
    if !egui::DragAndDrop::has_any_payload(&ctx) {
        return;
    }
    let clip = ui.clip_rect();
    let Some(pointer) = ctx.input(|input| input.pointer.latest_pos()) else {
        return;
    };
    if !clip.contains(pointer) {
        return;
    }
    let mut delta = ctx.input(|input| input.smooth_scroll_delta);
    if pointer.y < clip.top() + EDGE {
        delta.y += EDGE_SPEED;
    } else if pointer.y > clip.bottom() - EDGE {
        delta.y -= EDGE_SPEED;
    }
    if delta != Vec2::ZERO {
        ui.scroll_with_delta(delta);
        // Held still at an edge, nothing else would ask for the next step.
        ctx.request_repaint();
    }
}

//! Shared color picker, swatches, and Baboon palette persistence.
//! It owns material-specific presentation and color workflows; generic field editing and document persistence belong elsewhere.

use super::*;
use std::fmt::Write as _;

#[derive(Clone)]
pub(in crate::app) struct MaterialColorPopup {
    title: String,
    original_color: [f32; 4],
    red: f32,
    green: f32,
    blue: f32,
    alpha: f32,
    hue: u8,
    saturation: u8,
    brightness: u8,
    alpha_available: bool,
    pub(in crate::app) sc_hex: String,
    hex_input: String,
    hex_error: Option<String>,
    palette_status: Option<String>,
    confirm_clear_palette: bool,
    show_save_palette_dialog: bool,
    /// When Some, clicking OK writes a constant-color function blob to this path.
    write_path: Option<String>,
    /// When Some, clicking OK writes a plain RGB/ARGB color value to this path
    /// (e.g. a permutation `color lower bound` field), not a function blob.
    write_color_field: Option<ColorFieldWrite>,
    /// When Some, clicking OK creates a constant-color animated parameter.
    create_shader_op: Option<ShaderOp>,
    /// When Some, clicking OK creates a shader parameter with a constant-color
    /// animated child.
    create_shader_param_op: Option<ShaderParamOp>,
    /// When Some, clicking OK creates/edits a classic H2 shader parameter.
    create_h2_shader_param_op: Option<H2ShaderParamOp>,
    /// When Some, OK returns a color to the still-open function-editor draft
    /// instead of writing directly to the tag document.
    function_draft_color: Option<FunctionDraftColorWrite>,
    /// When Some, OK rewrites the hex digits of a colour in a string list's
    /// text.
    string_list_colour: Option<StringListColourWrite>,
    /// Tag key that owns the write_path. Used by draw_color_popup to route the edit.
    tag_key: String,
    /// Some channel of the colour it opened on lay outside 0..1 and shows
    /// clamped. OK without picking another colour then writes nothing, or it
    /// would rewrite those channels as their clamped values.
    opened_out_of_range: bool,
}

#[derive(Clone, Copy)]
pub(in crate::app) enum FunctionDraftColorTarget {
    /// A logical color index (0..color count) of the function being edited.
    Logical(usize),
}

#[derive(Clone)]
struct FunctionDraftColorWrite {
    target: FunctionDraftColorTarget,
    original_alpha: u8,
    inline: Option<InlineFunctionColorWrite>,
}

#[derive(Clone)]
struct InlineFunctionColorWrite {
    storage: FunctionDataStorage,
    function: TagFunction,
}

/// A colour written in a string list's text (`<color argb=…>`, `|k…`): OK
/// sets the text with its digits replaced.
#[derive(Clone)]
pub(in crate::app) struct StringListColourWrite {
    pub(in crate::app) game: Option<GameId>,
    pub(in crate::app) index: usize,
    pub(in crate::app) language: usize,
    /// The text, as it stands when the picker opens.
    pub(in crate::app) text: String,
    pub(in crate::app) colour: blam_tags::string_list::ColorValue,
}

/// Target for writing a picked color back into a plain color-valued field.
#[derive(Clone)]
pub(in crate::app) struct ColorFieldWrite {
    path: String,
    /// True for `real_argb_color` (4 channels); false for `real_rgb_color`.
    argb: bool,
}

impl MaterialColorPopup {
    pub(in crate::app) fn new(title: &str, red: f32, green: f32, blue: f32, alpha: f32) -> Self {
        let opened_out_of_range = [red, green, blue, alpha].iter().any(|channel| !(0.0..=1.0).contains(channel));
        let red = red.clamp(0.0, 1.0);
        let green = green.clamp(0.0, 1.0);
        let blue = blue.clamp(0.0, 1.0);
        let alpha = alpha.clamp(0.0, 1.0);
        let (hue, saturation, brightness) = rgb_to_hsb_255(red, green, blue);
        Self {
            title: clean_field_name(title),
            original_color: [red, green, blue, alpha],
            red,
            green,
            blue,
            alpha,
            hue,
            saturation,
            brightness,
            alpha_available: true,
            sc_hex: format!(
                "sc#{}, {}, {}, {}",
                format_pc_float(alpha),
                format_pc_float(red),
                format_pc_float(green),
                format_pc_float(blue)
            ),
            hex_input: format_rgb_hex(red, green, blue),
            hex_error: None,
            palette_status: None,
            confirm_clear_palette: false,
            show_save_palette_dialog: false,
            write_path: None,
            write_color_field: None,
            create_shader_op: None,
            create_shader_param_op: None,
            create_h2_shader_param_op: None,
            function_draft_color: None,
            string_list_colour: None,
            tag_key: String::new(),
            opened_out_of_range,
        }
    }

    /// The tag OK writes to; empty for a function editor's draft color,
    /// which goes to that editor instead.
    pub(in crate::app) fn tag_key(&self) -> &str {
        &self.tag_key
    }

    /// Whether OK sets a color in the open function editor's draft rather
    /// than writing to a tag.
    pub(in crate::app) fn edits_function_draft(&self) -> bool {
        self.function_draft_color.as_ref().is_some_and(|target| target.inline.is_none())
    }

    pub(in crate::app) fn with_write(
        mut self,
        tag_key: impl Into<String>,
        path: impl Into<String>,
    ) -> Self {
        self.tag_key = tag_key.into();
        self.write_path = Some(path.into());
        self
    }

    /// Configure the popup to write a plain color value (RGB or ARGB) back into
    /// the given field path when the user clicks OK.
    pub(in crate::app) fn with_color_field(
        mut self,
        tag_key: impl Into<String>,
        path: impl Into<String>,
        argb: bool,
    ) -> Self {
        self = self.with_alpha_available(argb);
        self.tag_key = tag_key.into();
        self.write_color_field = Some(ColorFieldWrite {
            path: path.into(),
            argb,
        });
        self
    }

    pub(in crate::app) fn with_shader_op(
        mut self,
        tag_key: impl Into<String>,
        op: ShaderOp,
    ) -> Self {
        self.tag_key = tag_key.into();
        self.create_shader_op = Some(op);
        self
    }

    pub(in crate::app) fn with_shader_param_op(
        mut self,
        tag_key: impl Into<String>,
        op: ShaderParamOp,
    ) -> Self {
        self.tag_key = tag_key.into();
        self.create_shader_param_op = Some(op);
        self
    }

    pub(in crate::app) fn with_h2_shader_param_op(
        mut self,
        tag_key: impl Into<String>,
        op: H2ShaderParamOp,
    ) -> Self {
        self.alpha_available = !matches!(&op, H2ShaderParamOp::EditTemplateBackedValue { .. });
        if !self.alpha_available {
            self.alpha = 1.0;
            self.original_color[3] = 1.0;
        }
        self.tag_key = tag_key.into();
        self.create_h2_shader_param_op = Some(op);
        self
    }

    /// Whether OK returns a colour to an open function editor's draft (and
    /// not to the tag): such a picker belongs to the editor that opened it.
    pub(in crate::app) fn writes_function_draft(&self) -> bool {
        self.function_draft_color.as_ref().is_some_and(|write| write.inline.is_none())
    }

    /// Whether OK rewrites a colour in a string list's text.
    pub(in crate::app) fn writes_string_list_colour(&self) -> bool {
        self.string_list_colour.is_some()
    }

    pub(in crate::app) fn with_function_draft_color(
        mut self,
        target: FunctionDraftColorTarget,
        original_alpha: u8,
    ) -> Self {
        self = self.with_alpha_available(false);
        self.function_draft_color = Some(FunctionDraftColorWrite {
            target,
            original_alpha,
            inline: None,
        });
        self
    }

    pub(in crate::app) fn with_inline_function_target(
        mut self, tag_key: &str, storage: FunctionDataStorage, function: TagFunction,
    ) -> Self {
        tag_key.clone_into(&mut self.tag_key);
        if let Some(target) = self.function_draft_color.as_mut() {
            target.inline = Some(InlineFunctionColorWrite { storage, function });
        }
        self
    }

    fn function_color_result(&self, target: FunctionDraftColorWrite, argb: u32) -> Option<ColorPopupResult> {
        if let Some(inline) = target.inline {
            let FunctionDraftColorTarget::Logical(index) = target.target;
            let mut editor = TagFunctionEditor::from_function(inline.function);
            editor.set_color(index, argb).ok()?;
            Some(match inline.storage {
                FunctionDataStorage::Halo2ByteBlock(block_path) => ColorPopupResult::H2ShaderParamOp {
                    tag_key: self.tag_key.clone(),
                    op: H2ShaderParamOp::EditFunctionData { block_path, data: editor.to_bytes() },
                },
                FunctionDataStorage::DataField(path) => ColorPopupResult::FieldEdit {
                    tag_key: self.tag_key.clone(), edit: PendingFieldEdit { path, input: encode_hex(&editor.to_bytes()) },
                },
            })
        } else {
            Some(ColorPopupResult::FunctionDraftColor { target: target.target, argb })
        }
    }

    /// A picker for a colour in a string list's text; it opens on that
    /// colour.
    pub(in crate::app) fn for_string_list_colour(tag_key: impl Into<String>, write: StringListColourWrite) -> Self {
        let [alpha, red, green, blue] = write.colour.argb.to_be_bytes().map(|channel| f32::from(channel) / 255.0);
        let mut popup = Self::new("Text color", red, green, blue, alpha);
        popup.tag_key = tag_key.into();
        popup.string_list_colour = Some(write);
        popup
    }

    /// What OK does for a string list colour: the text with the picked
    /// colour's digits in place of the old. `None` for any other picker.
    pub(in crate::app) fn string_list_colour_ok(&self) -> Option<ColorPopupResult> {
        let write = self.string_list_colour.clone()?;
        let argb = u32::from_be_bytes([self.alpha, self.red, self.green, self.blue].map(float_channel_to_u8));
        Some(ColorPopupResult::StringListOp {
            tag_key: self.tag_key.clone(),
            op: StringListOp {
                game: write.game,
                edit: blam_tags::string_list::StringListEdit::SetText {
                    index: write.index,
                    language: write.language,
                    text: write.colour.replaced_in(&write.text, argb),
                },
            },
        })
    }

    pub(in crate::app) fn with_alpha_available(mut self, available: bool) -> Self {
        self.alpha_available = available;
        if !available {
            self.alpha = 1.0;
            self.original_color[3] = 1.0;
        }
        self
    }

    pub(in crate::app) fn color32(&self) -> Color32 {
        Color32::from_rgba_unmultiplied(
            float_channel_to_u8(self.red),
            float_channel_to_u8(self.green),
            float_channel_to_u8(self.blue),
            float_channel_to_u8(self.alpha),
        )
    }

    fn original_color32(&self) -> Color32 {
        Color32::from_rgba_unmultiplied(
            float_channel_to_u8(self.original_color[0]),
            float_channel_to_u8(self.original_color[1]),
            float_channel_to_u8(self.original_color[2]),
            float_channel_to_u8(self.original_color[3]),
        )
    }

    fn set_rgb_bytes(&mut self, red: u8, green: u8, blue: u8) {
        self.set_rgb_components(
            byte_to_float(red),
            byte_to_float(green),
            byte_to_float(blue),
        );
        self.hex_input = format!("#{red:02X}{green:02X}{blue:02X}");
        self.hex_error = None;
    }

    fn set_rgb_components(&mut self, red: f32, green: f32, blue: f32) {
        self.red = red.clamp(0.0, 1.0);
        self.green = green.clamp(0.0, 1.0);
        self.blue = blue.clamp(0.0, 1.0);
        let (hue, saturation, brightness) = rgb_to_hsb_255(self.red, self.green, self.blue);
        self.brightness = brightness;
        if brightness != 0 {
            self.saturation = saturation;
            if saturation != 0 {
                self.hue = hue;
            }
        }
    }

    /// A change from the R, G or B rows. The Hex box follows it, and an
    /// error left there by earlier text goes, as after any other way of
    /// picking a color; only the Hex box's own typing leaves its text alone.
    fn set_rgb_from_rows(&mut self, red: f32, green: f32, blue: f32) {
        self.set_rgb_components(red, green, blue);
        self.hex_input = format_rgb_hex(self.red, self.green, self.blue);
        self.hex_error = None;
    }

    fn update_rgb_from_hsb(&mut self) {
        let (red, green, blue) = hsb_to_rgb(
            self.hue as f32 / 255.0,
            self.saturation as f32 / 255.0,
            self.brightness as f32 / 255.0,
        );
        self.red = red;
        self.green = green;
        self.blue = blue;
        self.hex_input = format_rgb_hex(red, green, blue);
        self.hex_error = None;
    }

    fn set_rgba_bytes(&mut self, red: u8, green: u8, blue: u8, alpha: u8) {
        self.set_rgb_bytes(red, green, blue);
        if self.alpha_available {
            self.alpha = byte_to_float(alpha);
        }
    }
}

pub(in crate::app) fn color_popup_for_value(
    title: &str,
    value: &TagFieldData,
    formatted: &str,
) -> Option<MaterialColorPopup> {
    match value {
        TagFieldData::RealRgbColor(color) => Some(
            MaterialColorPopup::new(title, color.red, color.green, color.blue, 1.0)
                .with_alpha_available(false),
        ),
        TagFieldData::RealArgbColor(color) => Some(MaterialColorPopup::new(
            title,
            color.red,
            color.green,
            color.blue,
            color.alpha,
        )),
        TagFieldData::RgbColor(color) => {
            let [red, green, blue, _] = argb_unit_channels(color.0);
            Some(
                MaterialColorPopup::new(title, red, green, blue, 1.0)
                    .with_alpha_available(false),
            )
        }
        TagFieldData::ArgbColor(color) => {
            let [red, green, blue, alpha] = argb_unit_channels(color.0);
            Some(MaterialColorPopup::new(title, red, green, blue, alpha))
        }
        _ if formatted.starts_with("sc#") => parse_sc_color(title, formatted),
        _ => None,
    }
}

pub(in crate::app) fn parse_sc_color(title: &str, formatted: &str) -> Option<MaterialColorPopup> {
    let values = formatted.strip_prefix("sc#")?;
    let parts = values
        .split(',')
        .map(str::trim)
        .filter_map(|part| part.parse::<f32>().ok())
        .collect::<Vec<_>>();
    if parts.len() != 4 {
        return None;
    }
    Some(MaterialColorPopup::new(
        title, parts[1], parts[2], parts[3], parts[0],
    ))
}

pub(in crate::app) enum ColorPopupResult {
    FieldEdit {
        tag_key: String,
        edit: PendingFieldEdit,
    },
    ShaderOp {
        tag_key: String,
        op: ShaderOp,
    },
    ShaderParamOp {
        tag_key: String,
        op: ShaderParamOp,
    },
    H2ShaderParamOp {
        tag_key: String,
        op: H2ShaderParamOp,
    },
    FunctionDraftColor {
        target: FunctionDraftColorTarget,
        argb: u32,
    },
    /// A colour in a string list's text.
    StringListOp {
        tag_key: String,
        op: StringListOp,
    },
}

impl MaterialColorPopup {
    /// What OK writes, picked as the popup stands: the live preview of a
    /// picker opened in the Material Editor shows exactly this.
    pub(in crate::app) fn draft_result(&self) -> Option<ColorPopupResult> {
        if self.string_list_colour.is_some() {
            return self.string_list_colour_ok();
        } else if let Some(target) = self.function_draft_color.clone() {
            let argb = ((target.original_alpha as u32) << 24)
                | ((float_channel_to_u8(self.red) as u32) << 16)
                | ((float_channel_to_u8(self.green) as u32) << 8)
                | float_channel_to_u8(self.blue) as u32;
            return self.function_color_result(target, argb);
        } else if let Some(field) = self.write_color_field.clone() {
            // Plain color value: emit the channel string the field
            // parser expects (RGB = "r, g, b", ARGB = "a, r, g, b").
            let input = if field.argb {
                format!(
                    "{}, {}, {}, {}",
                    self.alpha, self.red, self.green, self.blue
                )
            } else {
                format!("{}, {}, {}", self.red, self.green, self.blue)
            };
            return Some(ColorPopupResult::FieldEdit {
                tag_key: self.tag_key.clone(),
                edit: PendingFieldEdit {
                    path: field.path,
                    input,
                },
            });
        } else if let Some(path) = self.write_path.clone() {
            let hex = constant_color_function_hex(
                self.red,
                self.green,
                self.blue,
                self.alpha,
            );
            return Some(ColorPopupResult::FieldEdit {
                tag_key: self.tag_key.clone(),
                edit: PendingFieldEdit { path, input: hex },
            });
        } else if let Some(mut op) = self.create_shader_op.clone() {
            op.initial_function_hex = constant_color_function_hex(
                self.red,
                self.green,
                self.blue,
                self.alpha,
            );
            return Some(ColorPopupResult::ShaderOp {
                tag_key: self.tag_key.clone(),
                op,
            });
        } else if let Some(mut op) = self.create_shader_param_op.clone() {
            if let Some(animated) = op.animated_parameters.first_mut() {
                animated.initial_function_hex = constant_color_function_hex(
                    self.red,
                    self.green,
                    self.blue,
                    self.alpha,
                );
            }
            return Some(ColorPopupResult::ShaderParamOp {
                tag_key: self.tag_key.clone(),
                op,
            });
        } else if let Some(mut op) = self.create_h2_shader_param_op.clone() {
            match &mut op {
                H2ShaderParamOp::EditTemplateBackedValue { input, .. } => {
                    *input =
                        format!("{}, {}, {}", self.red, self.green, self.blue);
                }
                H2ShaderParamOp::EnsureAnimationProperty {
                    initial_function_data,
                    ..
                }
                | H2ShaderParamOp::EditFunctionData {
                    data: initial_function_data,
                    ..
                } => {
                    *initial_function_data = h2_constant_color_function_data(
                        self.red,
                        self.green,
                        self.blue,
                        self.alpha,
                        Some(initial_function_data.as_slice()),
                    );
                }
            }
            return Some(ColorPopupResult::H2ShaderParamOp {
                tag_key: self.tag_key.clone(),
                op,
            });
        }
        None
    }

    /// The picked channels, red, green, blue and alpha: what changes a draft.
    pub(in crate::app) fn channels(&self) -> [f32; 4] {
        [self.red, self.green, self.blue, self.alpha]
    }

    /// Whether anything other than the colour it opened with is picked: an
    /// unchanged picker has no draft to show.
    pub(in crate::app) fn picked_another(&self) -> bool {
        self.channels() != self.original_color
    }

    /// What OK writes: the draft, except for a colour that opened out of
    /// range and was left as it was, which writes nothing.
    pub(in crate::app) fn ok_result(&self) -> Option<ColorPopupResult> {
        if self.opened_out_of_range && !self.picked_another() {
            return None;
        }
        self.draft_result()
    }

    /// Pick `red`, `green` and `blue`, as dragging the picker would.
    #[cfg(test)]
    pub(in crate::app) fn pick_for_test(&mut self, red: f32, green: f32, blue: f32) {
        self.set_rgb_components(red, green, blue);
    }
}

/// What the color picker changed of its palette preferences this frame: the
/// host writes it back. Each part is `None` when unchanged.
#[derive(Debug, Default, PartialEq)]
pub(in crate::app) struct PaletteChange {
    /// The custom swatches, whole, when one was stored, loaded or cleared.
    pub(in crate::app) swatches: Option<Vec<Option<ColorPaletteSwatch>>>,
    /// The folder palettes load from and save to, when a load or save moved it.
    pub(in crate::app) last_dir: Option<Option<PathBuf>>,
}

/// The palette preferences as the picker reads them, and what it has changed:
/// they are copied only when something changes, not every frame.
struct PaletteEdit<'a> {
    swatches: &'a [Option<ColorPaletteSwatch>],
    last_dir: &'a Option<PathBuf>,
    change: PaletteChange,
}

impl PaletteEdit<'_> {
    /// The swatches as they stand, with this frame's change.
    fn swatches(&self) -> &[Option<ColorPaletteSwatch>] {
        self.change.swatches.as_deref().unwrap_or(self.swatches)
    }

    /// The swatches to change, copied (padded to every slot) the first time.
    fn swatches_mut(&mut self) -> &mut Vec<Option<ColorPaletteSwatch>> {
        let current = self.swatches;
        self.change.swatches.get_or_insert_with(|| {
            let mut swatches = current.to_vec();
            if swatches.len() < CUSTOM_COLOR_SWATCH_COUNT {
                swatches.resize(CUSTOM_COLOR_SWATCH_COUNT, None);
            }
            swatches
        })
    }

    /// The palette folder to change, copied the first time.
    fn last_dir_mut(&mut self) -> &mut Option<PathBuf> {
        let current = self.last_dir;
        self.change.last_dir.get_or_insert_with(|| current.clone())
    }

    fn into_change(self) -> Option<PaletteChange> {
        (self.change != PaletteChange::default()).then_some(self.change)
    }
}

/// Draw the color inspector / editor popup.
///
/// Returns a write result when the user clicks OK on an editable popup, and
/// what changed of the palette preferences (`custom_swatches`,
/// `palette_last_dir`), which the host writes back.
pub(in crate::app) fn draw_color_popup(
    ctx: &egui::Context,
    color_popup: &mut Option<MaterialColorPopup>,
    custom_swatches: &[Option<ColorPaletteSwatch>],
    palette_last_dir: &Option<PathBuf>,
) -> (Option<ColorPopupResult>, Option<PaletteChange>) {
    let mut palette = PaletteEdit { swatches: custom_swatches, last_dir: palette_last_dir, change: PaletteChange::default() };
    let Some(color) = color_popup.as_mut() else { return (None, None) };
    let mut close = false;
    let editable = color.write_path.is_some()
        || color.write_color_field.is_some()
        || color.create_shader_op.is_some()
        || color.create_shader_param_op.is_some()
        || color.create_h2_shader_param_op.is_some()
        || color.function_draft_color.is_some()
        || color.string_list_colour.is_some();
    let mut result: Option<ColorPopupResult> = None;
    let window_title = format!("Color Picker - {}", color.title);
    egui::Window::new("Color Picker")
        .constrain_to(window_work_area(ctx))
        .id(egui::Id::unique("material_color_picker"))
        .title_bar(false)
        .collapsible(false)
        .movable(true)
        .resizable(false)
        .default_size(window_size(ctx, if editable { Vec2::new(560.0, 480.0) } else { Vec2::new(440.0, 360.0) }, false))
        .show(ctx, |ui| {
            crate::app::search::draw_icon_window_header_without_close(
                ui,
                &window_title,
                ButtonIcon::ColorPicker,
            );
            ui.add_space(8.0);
            if editable {
                if let Some((slot, swatch)) = draw_color_picker_editor_over(ui, color, palette.swatches()) {
                    palette.swatches_mut()[slot] = Some(swatch);
                }
            } else {
                draw_color_picker_preview(ui, color);
            }
            if editable && draw_palette_feedback(ui, color) {
                *palette.swatches_mut() = vec![None; CUSTOM_COLOR_SWATCH_COUNT];
            }
            ui.add_space(10.0);
            popup_footer(ui, |ui| {
            ui.horizontal(|ui| {
                if editable {
                    draw_palette_file_buttons(ui, color, &mut palette);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if editable && icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked()
                    {
                        close = true;
                    }
                    if !editable && ui.button("Close").clicked() {
                        close = true;
                    }
                    if editable && icon_text_button(ui, ButtonIcon::Confirm, "OK", true).clicked() {
                        result = color.ok_result();
                        close = true;
                    }
                });
            });
            });
        });
    if editable && !close && color.show_save_palette_dialog {
        draw_save_palette_format_dialog(ctx, color, &mut palette);
    }
    if close {
        *color_popup = None;
    }
    (result, palette.into_change())
}

/// The picker's editor over a palette the caller owns: a swatch stored into
/// it (right-click) is written there.
pub(in crate::app) fn draw_color_picker_editor(
    ui: &mut Ui,
    color: &mut MaterialColorPopup,
    custom_swatches: &mut Vec<Option<ColorPaletteSwatch>>,
) {
    if let Some((slot, swatch)) = draw_color_picker_editor_over(ui, color, custom_swatches) {
        if custom_swatches.len() < CUSTOM_COLOR_SWATCH_COUNT {
            custom_swatches.resize(CUSTOM_COLOR_SWATCH_COUNT, None);
        }
        custom_swatches[slot] = Some(swatch);
    }
}

/// The picker's editor over `custom_swatches`, read only: the slot and swatch
/// a right-click stores, for the caller to write.
fn draw_color_picker_editor_over(
    ui: &mut Ui,
    color: &mut MaterialColorPopup,
    custom_swatches: &[Option<ColorPaletteSwatch>],
) -> Option<(usize, ColorPaletteSwatch)> {
    ui.add_space(10.0);
    let alpha_width = if color.alpha_available {
        COLOR_SLIDER_GAP + COLOR_SLIDER_WIDTH
    } else {
        0.0
    };
    let color_controls_width = 248.0 + COLOR_SLIDER_GAP + COLOR_SLIDER_WIDTH + alpha_width;
    let top_row_width = color_controls_width + 18.0 + COLOR_NUMERIC_PANEL_WIDTH;
    let left_padding = ((ui.available_width() - top_row_width) * 0.5).max(0.0);
    ui.horizontal_top(|ui| {
        ui.add_space(left_padding);
        ui.allocate_ui_with_layout(
            Vec2::new(color_controls_width, COLOR_TOP_ROW_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                draw_color_sv_square(ui, color);
                ui.add_space(COLOR_SLIDER_GAP);
                draw_color_hue_strip(ui, color);
                if color.alpha_available {
                    ui.add_space(COLOR_SLIDER_GAP);
                    draw_color_alpha_strip(ui, color);
                }
            },
        );
        ui.add_space(18.0);
        ui.allocate_ui_with_layout(
            Vec2::new(COLOR_NUMERIC_PANEL_WIDTH, COLOR_TOP_ROW_HEIGHT),
            egui::Layout::top_down(egui::Align::Min),
            |ui| draw_color_numeric_editor(ui, color),
        );
    });
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);
    let stored = ui.horizontal(|ui| {
        let stored = draw_custom_color_swatches(ui, color, custom_swatches);
        ui.add_space(6.0);
        let (divider, _) =
            ui.allocate_exact_size(Vec2::new(1.0, color_palette_grid_size().y), Sense::hover());
        ui.painter().vline(
            divider.center().x,
            divider.y_range(),
            Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
        );
        ui.add_space(6.0);
        draw_color_comparison(ui, color);
        stored
    }).inner;
    ui.add_space(6.0);
    ui.separator();
    stored
}

fn draw_color_comparison(ui: &mut Ui, color: &MaterialColorPopup) {
    let (container, response) =
        ui.allocate_exact_size(Vec2::new(84.0, color_palette_grid_size().y), Sense::hover());
    let font = TextStyle::Small.resolve(ui.style());
    let current_label =
        ui.painter()
            .layout_no_wrap("current".to_owned(), font.clone(), subtle_dark());
    let new_label = ui
        .painter()
        .layout_no_wrap("new".to_owned(), font, subtle_dark());
    const LABEL_GAP: f32 = 3.0;
    let content_height = current_label.size().y + LABEL_GAP + 56.0 + LABEL_GAP + new_label.size().y;
    let content_top = container.center().y - content_height * 0.5;
    let current_pos = egui::pos2(
        container.center().x - current_label.size().x * 0.5,
        content_top,
    );
    ui.painter()
        .galley(current_pos, current_label.clone(), subtle_dark());
    let rect = egui::Rect::from_min_size(
        egui::pos2(
            container.left(),
            current_pos.y + current_label.size().y + LABEL_GAP,
        ),
        Vec2::new(84.0, 56.0),
    );
    let current_rect = egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.center().y));
    let new_rect = egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.center().y), rect.max);
    if color.alpha_available {
        paint_alpha_checkerboard(ui.painter(), rect);
    }
    ui.painter()
        .rect_filled(current_rect, 0.0, color.original_color32());
    ui.painter().rect_filled(new_rect, 0.0, color.color32());
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.center().y),
            egui::pos2(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0_f32, material_editor_input_edge()),
    );
    ui.painter().rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0_f32, material_editor_input_edge()),
        egui::StrokeKind::Middle,
    );
    ui.painter().galley(
        egui::pos2(
            container.center().x - new_label.size().x * 0.5,
            rect.bottom() + LABEL_GAP,
        ),
        new_label,
        subtle_dark(),
    );
    response.on_hover_cursor(egui::CursorIcon::Default);
}

fn paint_sv_gradient(painter: &egui::Painter, rect: egui::Rect, hue: f32) {
    const STEPS: usize = 64;
    let mut mesh = egui::Mesh::default();
    mesh.reserve_vertices((STEPS + 1) * (STEPS + 1));
    mesh.reserve_triangles(STEPS * STEPS * 2);
    for y in 0..=STEPS {
        let brightness = 1.0 - y as f32 / STEPS as f32;
        for x in 0..=STEPS {
            let saturation = x as f32 / STEPS as f32;
            let (red, green, blue) = hsb_to_rgb(hue, saturation, brightness);
            mesh.colored_vertex(
                egui::pos2(
                    egui::lerp(rect.left()..=rect.right(), saturation),
                    egui::lerp(rect.top()..=rect.bottom(), y as f32 / STEPS as f32),
                ),
                Color32::from_rgb(
                    float_channel_to_u8(red),
                    float_channel_to_u8(green),
                    float_channel_to_u8(blue),
                ),
            );
        }
    }
    let stride = (STEPS + 1) as u32;
    for y in 0..STEPS as u32 {
        for x in 0..STEPS as u32 {
            let top_left = y * stride + x;
            let top_right = top_left + 1;
            let bottom_left = top_left + stride;
            let bottom_right = bottom_left + 1;
            mesh.add_triangle(top_left, top_right, bottom_right);
            mesh.add_triangle(top_left, bottom_right, bottom_left);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn paint_hue_gradient(painter: &egui::Painter, rect: egui::Rect) {
    const STEPS: usize = 128;
    let mut mesh = egui::Mesh::default();
    mesh.reserve_vertices((STEPS + 1) * 2);
    mesh.reserve_triangles(STEPS * 2);
    for step in 0..=STEPS {
        let position = step as f32 / STEPS as f32;
        let (red, green, blue) = hsb_to_rgb(1.0 - position, 1.0, 1.0);
        let color = Color32::from_rgb(
            float_channel_to_u8(red),
            float_channel_to_u8(green),
            float_channel_to_u8(blue),
        );
        let y = egui::lerp(rect.top()..=rect.bottom(), position);
        mesh.colored_vertex(egui::pos2(rect.left(), y), color);
        mesh.colored_vertex(egui::pos2(rect.right(), y), color);
    }
    for step in 0..STEPS as u32 {
        let top_left = step * 2;
        let top_right = top_left + 1;
        let bottom_left = top_left + 2;
        let bottom_right = top_left + 3;
        mesh.add_triangle(top_left, top_right, bottom_right);
        mesh.add_triangle(top_left, bottom_right, bottom_left);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn paint_alpha_gradient(painter: &egui::Painter, rect: egui::Rect) {
    const STEPS: usize = 64;
    let mut mesh = egui::Mesh::default();
    mesh.reserve_vertices((STEPS + 1) * 2);
    mesh.reserve_triangles(STEPS * 2);
    for step in 0..=STEPS {
        let position = step as f32 / STEPS as f32;
        let opacity = float_channel_to_u8(1.0 - position);
        let color = Color32::from_white_alpha(opacity);
        let y = egui::lerp(rect.top()..=rect.bottom(), position);
        mesh.colored_vertex(egui::pos2(rect.left(), y), color);
        mesh.colored_vertex(egui::pos2(rect.right(), y), color);
    }
    for step in 0..STEPS as u32 {
        let top_left = step * 2;
        let top_right = top_left + 1;
        let bottom_left = top_left + 2;
        let bottom_right = top_left + 3;
        mesh.add_triangle(top_left, top_right, bottom_right);
        mesh.add_triangle(top_left, bottom_right, bottom_left);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn paint_color_slider_marker(painter: &egui::Painter, strip: egui::Rect, y: f32, fill: Color32) {
    let outer = egui::Rect::from_center_size(
        egui::pos2(strip.center().x, y),
        Vec2::new(strip.width() + 8.0, 6.0),
    );
    painter.rect_filled(outer, 0.0, Color32::BLACK);
    painter.rect_filled(outer.shrink(1.0), 0.0, Color32::WHITE);
    painter.rect_filled(outer.shrink(2.0), 0.0, fill);
}

pub(in crate::app) fn draw_color_sv_square(ui: &mut Ui, color: &mut MaterialColorPopup) {
    draw_color_sv_square_with_editable(ui, color, true);
}

fn draw_color_sv_square_with_editable(ui: &mut Ui, color: &mut MaterialColorPopup, editable: bool) {
    let size = Vec2::new(248.0, 268.0);
    let (rect, response) = ui.allocate_exact_size(
        size,
        if editable {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        },
    );
    paint_sv_gradient(ui.painter(), rect, color.hue as f32 / 255.0);
    ui.painter().rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0_f32, material_editor_input_edge()),
        egui::StrokeKind::Middle,
    );
    let cursor = egui::pos2(
        egui::lerp(rect.left()..=rect.right(), color.saturation as f32 / 255.0),
        egui::lerp(rect.bottom()..=rect.top(), color.brightness as f32 / 255.0),
    );
    let selected = Color32::from_rgb(
        float_channel_to_u8(color.red),
        float_channel_to_u8(color.green),
        float_channel_to_u8(color.blue),
    );
    ui.painter().circle_filled(cursor, 4.0, selected);
    ui.painter()
        .circle_stroke(cursor, 6.0, Stroke::new(1.0_f32, Color32::BLACK));
    ui.painter()
        .circle_stroke(cursor, 5.0, Stroke::new(1.0_f32, Color32::WHITE));
    if editable && (response.dragged() || response.clicked())
        && let Some(pos) = response.interact_pointer_pos() {
            let sat = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            let bri = (1.0 - (pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
            color.saturation = float_channel_to_u8(sat);
            color.brightness = float_channel_to_u8(bri);
            color.update_rgb_from_hsb();
        }
}

pub(in crate::app) fn draw_color_hue_strip(ui: &mut Ui, color: &mut MaterialColorPopup) {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(COLOR_SLIDER_WIDTH, 268.0),
        Sense::click_and_drag(),
    );
    paint_hue_gradient(ui.painter(), rect);
    ui.painter().rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0_f32, material_editor_input_edge()),
        egui::StrokeKind::Middle,
    );
    let marker_y = egui::lerp(rect.bottom()..=rect.top(), color.hue as f32 / 255.0);
    let (red, green, blue) = hsb_to_rgb(color.hue as f32 / 255.0, 1.0, 1.0);
    paint_color_slider_marker(
        ui.painter(),
        rect,
        marker_y,
        Color32::from_rgb(
            float_channel_to_u8(red),
            float_channel_to_u8(green),
            float_channel_to_u8(blue),
        ),
    );
    if (response.dragged() || response.clicked())
        && let Some(pos) = response.interact_pointer_pos() {
            let hue = (1.0 - (pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
            color.hue = float_channel_to_u8(hue);
            color.update_rgb_from_hsb();
        }
}

pub(in crate::app) fn draw_color_alpha_strip(ui: &mut Ui, color: &mut MaterialColorPopup) {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(COLOR_SLIDER_WIDTH, 268.0),
        Sense::click_and_drag(),
    );
    paint_alpha_checkerboard(ui.painter(), rect);
    paint_alpha_gradient(ui.painter(), rect);
    ui.painter().rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0_f32, material_editor_input_edge()),
        egui::StrokeKind::Middle,
    );
    let marker_y = egui::lerp(rect.bottom()..=rect.top(), color.alpha);
    let alpha = float_channel_to_u8(color.alpha);
    paint_color_slider_marker(ui.painter(), rect, marker_y, Color32::from_gray(alpha));
    if (response.dragged() || response.clicked())
        && let Some(pos) = response.interact_pointer_pos() {
            color.alpha = (1.0 - (pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        }
}

fn draw_color_numeric_headers(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.add_sized(
            Vec2::new(COLOR_ROW_LABEL_WIDTH, COLOR_ROW_HEIGHT),
            egui::Label::new(""),
        );
        ui.add_sized(
            Vec2::new(48.0, 20.0),
            egui::Label::new(RichText::new("Xenon").color(text_dark()).small())
                .halign(egui::Align::Center),
        )
        .on_hover_cursor(egui::CursorIcon::Default);
        ui.add_sized(
            Vec2::new(54.0, 20.0),
            egui::Label::new(RichText::new("PC").color(text_dark()).small())
                .halign(egui::Align::Center),
        )
        .on_hover_cursor(egui::CursorIcon::Default);
    });
}

pub(in crate::app) fn draw_color_numeric_editor(ui: &mut Ui, color: &mut MaterialColorPopup) {
    let (h, s, b) = (color.hue, color.saturation, color.brightness);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        draw_color_numeric_headers(ui);
        // Hue, saturation and brightness are held as bytes, so their float
        // column lands on the byte grid.
        let (mut h_pc, mut s_pc, mut b_pc) = (byte_to_float(h), byte_to_float(s), byte_to_float(b));
        let h_changed = draw_color_channel_edit_row(ui, "H:", &mut h_pc);
        let s_changed = draw_color_channel_edit_row(ui, "S:", &mut s_pc);
        let b_changed = draw_color_channel_edit_row(ui, "B:", &mut b_pc);
        if h_changed || s_changed || b_changed {
            color.hue = float_channel_to_u8(h_pc);
            color.saturation = float_channel_to_u8(s_pc);
            color.brightness = float_channel_to_u8(b_pc);
            color.update_rgb_from_hsb();
        }

        ui.separator();
        let (mut r, mut g, mut blue, mut a) = (color.red, color.green, color.blue, color.alpha);
        if draw_color_channel_edit_row(ui, "R:", &mut r) {
            color.set_rgb_from_rows(r, color.green, color.blue);
        }
        if draw_color_channel_edit_row(ui, "G:", &mut g) {
            color.set_rgb_from_rows(color.red, g, color.blue);
        }
        if draw_color_channel_edit_row(ui, "B:", &mut blue) {
            color.set_rgb_from_rows(color.red, color.green, blue);
        }
        if color.alpha_available && draw_color_channel_edit_row(ui, "A:", &mut a) {
            color.alpha = a;
        }

        ui.separator();
        draw_color_hex_rows(ui, color);
    });
}

/// One channel's row: a 0-255 box and a float box. The byte box sets the
/// channel to that byte's float; the float box sets it exactly, so a real
/// colour field can hold a value off the 1/255 grid.
pub(in crate::app) fn draw_color_channel_edit_row(
    ui: &mut Ui,
    label: &str,
    channel: &mut f32,
) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        draw_color_row_label(ui, label);
        let mut v = i32::from(float_channel_to_u8(*channel));
        let changed = ui
            .add_sized(
                Vec2::new(48.0, 20.0),
                egui::DragValue::new(&mut v).range(0..=255).speed(1.0),
            )
            .changed();
        if changed {
            *channel = byte_to_float(v.clamp(0, 255) as u8);
        }
        let mut pc_value = *channel;
        let pc_changed = ui
            .add_sized(
                Vec2::new(54.0, 20.0),
                egui::DragValue::new(&mut pc_value)
                    .range(0.0..=1.0)
                    .speed(0.01),
            )
            .changed();
        if pc_changed {
            *channel = pc_value.clamp(0.0, 1.0);
        }
        changed || pc_changed
    })
    .inner
}

fn draw_color_row_label(ui: &mut Ui, label: &str) {
    ui.add_sized(
        Vec2::new(COLOR_ROW_LABEL_WIDTH, COLOR_ROW_HEIGHT),
        egui::Label::new(RichText::new(label).color(text_dark()).strong()).halign(egui::Align::Max),
    )
    .on_hover_cursor(egui::CursorIcon::Default);
}

const COLOR_ROW_LABEL_WIDTH: f32 = 48.0;
const COLOR_ROW_HEIGHT: f32 = BUTTON_HEIGHT;
const COLOR_COMBINED_FIELD_WIDTH: f32 = 108.0;
const COLOR_NUMERIC_PANEL_WIDTH: f32 = COLOR_ROW_LABEL_WIDTH + 6.0 + 48.0 + 6.0 + 54.0;
const COLOR_TOP_ROW_HEIGHT: f32 = 300.0;
const COLOR_SLIDER_WIDTH: f32 = 22.0;
const COLOR_SLIDER_GAP: f32 = 12.0;
const COLOR_PALETTE_COLUMNS: usize = 16;
const COLOR_SWATCH_SIZE: f32 = 24.0;
const COLOR_SWATCH_GAP: f32 = 4.0;

fn color_palette_grid_size() -> Vec2 {
    let rows = CUSTOM_COLOR_SWATCH_COUNT.div_ceil(COLOR_PALETTE_COLUMNS);
    Vec2::new(
        COLOR_PALETTE_COLUMNS as f32 * COLOR_SWATCH_SIZE
            + (COLOR_PALETTE_COLUMNS - 1) as f32 * COLOR_SWATCH_GAP,
        rows as f32 * COLOR_SWATCH_SIZE + (rows - 1) as f32 * COLOR_SWATCH_GAP,
    )
}

/// The custom swatch grid; a slot short of the full count draws empty. The
/// slot and swatch a right-click stores the current colour as, for the
/// caller to write.
pub(in crate::app) fn draw_custom_color_swatches(
    ui: &mut Ui,
    color: &mut MaterialColorPopup,
    custom_swatches: &[Option<ColorPaletteSwatch>],
) -> Option<(usize, ColorPaletteSwatch)> {
    let size = color_palette_grid_size();
    let (palette_rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let mut stored = None;
    for index in 0..CUSTOM_COLOR_SWATCH_COUNT {
        let swatch = custom_swatches.get(index).and_then(Option::as_ref);
        let column = index % COLOR_PALETTE_COLUMNS;
        let row = index / COLOR_PALETTE_COLUMNS;
        let min = palette_rect.min
            + Vec2::new(
                column as f32 * (COLOR_SWATCH_SIZE + COLOR_SWATCH_GAP),
                row as f32 * (COLOR_SWATCH_SIZE + COLOR_SWATCH_GAP),
            );
        let rect = egui::Rect::from_min_size(min, Vec2::splat(COLOR_SWATCH_SIZE));
        let response = ui.interact(
            rect,
            ui.scope_id().with(("material_color_palette_swatch", index)),
            Sense::click(),
        );
        match swatch {
            Some(swatch) => {
                let [r, g, b, a] = swatch.rgba;
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(r, g, b, a));
                if response.clicked() {
                    color.set_rgba_bytes(r, g, b, a);
                }
            }
            None => draw_empty_custom_swatch(ui, rect),
        }
        ui.painter().rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0_f32, material_editor_input_edge()),
            egui::StrokeKind::Middle,
        );
        let instructions = "Left-click to apply. Right-click to save the current colour here.";
        let response = if let Some(name) = swatch.and_then(|swatch| swatch.name.as_deref()) {
            response.on_hover_text(format!("{name}\n{instructions}"))
        } else {
            response.on_hover_text(instructions)
        };
        if response.secondary_clicked() {
            stored = Some((
                index,
                ColorPaletteSwatch::unnamed([
                    float_channel_to_u8(color.red),
                    float_channel_to_u8(color.green),
                    float_channel_to_u8(color.blue),
                    float_channel_to_u8(color.alpha),
                ]),
            ));
        }
    }
    stored
}

fn draw_palette_file_buttons(ui: &mut Ui, color: &mut MaterialColorPopup, palette: &mut PaletteEdit<'_>) {
    if ui
        .add(egui::Button::new("Load Palette...").min_size(Vec2::new(0.0, BUTTON_HEIGHT)))
        .clicked()
    {
        match load_custom_palette(palette.last_dir_mut()) {
            Ok(Some(swatches)) => {
                *palette.swatches_mut() = swatches;
                color.palette_status = Some("Loaded palette".to_owned());
                color.confirm_clear_palette = false;
            }
            Ok(None) => {}
            Err(error) => color.palette_status = Some(error),
        }
    }
    if icon_text_button(ui, ButtonIcon::Save, "Save Palette...", true).clicked() {
        color.show_save_palette_dialog = true;
    }
    if ui
        .add(egui::Button::new("Clear Palette").min_size(Vec2::new(0.0, BUTTON_HEIGHT)))
        .clicked()
    {
        color.confirm_clear_palette = true;
    }
}

fn draw_save_palette_format_dialog(ctx: &egui::Context, color: &mut MaterialColorPopup, palette: &mut PaletteEdit<'_>) {
    let mut open = true;
    egui::Window::new("Save Palette Format")
        .id(egui::Id::unique("save_palette_format_dialog"))
        .title_bar(false)
        .collapsible(false)
        .movable(true)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(window_size(ctx, Vec2::new(420.0, 225.0), false))
        .show(ctx, |ui| {
            crate::app::search::draw_icon_window_header(
                ui,
                "Save Palette",
                ButtonIcon::Save,
                &mut open,
            );
            ui.add_space(6.0);
            ui.label(RichText::new("Choose a palette format:").color(text_dark()));
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new("Baboon Palette...")
                            .min_size(Vec2::new(132.0, BUTTON_HEIGHT)),
                    )
                    .clicked()
                {
                    match {
                        let swatches = palette.swatches().to_vec();
                        save_custom_palette(&swatches, palette.last_dir_mut())
                    } {
                        Ok(Some(path)) => {
                            color.palette_status =
                                Some(format!("Saved palette: {}", path.display()));
                            open = false;
                        }
                        Ok(None) => {}
                        Err(error) => color.palette_status = Some(error),
                    }
                }
                ui.add_sized(
                    Vec2::new(245.0, 36.0),
                    egui::Label::new(
                        RichText::new(
                            "Native format; preserves RGBA transparency, names, and all 64 slots.",
                        )
                        .color(subtle_dark())
                        .small(),
                    )
                    .wrap(),
                );
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new("Halo 3 .txt...")
                            .min_size(Vec2::new(132.0, BUTTON_HEIGHT)),
                    )
                    .clicked()
                {
                    match {
                        let swatches = palette.swatches().to_vec();
                        save_halo3_palette(&swatches, palette.last_dir_mut())
                    } {
                        Ok(Some(path)) => {
                            color.palette_status = Some(format!(
                                "Saved Halo 3 RGB palette: {}",
                                path.display()
                            ));
                            open = false;
                        }
                        Ok(None) => {}
                        Err(error) => color.palette_status = Some(error),
                    }
                }
                ui.add_sized(
                    Vec2::new(245.0, 36.0),
                    egui::Label::new(
                        RichText::new(
                            "Halo 3-compatible RGB format; preserves names but does not store alpha.",
                        )
                        .color(subtle_dark())
                        .small(),
                    )
                    .wrap(),
                );
            });

            ui.add_space(8.0);
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked() {
                    open = false;
                }
            });
        });
    if !open {
        color.show_save_palette_dialog = false;
    }
}

/// The palette's confirm-clear row and status line; whether Clear was
/// confirmed, for the caller to clear the swatches.
fn draw_palette_feedback(ui: &mut Ui, color: &mut MaterialColorPopup) -> bool {
    let mut cleared = false;
    if color.confirm_clear_palette {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Clear all custom swatches?").color(text_dark()));
            if ui.small_button("Clear").clicked() {
                cleared = true;
                color.palette_status = Some("Cleared palette".to_owned());
                color.confirm_clear_palette = false;
            }
            if ui.small_button("Cancel").clicked() {
                color.confirm_clear_palette = false;
            }
        });
    }
    if let Some(status) = color.palette_status.as_deref() {
        ui.small(RichText::new(status).color(subtle_dark()));
    }
    cleared
}

pub(in crate::app) fn save_custom_palette(
    custom_swatches: &[Option<ColorPaletteSwatch>],
    palette_last_dir: &mut Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    let start_dir = palette_start_dir(palette_last_dir);
    let Some(path) = rfd::FileDialog::new()
        .set_title("Save Baboon Palette")
        .add_filter("Baboon Palette", &["baboon_palette"])
        .set_directory(start_dir)
        .set_file_name("palette.baboon_palette")
        .save_file()
    else {
        return Ok(None);
    };
    let path = with_extension_appended(path, "baboon_palette");
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.trim().is_empty())
        .unwrap_or("Untitled");
    let text = encode_baboon_palette(name, custom_swatches);
    crate::core::fs_atomic::write_atomic(&path, text.as_bytes()).map_err(|error| format!("Could not save palette: {error}"))?;
    if let Some(parent) = path.parent() {
        *palette_last_dir = Some(parent.to_path_buf());
    }
    Ok(Some(path))
}

/// The path a palette saver writes: the one the dialog returned, with
/// `extension` added after any other it has rather than in its place. The
/// dialog confirmed overwriting the name the user typed; replacing the
/// extension would write over a different file without asking.
fn with_extension_appended(path: PathBuf, extension: &str) -> PathBuf {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(extension)) {
        return path;
    }
    let mut name = path.file_name().map(std::ffi::OsStr::to_os_string).unwrap_or_default();
    name.push(".");
    name.push(extension);
    path.with_file_name(name)
}

pub(in crate::app) fn save_halo3_palette(
    custom_swatches: &[Option<ColorPaletteSwatch>],
    palette_last_dir: &mut Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    let start_dir = palette_start_dir(palette_last_dir);
    let Some(path) = rfd::FileDialog::new()
        .set_title("Save Halo 3 Color Preferences")
        .add_filter("Halo 3 Color Preferences", &["txt"])
        .set_directory(start_dir)
        .set_file_name("color_preferences.txt")
        .save_file()
    else {
        return Ok(None);
    };
    let path = with_extension_appended(path, "txt");
    crate::core::fs_atomic::write_atomic(&path, encode_halo3_color_preferences(custom_swatches).as_bytes())
        .map_err(|error| format!("Could not save Halo 3 palette: {error}"))?;
    if let Some(parent) = path.parent() {
        *palette_last_dir = Some(parent.to_path_buf());
    }
    Ok(Some(path))
}

pub(in crate::app) fn load_custom_palette(
    palette_last_dir: &mut Option<PathBuf>,
) -> Result<Option<Vec<Option<ColorPaletteSwatch>>>, String> {
    let start_dir = palette_start_dir(palette_last_dir);
    let Some(path) = rfd::FileDialog::new()
        .set_title("Load Color Palette")
        .add_filter("Color Palettes", &["baboon_palette", "txt"])
        .add_filter("Baboon Palette", &["baboon_palette"])
        .add_filter("Halo 3 Color Preferences", &["txt"])
        .set_directory(start_dir)
        .pick_file()
    else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("Could not load palette: {error}"))?;
    let swatches = decode_color_palette(&text)?;
    if let Some(parent) = path.parent() {
        *palette_last_dir = Some(parent.to_path_buf());
    }
    Ok(Some(swatches))
}

pub(in crate::app) fn encode_baboon_palette(
    name: &str,
    swatches: &[Option<ColorPaletteSwatch>],
) -> String {
    let mut out = String::new();
    out.push_str("# Baboon Colour Palette\n");
    out.push_str("# Name: ");
    out.push_str(if name.trim().is_empty() {
        "Untitled"
    } else {
        name.trim()
    });
    out.push('\n');
    for index in 0..CUSTOM_COLOR_SWATCH_COUNT {
        match swatches.get(index).and_then(Option::as_ref) {
            Some(swatch) => {
                out.push_str(&swatch.rgba_hex());
                if let Some(name) = swatch.name.as_deref() {
                    out.push('\t');
                    out.push_str(&name.replace(['\r', '\n', '\t'], " "));
                }
                out.push('\n');
            }
            None => out.push_str("#empty\n"),
        }
    }
    out
}

pub(in crate::app) fn encode_halo3_color_preferences(
    swatches: &[Option<ColorPaletteSwatch>],
) -> String {
    let mut out = String::new();
    for (slot, swatch) in swatches.iter().take(CUSTOM_COLOR_SWATCH_COUNT).enumerate() {
        let Some(swatch) = swatch else {
            continue;
        };
        let [red, green, blue, _alpha] = swatch.rgba;
        let name = swatch
            .name
            .as_deref()
            .unwrap_or("")
            .replace(['\r', '\n'], " ");
        let _ = write!(out, "{slot},{red},{green},{blue},{name}\r\n");
    }
    out
}

pub(in crate::app) fn default_color_swatches() -> Vec<Option<ColorPaletteSwatch>> {
    decode_baboon_palette(include_root_str!("assets/default.baboon_palette"))
        .expect("the bundled Baboon palette must be valid")
}

pub(in crate::app) fn decode_color_palette(
    text: &str,
) -> Result<Vec<Option<ColorPaletteSwatch>>, String> {
    // Windows editors often save UTF-8 with a byte order mark, which `trim`
    // keeps (it is not white space). Taken off once here, before the format
    // is told from the first line, so both formats load such a file.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let first = text.lines().map(str::trim).find(|line| !line.is_empty());
    if first.is_some_and(|line| line.starts_with('#')) {
        decode_baboon_palette(text)
    } else {
        decode_halo3_color_preferences(text)
    }
}

pub(in crate::app) fn decode_baboon_palette(
    text: &str,
) -> Result<Vec<Option<ColorPaletteSwatch>>, String> {
    let mut swatches = Vec::with_capacity(CUSTOM_COLOR_SWATCH_COUNT);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("# Baboon Colour Palette")
            || trimmed.starts_with("# Name:")
        {
            continue;
        }
        if trimmed.eq_ignore_ascii_case("#empty") {
            swatches.push(None);
        } else if let Some((color, name)) = parse_baboon_palette_entry(trimmed) {
            swatches.push(Some(ColorPaletteSwatch::named(color, name)));
        } else if trimmed == "#" || trimmed.starts_with("# ") {
            // A comment is `#` and a space; anything else after a `#` was
            // meant as a color (`#FF8000`, say), and skipping it would move
            // every later swatch up a slot.
            continue;
        } else {
            return Err(format!("Invalid palette entry: {trimmed}"));
        }
        if swatches.len() >= CUSTOM_COLOR_SWATCH_COUNT {
            break;
        }
    }
    swatches.resize(CUSTOM_COLOR_SWATCH_COUNT, None);
    Ok(swatches)
}

fn parse_baboon_palette_entry(text: &str) -> Option<([u8; 4], &str)> {
    let (color, name) = text.split_once('\t').unwrap_or((text, ""));
    Some((ColorPaletteSwatch::parse_rgba_hex(color)?, name))
}

pub(in crate::app) fn decode_halo3_color_preferences(
    text: &str,
) -> Result<Vec<Option<ColorPaletteSwatch>>, String> {
    let mut swatches = vec![None; CUSTOM_COLOR_SWATCH_COUNT];
    let mut found = false;
    for (line_number, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut fields = trimmed.splitn(5, ',');
        let invalid = || {
            format!(
                "Invalid Halo 3 palette entry on line {}: {trimmed}",
                line_number + 1
            )
        };
        let slot = fields
            .next()
            .and_then(|value| {
                value.trim().parse::<usize>().ok()
            })
            .ok_or_else(invalid)?;
        let red = fields
            .next()
            .and_then(|value| value.trim().parse::<u8>().ok())
            .ok_or_else(invalid)?;
        let green = fields
            .next()
            .and_then(|value| value.trim().parse::<u8>().ok())
            .ok_or_else(invalid)?;
        let blue = fields
            .next()
            .and_then(|value| value.trim().parse::<u8>().ok())
            .ok_or_else(invalid)?;
        let name = fields.next().ok_or_else(invalid)?;
        if slot >= CUSTOM_COLOR_SWATCH_COUNT {
            return Err(format!(
                "Halo 3 palette slot {slot} on line {} is outside 0-{}",
                line_number + 1,
                CUSTOM_COLOR_SWATCH_COUNT - 1
            ));
        }
        swatches[slot] = Some(ColorPaletteSwatch::named([red, green, blue, 255], name));
        found = true;
    }
    found
        .then_some(swatches)
        .ok_or_else(|| "The Halo 3 palette is empty".to_owned())
}

/// Where a palette's open or save dialog starts: the folder last used, else
/// the user's Documents folder as the platform names it (a localized one
/// included), else the working folder.
fn palette_start_dir(last: &Option<PathBuf>) -> PathBuf {
    last.clone()
        .or_else(|| {
            directories::UserDirs::new()
                .and_then(|dirs| dirs.document_dir().map(std::path::Path::to_path_buf))
                .filter(|path| path.is_dir())
        })
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn draw_empty_custom_swatch(ui: &mut Ui, rect: egui::Rect) {
    ui.painter()
        .rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
    let stroke = Stroke::new(1.0_f32, subtle_dark());
    ui.painter()
        .line_segment([rect.left_top(), rect.right_bottom()], stroke);
    ui.painter()
        .line_segment([rect.right_top(), rect.left_bottom()], stroke);
}

fn current_pc_hex(color: &MaterialColorPopup) -> String {
    format!(
        "sc#{}, {}, {}, {}",
        format_pc_float(color.alpha),
        format_pc_float(color.red),
        format_pc_float(color.green),
        format_pc_float(color.blue)
    )
}

pub(in crate::app) fn draw_color_hex_rows(ui: &mut Ui, color: &mut MaterialColorPopup) {
    let current_hex = format_rgb_hex(color.red, color.green, color.blue);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        draw_color_row_label(ui, "Hex:");
        let response = ui.add_sized(
            Vec2::new(COLOR_COMBINED_FIELD_WIDTH, COLOR_ROW_HEIGHT),
            singleline_text_edit_with_error(&mut color.hex_input, color.hex_error.is_some())
                .hint_text(placeholder_text("#RRGGBB"))
                .vertical_align(egui::Align::Center)
                .desired_width(COLOR_COMBINED_FIELD_WIDTH),
        );
        if response.changed()
            && let Ok([r, g, b]) = parse_rgb_hex(&color.hex_input)
        {
            color.set_rgb_components(byte_to_float(r), byte_to_float(g), byte_to_float(b));
            color.hex_error = None;
        }
        let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter));
        if lost_focus_once(&response) || (response.has_focus() && enter_pressed) {
            match parse_rgb_hex(&color.hex_input) {
                Ok([r, g, b]) => color.set_rgb_bytes(r, g, b),
                Err(error) => color.hex_error = Some(error),
            }
        }
        if !response.has_focus() && color.hex_error.is_none() && color.hex_input != current_hex {
            color.hex_input = current_hex;
        }
    });

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        draw_color_row_label(ui, "PC Hex:");
        let pc_hex = current_pc_hex(color);
        let response = ui.add_sized(
            Vec2::new(COLOR_COMBINED_FIELD_WIDTH, COLOR_ROW_HEIGHT),
            egui::Button::new(
                RichText::new(truncate_for_cell(
                    &pc_hex,
                    COLOR_COMBINED_FIELD_WIDTH - 12.0,
                ))
                .monospace()
                .small(),
            ),
        );
        if response.clicked() {
            ui.copy_text(pc_hex.clone());
        }
        response.on_hover_text(format!("{pc_hex}\nClick to copy PC Hex"));
    });
    if let Some(error) = color.hex_error.as_deref() {
        ui.small(RichText::new(error).color(invalid_value_text()));
    }
}

pub(in crate::app) fn hsb_to_rgb(h: f32, s: f32, b: f32) -> (f32, f32, f32) {
    let h = (h.fract() * 6.0).clamp(0.0, 5.999);
    let i = h.floor() as i32;
    let f = h - i as f32;
    let p = b * (1.0 - s);
    let q = b * (1.0 - s * f);
    let t = b * (1.0 - s * (1.0 - f));
    match i {
        0 => (b, t, p),
        1 => (q, b, p),
        2 => (p, b, t),
        3 => (p, q, b),
        4 => (t, p, b),
        _ => (b, p, q),
    }
}

fn draw_color_picker_preview(ui: &mut Ui, color: &mut MaterialColorPopup) {
    ui.add_space(10.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(248.0, COLOR_TOP_ROW_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Min),
            |ui| draw_color_sv_square_with_editable(ui, color, false),
        );
        ui.add_space(18.0);
        ui.allocate_ui_with_layout(
            Vec2::new(COLOR_NUMERIC_PANEL_WIDTH, COLOR_TOP_ROW_HEIGHT),
            egui::Layout::top_down(egui::Align::Min),
            |ui| draw_color_channel_table(ui, color),
        );
    });
    ui.add_space(6.0);
    ui.separator();
}

pub(in crate::app) fn draw_color_channel_table(ui: &mut Ui, color: &MaterialColorPopup) {
    let (hue, saturation, brightness) = rgb_to_hsb_255(color.red, color.green, color.blue);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        draw_color_numeric_headers(ui);
        draw_color_channel_row(ui, "H:", hue, byte_to_float(hue));
        draw_color_channel_row(ui, "S:", saturation, byte_to_float(saturation));
        draw_color_channel_row(ui, "B:", brightness, byte_to_float(brightness));
        ui.separator();
        draw_color_channel_row(ui, "R:", float_channel_to_u8(color.red), color.red);
        draw_color_channel_row(ui, "G:", float_channel_to_u8(color.green), color.green);
        draw_color_channel_row(ui, "B:", float_channel_to_u8(color.blue), color.blue);
        if color.alpha_available {
            draw_color_channel_row(ui, "A:", float_channel_to_u8(color.alpha), color.alpha);
        }
        ui.separator();
        for (label, value) in [
            ("Hex:", format_rgb_hex(color.red, color.green, color.blue)),
            ("PC Hex:", current_pc_hex(color)),
        ] {
            ui.horizontal(|ui| {
                draw_color_row_label(ui, label);
                draw_copy_text(ui, &value, COLOR_COMBINED_FIELD_WIDTH);
            });
        }
    });
}

pub(in crate::app) fn draw_color_channel_row(
    ui: &mut Ui,
    label: &str,
    channel_255: u8,
    channel_float: f32,
) {
    ui.horizontal(|ui| {
        draw_color_row_label(ui, label);
        draw_copy_text(ui, &channel_255.to_string(), 48.0);
        draw_copy_text(ui, &format_pc_float(channel_float), 54.0);
    });
}

pub(in crate::app) fn draw_copy_text(ui: &mut Ui, value: &str, width: f32) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, COLOR_ROW_HEIGHT), Sense::click());
    let visuals = ui.style().interact(&response);
    ui.painter()
        .rect_filled(rect, visuals.corner_radius, visuals.bg_fill);
    ui.painter().rect_stroke(
        rect,
        visuals.corner_radius,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.left_center() + Vec2::new(6.0, 0.0),
        Align2::LEFT_CENTER,
        truncate_for_cell(value, width - 10.0),
        egui::TextStyle::Monospace.resolve(ui.style()),
        text_dark(),
    );
    if response.clicked() {
        ui.copy_text(value.to_owned());
    }
    response.on_hover_text(format!("{value}\nClick to copy"))
}
pub(in crate::app) fn truncate_for_cell(text: &str, width: f32) -> String {
    let max_chars = (width / 7.0).floor().max(8.0) as usize;
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out = text
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect::<String>();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The picker reads the palette preferences in place: nothing is copied
    /// or reported until a swatch is stored, and then the whole palette is,
    /// padded to every slot.
    #[test]
    fn the_palette_is_copied_only_when_the_picker_changes_it() {
        let stored = vec![Some(ColorPaletteSwatch::unnamed([1, 2, 3, 255]))];
        let last_dir = Some(PathBuf::from("palettes"));
        let untouched = PaletteEdit { swatches: &stored, last_dir: &last_dir, change: PaletteChange::default() };
        assert_eq!(untouched.swatches(), stored.as_slice());
        assert_eq!(untouched.into_change(), None, "a quiet frame changes nothing");

        let mut edit = PaletteEdit { swatches: &stored, last_dir: &last_dir, change: PaletteChange::default() };
        edit.swatches_mut()[5] = Some(ColorPaletteSwatch::unnamed([9, 9, 9, 255]));
        assert_eq!(edit.swatches().len(), CUSTOM_COLOR_SWATCH_COUNT);
        assert_eq!(edit.swatches()[0], stored[0], "the stored swatches carry over");
        let change = edit.into_change().expect("a stored swatch is a change");
        assert_eq!(change.swatches.as_ref().map(Vec::len), Some(CUSTOM_COLOR_SWATCH_COUNT));
        assert_eq!(change.last_dir, None, "the folder did not move");

        let mut moved = PaletteEdit { swatches: &stored, last_dir: &last_dir, change: PaletteChange::default() };
        *moved.last_dir_mut() = Some(PathBuf::from("elsewhere"));
        assert_eq!(
            moved.into_change(),
            Some(PaletteChange { swatches: None, last_dir: Some(Some(PathBuf::from("elsewhere"))) })
        );
    }

    #[test]
    fn default_color_viewer_reuses_picker_layout_without_editing_the_color() {
        let ctx = egui::Context::default();
        let color = MaterialColorPopup::new("default color", 0.75, 0.25, 0.5, 0.5);
        let expected_pc_hex = current_pc_hex(&color);
        let mut popup = Some(color);
        let observed = std::cell::Cell::new([0.0; 4]);
        let mut frame = |events| {
            crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::splat(1000.0),
                    )),
                    ..Default::default()
                },
                |_| {
                    assert!(draw_color_popup(&ctx, &mut popup, &[], &None).0.is_none());
                    if let Some(color) = &popup {
                        observed.set([color.red, color.green, color.blue, color.alpha]);
                    }
                },
            )
        };
        frame(Vec::new());
        frame(Vec::new());
        let output = frame(Vec::new());
        for label in [
            "Xenon", "PC", "H:", "S:", "R:", "G:", "A:", "Hex:", "PC Hex:", "Close",
        ] {
            assert!(output.shapes.iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)
            ));
        }
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if matches!(text.galley.text(), "OK" | "Cancel"))));
        let square = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if (rect.rect.width() - 248.0).abs() < 0.1
                        && (rect.rect.height() - 268.0).abs() < 0.1 =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .unwrap();
        let pos = square.center();
        frame(vec![egui::Event::PointerMoved(pos)]);
        frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        let pos = square.left_bottom() + Vec2::new(10.0, -10.0);
        frame(vec![egui::Event::PointerMoved(pos)]);
        let output = frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(observed.get(), [0.75, 0.25, 0.5, 0.5]);
        let pc_hex = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("sc#") => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        frame(vec![egui::Event::PointerMoved(pc_hex)]);
        frame(vec![egui::Event::PointerButton {
            pos: pc_hex,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        let output = frame(vec![egui::Event::PointerButton {
            pos: pc_hex,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(
            crate::app::copied_text(&output.platform_output),
            expected_pc_hex
        );
        let close = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Close" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        frame(vec![egui::Event::PointerMoved(close)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos: close,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        drop(frame);
        assert!(popup.is_none());
    }

    /// A colour that opened out of 0..1 and was left alone writes nothing
    /// on OK, rather than its clamped channels; a picked colour still writes.
    #[test]
    fn ok_on_an_untouched_out_of_range_color_writes_nothing() {
        let mut popup = MaterialColorPopup::new("tint", 2.0, 0.5, 0.0, 1.0).with_write("a tag", "tint");
        assert!(popup.ok_result().is_none());
        popup.pick_for_test(0.25, 0.5, 0.0);
        assert!(popup.ok_result().is_some());
        assert_eq!(format_float_trimmed(2.5), "2.5");
        assert_eq!(format_pc_float(2.5), "1");
    }

    #[test]
    fn inline_blob_function_color_preserves_shape_and_writes_a_data_field() {
        let bytes = decode_hex(&constant_function_hex(1.0)).unwrap();
        let mut editor = TagFunctionEditor::from_function(TagFunction::parse(&bytes).unwrap());
        editor.set_master_type(EngineMasterType::Periodic).unwrap();
        editor.set_color_graph_type(ColorGraphType::TwoColor).unwrap();
        editor.set_color(0, 0xff112233).unwrap();
        editor.set_color(1, 0xff445566).unwrap();
        let params = editor.periodic_params(0);
        let popup = MaterialColorPopup::new("Function color", 0.0, 0.0, 0.0, 1.0)
            .with_function_draft_color(FunctionDraftColorTarget::Logical(1), 0xff)
            .with_inline_function_target("halo3_object", FunctionDataStorage::DataField("functions#21[0]/default function#5/data".to_owned()), editor.into_function());
        assert!(!popup.edits_function_draft());
        let result = popup.function_color_result(popup.function_draft_color.clone().unwrap(), 0xff00ff00).unwrap();
        let ColorPopupResult::FieldEdit { tag_key, edit } = result else { panic!("H3+ inline colors write a data field"); };
        assert_eq!(tag_key, "halo3_object");
        assert_eq!(edit.path, "functions#21[0]/default function#5/data");
        let function = TagFunction::parse(&decode_hex(&edit.input).unwrap()).unwrap();
        let editor = TagFunctionEditor::from_function(function);
        assert_eq!(editor.master_type(), EngineMasterType::Periodic);
        assert_eq!(editor.periodic_params(0), params);
        assert_eq!(editor.get_color(0), Some(0xff112233));
        assert_eq!(editor.get_color(1), Some(0xff00ff00));
    }

    #[test]
    fn inline_function_color_preserves_the_graph_and_writes_to_the_tag() {
        let mut editor = TagFunctionEditor::from_function(h2_tag_function(&h2_constant_color_function_data(1.0, 0.0, 0.0, 1.0, None)).unwrap());
        editor.set_function_type(FunctionType::Periodic).unwrap();
        let before = editor.to_bytes();
        let popup = MaterialColorPopup::new("Function color", 1.0, 0.0, 0.0, 1.0)
            .with_function_draft_color(FunctionDraftColorTarget::Logical(0), 0xff)
            .with_inline_function_target("object", FunctionDataStorage::Halo2ByteBlock("functions[0]/default function/data".to_owned()), editor.into_function());
        assert!(!popup.edits_function_draft());
        let result = popup.function_color_result(popup.function_draft_color.clone().unwrap(), 0xff00ff00).unwrap();
        let ColorPopupResult::H2ShaderParamOp { tag_key, op: H2ShaderParamOp::EditFunctionData { block_path, data } } = result else { panic!("inline color commits to the tag"); };
        assert_eq!(tag_key, "object");
        assert_eq!(block_path, "functions[0]/default function/data");
        let after = TagFunctionEditor::from_function(h2_tag_function(&data).unwrap());
        assert_eq!(after.function_type(), FunctionType::Periodic);
        assert_eq!(after.get_color(0), Some(0xff00ff00));
        assert_eq!(after.periodic_params(0), TagFunctionEditor::from_function(h2_tag_function(&before).unwrap()).periodic_params(0));
    }
    use crate::app::editor::{decode_baboon_palette, decode_halo3_color_preferences, default_color_swatches, encode_baboon_palette, encode_halo3_color_preferences};

    #[test]
    fn an_rgb_picker_pins_alpha_opaque_even_when_an_rgba_swatch_is_applied() {
        let mut popup =
            MaterialColorPopup::new("rgb", 0.1, 0.2, 0.3, 0.4).with_alpha_available(false);

        assert!(!popup.alpha_available);
        assert_eq!(popup.alpha, 1.0);
        assert_eq!(popup.original_color[3], 1.0);

        popup.set_rgba_bytes(10, 20, 30, 40);
        assert_eq!(popup.alpha, 1.0);
    }

    #[test]
    fn an_rgb_row_change_clears_a_stale_hex_error() {
        let mut popup = MaterialColorPopup::new("color", 0.0, 0.0, 1.0, 1.0);
        popup.hex_input = "#zz".to_owned();
        popup.hex_error = Some("bad".to_owned());
        popup.set_rgb_from_rows(1.0, 0.0, 0.0);
        assert!(popup.hex_error.is_none());
        assert_eq!(popup.hex_input, format_rgb_hex(1.0, 0.0, 0.0));
    }

    #[test]
    fn achromatic_rgb_changes_preserve_undefined_hsb_components() {
        let mut popup = MaterialColorPopup::new("color", 0.0, 0.0, 1.0, 1.0);
        let blue_hue = popup.hue;

        popup.set_rgb_components(0.5, 0.5, 0.5);
        assert_eq!(popup.hue, blue_hue);
        assert_eq!(popup.saturation, 0);

        popup.hue = 91;
        popup.saturation = 173;
        popup.set_rgb_components(0.0, 0.0, 0.0);
        assert_eq!(popup.hue, 91);
        assert_eq!(popup.saturation, 173);
        assert_eq!(popup.brightness, 0);
    }

    #[test]
    fn hsb_state_keeps_black_cursor_position_and_the_top_hue_endpoint() {
        let mut popup = MaterialColorPopup::new("color", 1.0, 0.0, 0.0, 1.0);
        popup.hue = 255;
        popup.saturation = 211;
        popup.brightness = 0;

        popup.update_rgb_from_hsb();

        assert_eq!(popup.hue, 255);
        assert_eq!(popup.saturation, 211);
        assert_eq!(popup.brightness, 0);
        assert_eq!([popup.red, popup.green, popup.blue], [0.0, 0.0, 0.0]);
    }

    #[test]
    fn baboon_palette_format_round_trips_custom_swatches() {
        let mut swatches = vec![None; CUSTOM_COLOR_SWATCH_COUNT];
        swatches[0] = Some(ColorPaletteSwatch::named([0, 0, 0, 255], "Black"));
        swatches[1] = Some(ColorPaletteSwatch::unnamed([255, 87, 51, 255]));
        swatches[3] = Some(ColorPaletteSwatch::unnamed([51, 255, 87, 128]));

        let encoded = encode_baboon_palette("My Custom Palette", &swatches);
        assert!(encoded.contains("# Baboon Colour Palette"));
        assert!(encoded.contains("# Name: My Custom Palette"));
        assert!(encoded.contains("#FF5733FF"));
        assert!(encoded.contains("#000000FF\tBlack"));
        assert!(encoded.contains("#empty"));

        let decoded = decode_baboon_palette(&encoded).unwrap();
        assert_eq!(decoded.len(), CUSTOM_COLOR_SWATCH_COUNT);
        assert_eq!(
            decoded[0],
            Some(ColorPaletteSwatch::named([0, 0, 0, 255], "Black"))
        );
        assert_eq!(
            decoded[1],
            Some(ColorPaletteSwatch::unnamed([255, 87, 51, 255]))
        );
        assert_eq!(decoded[2], None);
        assert_eq!(
            decoded[3],
            Some(ColorPaletteSwatch::unnamed([51, 255, 87, 128]))
        );
    }

    #[test]
    fn bundled_default_palette_has_48_colors_and_16_empty_slots() {
        let swatches = default_color_swatches();
        assert_eq!(swatches.len(), CUSTOM_COLOR_SWATCH_COUNT);
        assert!(swatches[..48].iter().all(Option::is_some));
        assert!(swatches[48..].iter().all(Option::is_none));
    }

    #[test]
    fn baboon_palette_load_pads_and_ignores_comments() {
        let decoded = decode_baboon_palette(
            "# Baboon Colour Palette\n# Name: Small\n# Comment\n#11223344\n#empty\n",
        )
        .unwrap();

        assert_eq!(decoded.len(), CUSTOM_COLOR_SWATCH_COUNT);
        assert_eq!(
            decoded[0],
            Some(ColorPaletteSwatch::unnamed([17, 34, 51, 68]))
        );
        assert_eq!(decoded[1], None);
        assert!(decoded[2..].iter().all(Option::is_none));

        // A `#` line that is neither a comment nor a full color is refused,
        // not skipped.
        assert!(decode_baboon_palette("# Baboon Colour Palette\n#FF8000\n").is_err());

        // Saved with a byte order mark, it still reads as a Baboon palette.
        let with_bom = super::decode_color_palette("\u{feff}# Baboon Colour Palette\n#11223344\n").unwrap();
        assert_eq!(with_bom[0], Some(ColorPaletteSwatch::unnamed([17, 34, 51, 68])));
    }

    #[test]
    fn a_saved_palette_keeps_the_typed_name_and_adds_its_extension() {
        use std::path::PathBuf;
        assert_eq!(super::with_extension_appended(PathBuf::from("/p/palette.txt"), "baboon_palette"), PathBuf::from("/p/palette.txt.baboon_palette"));
        assert_eq!(super::with_extension_appended(PathBuf::from("/p/x.baboon_palette"), "baboon_palette"), PathBuf::from("/p/x.baboon_palette"));
        assert_eq!(super::with_extension_appended(PathBuf::from("/p/x"), "txt"), PathBuf::from("/p/x.txt"));
    }

    #[test]
    fn halo3_color_preferences_load_by_slot_with_names_and_opaque_alpha() {
        let decoded = super::decode_color_palette(
            "\u{feff}1,0,255,0,Green\n0,255,0,0,Red\n2,255,255,255,\n",
        )
        .unwrap();

        assert_eq!(decoded.len(), CUSTOM_COLOR_SWATCH_COUNT);
        assert_eq!(
            decoded[0],
            Some(ColorPaletteSwatch::named([255, 0, 0, 255], "Red"))
        );
        assert_eq!(
            decoded[1],
            Some(ColorPaletteSwatch::named([0, 255, 0, 255], "Green"))
        );
        assert_eq!(
            decoded[2],
            Some(ColorPaletteSwatch::unnamed([255, 255, 255, 255]))
        );
        assert_eq!(decoded[3], None);
    }

    #[test]
    fn halo3_color_preferences_save_rgb_slots_and_names() {
        let mut swatches = vec![None; CUSTOM_COLOR_SWATCH_COUNT];
        swatches[0] = Some(ColorPaletteSwatch::named([255, 16, 0, 127], "Warm red"));
        swatches[2] = Some(ColorPaletteSwatch::unnamed([1, 2, 3, 255]));

        let encoded = encode_halo3_color_preferences(&swatches);
        assert_eq!(encoded, "0,255,16,0,Warm red\r\n2,1,2,3,\r\n");

        let decoded = decode_halo3_color_preferences(&encoded).unwrap();
        assert_eq!(
            decoded[0],
            Some(ColorPaletteSwatch::named([255, 16, 0, 255], "Warm red"))
        );
        assert_eq!(
            decoded[2],
            Some(ColorPaletteSwatch::unnamed([1, 2, 3, 255]))
        );
        assert_eq!(decoded[1], None);
    }
}

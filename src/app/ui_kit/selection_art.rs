//! Shared SVG artwork, theme palette and native-glyph suppression for selection controls.
use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum SelectionState {
    Unchecked,
    Checked,
    Indeterminate,
    RadioUnchecked,
    RadioChecked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Palette {
    state: SelectionState,
    /// The well a checked box is filled with.
    well: Color32,
    hovered: bool,
    foreground: Color32,
    accent: Color32,
}

fn svg(palette: Palette) -> String {
    let source = match palette.state {
        SelectionState::Unchecked => {
            include_root_str!("assets/Button Icons/Checkbox-Unchecked.svg")
        }
        SelectionState::Checked => include_root_str!("assets/Button Icons/Checkbox-Checked.svg"),
        SelectionState::Indeterminate => {
            include_root_str!("assets/Button Icons/Checkbox-Indeterminate.svg")
        }
        SelectionState::RadioUnchecked => {
            include_root_str!("assets/Button Icons/Radio-Unfilled.svg")
        }
        SelectionState::RadioChecked => include_root_str!("assets/Button Icons/Radio-Filled.svg"),
    };
    // Match the checkbox's selected well while retaining the supplied radio geometry.
    let source = if palette.state == SelectionState::RadioChecked {
        source.replacen(
            "fill=\"currentColor\" fill-opacity=\"0.5\"",
            "fill=\"black\" fill-opacity=\"0.5\"",
            1,
        )
    } else {
        source.to_owned()
    };
    // A `Color32`'s channels are premultiplied: written into the SVG as they
    // are, a see-through theme colour drew as an opaque darker one. Write the
    // straight colour instead.
    let colour = |c: Color32| {
        let (ink, _) = icon_ink(c);
        format!("#{:02x}{:02x}{:02x}", ink.r(), ink.g(), ink.b())
    };
    let mut source = source
        .replace("currentColor", &colour(palette.foreground))
        .replace("#47AEEB", &colour(palette.accent));
    source = source.replace(
        "fill=\"black\"",
        &format!("fill=\"{}\"", colour(palette.well)),
    );
    if palette.hovered {
        source = source
            .replace(
                "opacity=\"0.2\"",
                if matches!(
                    palette.state,
                    SelectionState::Unchecked | SelectionState::RadioUnchecked
                ) {
                    "opacity=\"0.75\""
                } else {
                    "opacity=\"0.5\""
                },
            )
            .replace("opacity=\"0.4\"", "opacity=\"0.7\"")
            .replace("opacity=\"0.8\"", "opacity=\"1\"");
    } else if matches!(
        palette.state,
        SelectionState::Checked | SelectionState::RadioChecked
    ) {
        // Only the outer border softens; the checkmark stays fully legible.
        source = source.replacen("<path ", "<path opacity=\"0.5\" ", 1);
    }
    source
}

fn image(palette: Palette) -> egui::Image<'static> {
    let (uri, bytes) = SELECTION_SVGS.with(|cache| {
        cache
            .borrow_mut()
            .entry(palette)
            .or_insert_with(|| {
                (
                    format!(
                        "bytes://baboon_selection_controls/{:?}-{}-{}-{:08x}-{:08x}.svg",
                        palette.state,
                        u32::from_le_bytes(palette.well.to_array()),
                        palette.hovered,
                        u32::from_le_bytes(palette.foreground.to_array()),
                        u32::from_le_bytes(palette.accent.to_array())
                    ),
                    svg(palette).into_bytes().into(),
                )
            })
            .clone()
    });
    egui::Image::from_bytes(uri, egui::load::Bytes::Shared(bytes))
        .fit_to_exact_size(Vec2::splat(16.0))
}

/// Shared artwork for native-layout widgets and custom allocated checkbox rows.
pub(in crate::app) fn paint_selection_control(
    ui: &Ui,
    rect: egui::Rect,
    state: SelectionState,
    hovered: bool,
) {
    image(Palette {
        state,
        well: control_well(),
        hovered,
        foreground: ui.ctx().global_style().visuals.text_color(),
        accent: ui.ctx().global_style().visuals.selection.bg_fill,
    })
    .paint_at(ui, rect);
}

/// Preserve native input, text and accessibility while suppressing only its glyph paint.
pub(in crate::app) fn native_selection_response(
    ui: &mut Ui,
    add_native: impl FnOnce(&mut Ui) -> egui::Response,
) -> egui::Response {
    let original = ui.style().clone();
    // Leave the native glyph's space in the layout and suppress its paint.
    // Preserve text colour explicitly while hiding only the glyph strokes.
    {
        let style = ui.style_mut();
        style.spacing.icon_width = 16.0;
        style.visuals.override_text_color = Some(original.visuals.text_color());
        for widget in [
            &mut style.visuals.widgets.noninteractive,
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
            &mut style.visuals.widgets.open,
        ] {
            widget.bg_fill = Color32::TRANSPARENT;
            widget.bg_stroke = Stroke::NONE;
            widget.fg_stroke = Stroke::NONE;
        }
    }
    let response = add_native(ui);
    ui.set_style(original);
    response
}

/// By palette, the selection art's SVG and its bytes.
type SelectionSvgs = HashMap<Palette, (String, Arc<[u8]>)>;

std::thread_local! {
    static SELECTION_SVGS: RefCell<SelectionSvgs> = RefCell::new(HashMap::new());
}

/// Empties the recoloured-icon cache, for a theme that changed colours,
/// and gives back the image URIs it registered.
pub(super) fn forget_selection_svgs() -> Vec<String> {
    SELECTION_SVGS.with(|cache| {
        cache
            .borrow_mut()
            .drain()
            .map(|(_, (uri, _))| uri)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette(state: SelectionState, dark: bool, hovered: bool) -> Palette {
        Palette {
            state,
            well: if dark { Color32::BLACK } else { Color32::WHITE },
            hovered,
            foreground: if dark { Color32::WHITE } else { Color32::BLACK },
            accent: Color32::from_rgb(64, 108, 134),
        }
    }
    /// A see-through foreground is written as its straight colour, not its
    /// darker premultiplied channels.
    #[test]
    fn selection_art_writes_a_see_through_colour_straight() {
        let foreground = Color32::from_rgba_unmultiplied(200, 100, 50, 128);
        let mut palette = palette(SelectionState::Unchecked, false, false);
        palette.foreground = foreground;
        let source = svg(palette);
        let [r, g, b, _] = foreground.to_srgba_unmultiplied();
        let premultiplied = format!("#{:02x}{:02x}{:02x}", foreground.r(), foreground.g(), foreground.b());
        assert!(source.contains(&format!("#{r:02x}{g:02x}{b:02x}")), "straight colour written");
        assert!(!source.contains(&premultiplied), "premultiplied channels not written");
    }

    fn raster(palette: Palette) -> egui::ColorImage {
        egui_extras::image::load_svg_bytes(svg(palette).as_bytes(), &Default::default()).unwrap()
    }

    #[test]
    fn selection_art_rasterizes_all_states_and_hover_strengthens_the_border() {
        for dark in [false, true] {
            for state in [
                SelectionState::Unchecked,
                SelectionState::Checked,
                SelectionState::Indeterminate,
                SelectionState::RadioUnchecked,
                SelectionState::RadioChecked,
            ] {
                let normal = raster(palette(state, dark, false));
                let hover = raster(palette(state, dark, true));
                assert_eq!(normal.size, [16, 16]);
                assert!(normal.pixels.iter().any(|pixel| pixel.a() > 0));
                assert!(
                    hover[(0, 8)].a() > normal[(0, 8)].a(),
                    "hover border: {state:?}, dark={dark}"
                );
            }
        }
        let light = raster(palette(SelectionState::Checked, false, false));
        let dark = raster(palette(SelectionState::Checked, true, false));
        assert!(
            light[(1, 8)].r() > dark[(1, 8)].r(),
            "the translucent well reverses for light mode"
        );
    }

    #[test]
    fn selection_images_load_through_the_apps_svg_loader() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        for dark in [false, true] {
            for hovered in [false, true] {
                for state in [
                    SelectionState::Unchecked,
                    SelectionState::Checked,
                    SelectionState::Indeterminate,
                    SelectionState::RadioUnchecked,
                    SelectionState::RadioChecked,
                ] {
                    let image = image(palette(state, dark, hovered));
                    let loaded = image.load_for_size(&ctx, Vec2::splat(16.0));
                    assert!(
                        matches!(loaded, Ok(egui::load::TexturePoll::Ready { .. })),
                        "checkbox image must load in the app: {:?}, URI={:?}",
                        loaded.as_ref().err(),
                        image.uri()
                    );
                }
            }
        }
    }

    #[test]
    fn unselected_hover_uses_the_same_stronger_border_without_changing_fill() {
        for state in [SelectionState::Unchecked, SelectionState::RadioUnchecked] {
            let svg = svg(palette(state, true, true));
            assert!(svg.contains("opacity=\"0.75\""));
            assert!(svg.contains("opacity=\"0.1\""));
        }
    }
}

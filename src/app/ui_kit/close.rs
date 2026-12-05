//! Custom close artwork for tabs.
use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

fn close_svg(color: Color32, hovered: bool) -> String {
    let source = include_root_str!("assets/Button Icons/Close.svg");
    let source = if hovered {
        source.to_owned()
    } else {
        source
            .replace(
                "id=\"hover-background\" opacity=\"0.25\"",
                "id=\"hover-background\" opacity=\"0\"",
            )
            .replace(
                "id=\"close-mark\" opacity=\"1\"",
                "id=\"close-mark\" opacity=\"0.5\"",
            )
    };
    source.replace(
        "currentColor",
        &format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b()),
    )
}

/// Paint within the existing hitbox, preserving its input and accessibility.
pub(in crate::app) fn paint_close_control(ui: &Ui, response: &egui::Response) {
    // The mark is written in its straight colour, and a see-through theme
    // colour's alpha goes on as the tint.
    let (color, alpha) = icon_ink(text_strong());
    let hovered = response.enabled()
        && (response.hovered() || response.has_focus() || response.is_pointer_button_down_on());
    let (uri, bytes) = CLOSE_SVGS.with(|cache| {
        cache
            .borrow_mut()
            .entry((color, hovered))
            .or_insert_with(|| {
                (
                    format!(
                        "bytes://baboon_close/{:08x}-{hovered}.svg",
                        u32::from_le_bytes(color.to_array())
                    ),
                    close_svg(color, hovered).into_bytes().into(),
                )
            })
            .clone()
    });
    let size = 16.0_f32
        .min(response.rect.width())
        .min(response.rect.height());
    let rect = egui::Rect::from_center_size(response.rect.center(), Vec2::splat(size));
    egui::Image::from_bytes(uri, egui::load::Bytes::Shared(bytes))
        .fit_to_exact_size(rect.size())
        .tint(if response.enabled() {
            alpha
        } else {
            // fixed: a disabled control's half-opacity tint, not a colour
            alpha * Color32::from_white_alpha(128)
        })
        .paint_at(ui, rect);
}

/// By colour and state, the close button's SVG and its bytes.
type CloseSvgs = HashMap<(Color32, bool), (String, Arc<[u8]>)>;

std::thread_local! {
    static CLOSE_SVGS: RefCell<CloseSvgs> = RefCell::new(HashMap::new());
}

/// Empties the recoloured-icon cache, for a theme that changed colours,
/// and gives back the image URIs it registered.
pub(super) fn forget_close_svgs() -> Vec<String> {
    CLOSE_SVGS.with(|cache| {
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

    #[test]
    fn close_art_preserves_the_supplied_geometry_and_state_opacities_in_both_themes() {
        for color in [Color32::WHITE, Color32::BLACK] {
            let raster = |hovered| {
                egui_extras::image::load_svg_bytes(
                    close_svg(color, hovered).as_bytes(),
                    &Default::default(),
                )
                .unwrap()
            };
            let idle = raster(false);
            let hover = raster(true);
            assert_eq!(idle.size, [16, 16]);
            assert_eq!(hover.size, [16, 16]);
            // Inside the circle, away from the cross and antialiased edges.
            assert_eq!(idle[(8, 2)].a(), 0);
            assert!((60..=66).contains(&hover[(8, 2)].a()));
            // The narrow diagonal edges are antialiased at the asset's
            // native resolution; no idle pixel may exceed half opacity.
            let idle_peak = idle.pixels.iter().map(|pixel| pixel.a()).max().unwrap();
            let hover_peak = hover.pixels.iter().map(|pixel| pixel.a()).max().unwrap();
            assert!((100..=128).contains(&idle_peak));
            assert!(hover_peak > 220);
        }
    }
}

use super::*;

/// The eye in the Theme Editor's header shows the gallery beside the
/// rows, widening the window by the gallery's width, and hides it again,
/// giving the width back.
#[test]
fn the_theme_editor_shows_and_hides_its_gallery() {
    use crate::app::shell::ThemeEditorWindow;
    let mut h = Harness::new();
    h.app.dialogs.open(ThemeEditorWindow::for_active_theme());
    h.idle(5);
    let window = |h: &Harness| {
        h.ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("theme_editor")))
            .expect("the editor's window")
    };
    // The toggle sits beside Close, in the header's band.
    let toggle = |h: &mut Harness| {
        let rect = window(h);
        let margin = h.ctx.global_style().spacing.window_margin;
        let target = egui::pos2(
            rect.right() - f32::from(margin.right) - 34.0,
            rect.top() + f32::from(margin.top) + 10.0,
        );
        for step in 1..=3 {
            h.frame(vec![pointer_at(target - egui::vec2(9.0 - 3.0 * step as f32, 0.0))]);
        }
        for pressed in [true, false] {
            h.frame(vec![egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        h.idle(6);
    };
    let narrow = window(&h).width();
    assert!(!h.painted_contains("Collapsing header"), "the gallery starts hidden");

    toggle(&mut h);
    assert!(h.painted_contains("Collapsing header"), "the gallery is shown");
    assert!(h.painted_contains("inherited"), "beside the rows");
    let wide = window(&h).width();
    assert!(
        (wide - narrow - 440.0).abs() < 4.0,
        "the window widens by the gallery: {narrow} to {wide}"
    );

    toggle(&mut h);
    assert!(!h.painted_contains("Collapsing header"), "the gallery is hidden");
    let back = window(&h).width();
    assert!((back - narrow).abs() < 4.0, "the width is given back: {narrow} to {back}");
}

/// The Theme Editor's Theme menu chooses the theme to use and edit: with
/// edits it asks first, and Keep Editing keeps them; without, it switches.
#[test]
fn the_theme_editor_switches_themes() {
    use crate::app::shell::ThemeEditorWindow;
    use crate::app::ui_kit::themes::{self, BuiltIn, Token};
    // What the editor shows is read, not the installed theme, which other
    // tests' frames install over meanwhile.
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("theme-examples");
    themes::state::use_folder(folder);
    let mut h = Harness::new();
    h.app.model.prefs.follow_system_theme = false;
    h.app.model.prefs.dark_mode = false;
    h.app.model.prefs.light_theme = BuiltIn::Light.id().to_owned();
    h.idle(5);
    let mut editor = ThemeEditorWindow::for_active_theme();
    // fixed: an edit to lose
    let edited = egui::Color32::from_rgb(0xE8, 0x86, 0x2A);
    editor.edit_for_shot(Token::Accent, edited, Token::Accent);
    h.app.dialogs.open(editor);
    h.idle(5);
    assert!(h.painted_contains("#E8862A"), "the accent row shows the edit");

    let pick = |h: &mut Harness, current: &str, theme: &str| {
        h.click(current, 0);
        h.idle(3);
        h.click(theme, 0);
        h.idle(5);
    };
    let prompt = "Switching to Ember drops your unsaved edits.";
    pick(&mut h, "Light", "Ember (Dark)");
    assert!(h.painted_contains(prompt), "edits are asked about first");
    assert!(!h.app.model.prefs.dark_mode, "nothing is chosen yet");
    h.click("Keep Editing", 0);
    h.idle(5);
    assert!(!h.painted_contains(prompt));
    assert!(h.painted_contains("#E8862A"), "the edit is kept");
    assert!(!h.app.model.prefs.dark_mode);

    pick(&mut h, "Light", "Ember (Dark)");
    h.click("Drop Edits and Switch", 0);
    h.idle(5);
    assert!(h.app.model.prefs.dark_mode);
    assert_eq!(h.app.model.prefs.dark_theme, "ember");
    assert!(h.painted_contains("Theme Editor - Ember"));
    assert!(!h.painted_contains("#E8862A"), "the edit is dropped");
    assert!(h.painted_contains("#B4561E"), "Ember's own accent is shown");

    // Unedited, a theme picked is switched to at once.
    pick(&mut h, "Ember (Dark)", "Harbor (Light)");
    assert!(!h.app.model.prefs.dark_mode);
    assert_eq!(h.app.model.prefs.light_theme, "harbor");
    assert!(h.painted_contains("Theme Editor - Harbor"));
}

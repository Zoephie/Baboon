use super::*;

/// A block header's selected-element label is built once per document
/// revision and selection, not every frame; without a revision it is
/// built every time.
#[test]
fn a_block_headers_selected_label_is_kept_until_the_document_changes() {
    let ctx = egui::Context::default();
    let built = std::cell::Cell::new(0usize);
    with_test_edit_context(|edit| {
        let frame = |edit: &FieldEditContext<'_>, revision: (u64, u64), selected: usize| {
            let mut label = String::new();
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                label = selected_element_label(ui, edit, "palette", 10, selected, || {
                    built.set(built.get() + 1);
                    format!("{selected}. crate {}", revision.1)
                });
            });
            label
        };
        edit.document_revision = (1, 1);
        assert_eq!(frame(&*edit, (1, 1), 2), "2. crate 1");
        assert_eq!(frame(&*edit, (1, 1), 2), "2. crate 1");
        assert_eq!(built.get(), 1, "the same revision and selection reuse the label");
        edit.document_revision = (1, 2);
        assert_eq!(frame(&*edit, (1, 2), 2), "2. crate 2");
        assert_eq!(frame(&*edit, (1, 2), 3), "3. crate 2");
        assert_eq!(built.get(), 3);
        edit.document_revision = (0, 0);
        frame(&*edit, (0, 0), 3);
        frame(&*edit, (0, 0), 3);
        assert_eq!(built.get(), 5, "no revision, no cache");
    });
}

#[test]
fn format_block_size_label_is_stable_and_human_readable() {
    assert_eq!(format_block_size_label(2, 36), "2 x 36 B = 72 B");
    assert_eq!(format_block_size_label(64, 36), "64 x 36 B = 2.2 KiB");
}

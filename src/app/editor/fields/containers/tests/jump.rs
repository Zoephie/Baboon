use super::*;

/// A block jump queued for one tag is taken only by that tag's pane: a
/// pane showing another tag with a block at the same path leaves it.
#[test]
fn a_block_jump_for_another_tag_is_left_for_that_tags_pane() {
    let ctx = egui::Context::default();
    ctx.data_mut(|data| data.insert_temp(jump_target_id("other"), "block_0".to_owned()));
    let draw = |tag_key: &'static str| {
        crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            let _ = draw_foundation_block_control(
                ui,
                BlockControl {
                    name: "Block",
                    selected_label: "0. entry",
                    selected_index: 0,
                    count: 1,
                    max_count: None,
                    editable: true,
                    allow_structural: true,
                    view_scope: "jump",
                    tag_key,
                    path_salt: "block_0",
                    depth: 0,
                    default_open: true,
                    open_override: None,
                    show_search_jump: false,
                    paste_gate: PasteGate::Empty,
                    block_size_label: None,
                }, |_| "0. entry".to_owned(), |_| {});
        });
    };
    draw("this");
    assert!(
        ctx.data(|data| data.get_temp::<String>(jump_target_id("other")).is_some()),
        "another tag's pane must not consume the jump"
    );
    draw("other");
    assert!(ctx.data(|data| data.get_temp::<String>(jump_target_id("other")).is_none()));
}

#[test]
fn parent_jump_does_not_reach_another_workspace_with_the_same_tag() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let frame = |events| {
        let mut opened = [false; 2];
        let output = crate::app::run_ui_test(&ctx, egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1240.0, 600.0))),
            ..Default::default()
        }, |ui| {
            for (pane, pane_opened) in opened.iter_mut().enumerate() {
                let area = egui::Rect::from_min_size(egui::pos2(pane as f32 * 620.0, 0.0), Vec2::new(600.0, 600.0));
                ui.scope_builder(egui::UiBuilder::new().id_salt(pane).max_rect(area), |ui| {
                    let scope = format!("workspace_{pane}/tag_pane");
                    let key = "objects/characters/brute/brute.model";
                    draw_foundation_block_control(
                        ui,
                        BlockControl {
                            name: "Variants",
                            selected_label: "0. entry",
                            selected_index: 0,
                            count: 1,
                            max_count: None,
                            editable: true,
                            allow_structural: true,
                            view_scope: &scope,
                            tag_key: key,
                            path_salt: "variants",
                            depth: 0,
                            default_open: false,
                            open_override: None,
                            show_search_jump: false,
                            paste_gate: PasteGate::Empty,
                            block_size_label: None,
                        }, |_| "0. entry".to_owned(), |_| {
                            *pane_opened = true;
                        });
                    // The child is drawn independently so opening the target
                    // parent exposes which pane consumed the actual click.
                    draw_foundation_block_control(
                        ui,
                        BlockControl {
                            name: &format!("Child {pane}"),
                            selected_label: "0. entry",
                            selected_index: 0,
                            count: 1,
                            max_count: None,
                            editable: true,
                            allow_structural: true,
                            view_scope: &scope,
                            tag_key: key,
                            path_salt: "variants[0]/regions",
                            depth: 1,
                            default_open: false,
                            open_override: None,
                            show_search_jump: false,
                            paste_gate: PasteGate::Empty,
                            block_size_label: None,
                        }, |_| "0. entry".to_owned(), |_| {});
                });
            }
        });
        (opened, output)
    };
    frame(vec![]);
    let (_, output) = frame(vec![]);
    let title = output.shapes.iter().find_map(|paint| match &paint.shape {
        egui::Shape::Text(text) if text.galley.text() == "Child 1" =>
            Some(egui::Rect::from_min_size(text.pos, text.galley.size())),
        _ => None,
    }).expect("the second workspace's child block is visible");
    let pos = egui::pos2(1220.0 - 20.0, title.center().y);
    frame(vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(vec![egui::Event::PointerButton { pos, pressed,
            button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE }]);
    }
    let (opened, _) = frame(vec![]);
    assert_eq!(opened, [false, true], "only the workspace whose Jump to parent button was clicked may react");
}

#[test]
fn parent_jump_stays_at_the_top_right_in_both_header_layouts() {
    for width in [280.0, 600.0, 1200.0] {
        for depth in [1, 3] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let frame = |events| crate::app::run_ui_test(&ctx, egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 400.0))),
                ..Default::default()
            }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_foundation_block_control(
                        ui,
                        BlockControl {
                            name: "Nested test",
                            selected_label: "0. selected",
                            selected_index: 0,
                            count: 4,
                            max_count: None,
                            editable: true,
                            allow_structural: true,
                            view_scope: "jump",
                            tag_key: "test",
                            path_salt: "regions[0]/permutations",
                            depth,
                            default_open: false,
                            open_override: None,
                            show_search_jump: false,
                            paste_gate: PasteGate::Empty,
                            block_size_label: Some("160 bytes"),
                        }, |index| format!("{index}. selected"), |_| {});
                });
            });
            let output = frame(Vec::new());
            let jump = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if (rect.rect.width() - ICON_BUTTON_SIZE.x).abs() < 0.1
                    && (rect.rect.height() - ICON_BUTTON_SIZE.y).abs() < 0.1
                    && (rect.rect.right() - (width - 16.0)).abs() < 1.0 => Some(rect.rect),
                _ => None,
            }).min_by(|a, b| a.top().total_cmp(&b.top())).expect("a right-aligned parent jump button");
            let title = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("Nested") =>
                    Some(text.galley.rect.translate(text.pos.to_vec2())),
                _ => None,
            }).unwrap();
            assert!((jump.center().y - title.center().y).abs() < 1.0, "the parent jump stays on the title row at {width}px");
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(jump.center()), egui::Event::PointerButton {
                    pos: jump.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert_eq!(ctx.data(|data| data.get_temp::<String>(parent_block_jump_id("jump", "test"))).as_deref(), Some("regions"));
        }
    }
}

#[test]
fn block_jump_matches_exact_paths_and_opens_ancestors() {
    let target = "regions#4[2]/permutations#7";
    assert!(block_paths_match(target, "regions[2]/permutations"));
    assert!(!block_paths_match(target, "regions[1]/permutations"));
    assert!(block_jump_opens_path(target, "regions#4"));
    assert!(block_jump_opens_path(target, target));
    assert!(!block_jump_opens_path(target, "materials#5"));
}

#[test]
fn block_jump_scroll_keeps_two_rows_of_leading_context() {
    let header = egui::Rect::from_min_size(
        egui::pos2(12.0, 240.0),
        egui::vec2(600.0, 40.0),
    );
    let target = block_jump_scroll_rect(header);

    assert_eq!(target.top(), 160.0);
    assert_eq!(target.bottom(), header.bottom());
    assert_eq!(target.left(), header.left());
    assert_eq!(target.right(), header.right());
}

// Foundation unit tests.

#[test]
fn parent_block_path_and_breadcrumb() {
    assert_eq!(parent_block_path("definitions/skeleton nodes"), None);
    assert_eq!(parent_block_path("regions[0]/definitions/skeleton nodes").as_deref(), Some("regions"));
    assert_eq!(
        parent_block_path("regions[0]/permutations").as_deref(),
        Some("regions")
    );
    assert_eq!(parent_block_path("a/b/c"), None);
    assert_eq!(parent_block_path("a/b[3]"), None);
    assert_eq!(parent_block_path("regions"), None);

    assert_eq!(
        breadcrumb_for_path("regions[0]/permutations"),
        "regions › permutations"
    );
    assert_eq!(breadcrumb_for_path("variants"), "variants");
}

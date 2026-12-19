//! The Help window's Tutorials tab.

use super::*;

pub(super) fn draw_tutorials_tab(
    ui: &mut Ui,
    tutorials: &TutorialsState,
    selected_game: &mut GameId,
    selected_category: &mut TutorialCategory,
) {
    let available = ui.available_size();
    ui.horizontal_top(|ui| {
        help_sidebar(
            ui, Vec2::new(190.0, available.y),
            |ui| {
                ui.label(RichText::new("Games").color(subtle_dark()).strong());
                ui.add_space(2.0);
                ScrollArea::vertical()
                    .id_salt("tutorial_game_sidebar")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Room for the first button's hover outline, which the list clips.
                        ui.add_space(2.0);
                        for shortcut in EDITING_KIT_SHORTCUTS {
                            if help_sidebar_button(
                                    ui,
                                    *selected_game == shortcut.game,
                                    shortcut.game.display_name(),
                                )
                                .clicked()
                            {
                                *selected_game = shortcut.game;
                            }
                        }
                    });
            },
        );
        ui.add_space(8.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), available.y),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                // Clear of the rule under the tabs.
                ui.add_space(10.0);
                ui.heading(RichText::new(selected_game.display_name()).color(text_dark()));
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Category").color(subtle_dark()).strong());
                    for category in TUTORIAL_CATEGORIES {
                        ui.selectable_value(selected_category, category, category.label());
                    }
                });
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);
                ScrollArea::vertical()
                    .id_salt("tutorial_cards")
                    .auto_shrink([false, false])
                    .show(ui, |ui| match tutorials {
                        TutorialsState::Loaded(catalog) => {
                            let entries = catalog
                                .entries_for(*selected_game, *selected_category)
                                .collect::<Vec<_>>();
                            if entries.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "No {} tutorials are available for {} yet.",
                                        selected_category.label(),
                                        selected_game.display_name()
                                    ))
                                    .color(subtle_dark()),
                                );
                            } else {
                                for tutorial in entries {
                                    draw_tutorial_card(ui, tutorial);
                                    ui.add_space(10.0);
                                }
                            }
                        }
                        TutorialsState::Failed(error) => {
                            doc_load_error(
                                ui,
                                &format!("Tutorial catalog failed to load: {error}"),
                            );
                        }
                    });
            },
        );
    });
}

pub(super) fn draw_tutorial_card(ui: &mut Ui, tutorial: &TutorialEntry) {
    Frame::group(ui.style())
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(&tutorial.creator)
                    .color(subtle_dark())
                    .strong(),
            );
            let title = RichText::new(&tutorial.title)
                .color(foundation_blue())
                .font(FontId::proportional(18.0))
                .strong();
            if let Some(title_url) = tutorial.title_url.as_deref() {
                ui.hyperlink_to(title, title_url);
            } else {
                ui.add(egui::Label::new(title).wrap());
            }
            ui.add_space(8.0);

            match tutorial.kind {
                TutorialKind::Video => draw_video_tutorial_body(ui, tutorial),
                TutorialKind::Article => draw_article_tutorial_body(ui, &tutorial.blocks),
            }
        });
}

pub(super) fn draw_video_tutorial_body(ui: &mut Ui, tutorial: &TutorialEntry) {
    let Some(url) = tutorial.url.as_deref() else {
        return;
    };
    let thumbnail_width = ui.available_width().clamp(1.0, 720.0);
    let thumbnail_size = Vec2::new(thumbnail_width, thumbnail_width * 9.0 / 16.0);
    let thumbnail = tutorial.thumbnail(ui.ctx());
    let response = match &thumbnail {
        ThumbnailView::Ready(texture) => ui.add(
            egui::Image::new(egui::load::SizedTexture::new(
                texture.id(),
                texture.resolution_vec2(),
            ))
            .fit_to_exact_size(thumbnail_size)
            .corner_radius(6.0)
            .sense(Sense::click()),
        ),
        ThumbnailView::Loading | ThumbnailView::Unavailable(_) => {
            let (rect, response) = ui.allocate_exact_size(thumbnail_size, Sense::click());
            ui.painter()
                .rect_filled(rect, 6.0, ui.visuals().extreme_bg_color);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                if matches!(thumbnail, ThumbnailView::Loading) { "Loading thumbnail\u{2026}" } else { "Thumbnail unavailable" },
                FontId::proportional(14.0),
                subtle_dark(),
            );
            response
        }
    };

    draw_tutorial_play_overlay(ui, response.rect, response.hovered());
    let mut response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Watch on YouTube");
    if let ThumbnailView::Unavailable(Some(error)) = &thumbnail {
        response = response.on_hover_text(error);
    }
    if response.clicked() {
        open_tutorial_url(ui.ctx(), url);
    }

    ui.add_space(8.0);
    if ui.button("Watch on YouTube").clicked() {
        open_tutorial_url(ui.ctx(), url);
    }
}

pub(super) fn draw_article_tutorial_body(ui: &mut Ui, blocks: &[TutorialBlock]) {
    for block in blocks {
        match block {
            TutorialBlock::Heading { text } => {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(text)
                        .color(foundation_blue())
                        .font(FontId::proportional(15.0))
                        .strong(),
                );
            }
            TutorialBlock::Paragraph { spans } => {
                draw_tutorial_spans(ui, spans);
            }
            TutorialBlock::NumberedSteps { items } => {
                for (index, spans) in items.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.add_sized(
                            Vec2::new(24.0, 18.0),
                            egui::Label::new(
                                RichText::new(format!("{}.", index + 1))
                                    .color(subtle_dark())
                                    .strong(),
                            ),
                        );
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            draw_tutorial_spans(ui, spans);
                        });
                    });
                    ui.add_space(4.0);
                }
            }
        }
        ui.add_space(6.0);
    }
}

pub(super) fn draw_tutorial_spans(ui: &mut Ui, spans: &[TutorialSpan]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for span in spans {
            for chunk in span.text.split_inclusive(char::is_whitespace) {
                if let Some(url) = span.url.as_deref() {
                    ui.hyperlink_to(RichText::new(chunk).color(foundation_blue()), url);
                } else {
                    ui.label(RichText::new(chunk).color(text_dark()));
                }
            }
        }
    });
}

pub(super) fn draw_tutorial_play_overlay(ui: &Ui, rect: egui::Rect, hovered: bool) {
    let center = rect.center();
    let radius = 28.0;
    let background = if hovered {
        // fixed: a play button over the tutorial thumbnail
        Color32::from_black_alpha(220)
    } else {
        // fixed: as above
        Color32::from_black_alpha(185)
    };
    ui.painter().circle_filled(center, radius, background);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            center + Vec2::new(-7.0, -11.0),
            center + Vec2::new(-7.0, 11.0),
            center + Vec2::new(12.0, 0.0),
        ],
        Color32::WHITE,
        Stroke::NONE,
    ));
}

pub(super) fn open_tutorial_url(ctx: &egui::Context, url: &str) {
    ctx.open_url(egui::OpenUrl::new_tab(url));
}

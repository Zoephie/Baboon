//! Pop-out window headers: the title band with its icon, Close, About and
//! toggle buttons, the tabbed form, and the rule that a pop-out window moves
//! only by its header.

use super::*;

/// Compact icon tabs for a floating window. Shares the standard header's
/// height, background, corners and close control; unused space remains draggable.
pub(in crate::app) fn draw_tabbed_window_header(
    ui: &mut Ui, tabs: &[(&str, ButtonIcon)], selected: &mut usize, open: &mut bool,
    help: Option<(&str, egui::Id)>,
) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
    let margin = ui.spacing().window_margin;
    let background = egui::Rect::from_min_max(
        rect.min - egui::vec2(f32::from(margin.left), f32::from(margin.top)),
        rect.max + egui::vec2(f32::from(margin.right), ui.spacing().item_spacing.y * 0.5));
    header_moves_window(ui, background);
    let fill = ui.painter().add(egui::Shape::Noop);
    paint_frame_band(ui, fill, background, ui.visuals().window_corner_radius,
        ui.visuals().window_stroke, foundation_block_bar(), true);
    let painter = ui.painter().with_clip_rect(background.intersect(ui.ctx().content_rect()));
    let mut left = background.left();
    for (index, (label, icon)) in tabs.iter().enumerate() {
        const PADDING: f32 = 12.0;
        const ICON_SIZE: f32 = 18.0;
        const GAP: f32 = 6.0;
        let color = text_dark();
        let galley = painter.layout_no_wrap((*label).to_owned(), TextStyle::Button.resolve(ui.style()), color);
        let tab = egui::Rect::from_min_size(egui::pos2(left, rect.top()), egui::vec2(PADDING * 2.0 + ICON_SIZE + GAP + galley.size().x, rect.height()));
        let response = ui.interact(tab, ui.scope_id().with(("window_header_tab", index)), Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *selected == index, *label));
        let mut rounding = egui::CornerRadius::same(4);
        if index == 0 { rounding.nw = ui.visuals().window_corner_radius.nw.saturating_sub(ui.visuals().window_stroke.width.ceil() as u8); }
        if *selected == index {
            rounding.sw = 0; rounding.se = 0;
            let active = egui::Rect::from_min_max(tab.min, egui::pos2(tab.right(), background.bottom()));
            painter.rect_filled(active, rounding, ui.visuals().window_fill);
        } else if response.hovered() { painter.rect_filled(tab, rounding, ui.visuals().widgets.hovered.weak_bg_fill); }
        paint_button_icon_at(ui, *icon, egui::Rect::from_center_size(egui::pos2(tab.left() + PADDING + ICON_SIZE * 0.5, background.center().y), Vec2::splat(ICON_SIZE)), color);
        painter.galley(egui::pos2(tab.left() + PADDING + ICON_SIZE + GAP, background.center().y - galley.size().y * 0.5), galley, color);
        if response.clicked() { *selected = index; }
        left = tab.right();
    }
    let close_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - 10.0, background.center().y), Vec2::splat(20.0));
    let mut help_clicked = false;
    if let Some((tooltip, id)) = help {
        let help_rect = egui::Rect::from_center_size(egui::pos2(close_rect.left() - 14.0, background.center().y), Vec2::splat(20.0));
        let response = ui.interact(help_rect, id, Sense::click_and_drag()).on_hover_text(tooltip);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
        paint_button_icon_at(ui, ButtonIcon::About, help_rect.shrink(2.0),
            if response.hovered() { text_dark() } else { subtle_dark() });
        help_clicked = response.clicked();
    }
    let close = ui.interact(close_rect, ui.scope_id().with("window_header_close"), Sense::click_and_drag()).on_hover_text("Close window");
    let cross = close_rect.shrink(5.0);
    let stroke = Stroke::new(1.5_f32, ui.style().interact(&close).fg_stroke.color);
    painter.line_segment([cross.left_top(), cross.right_bottom()], stroke);
    painter.line_segment([cross.right_top(), cross.left_bottom()], stroke);
    if close.clicked() { *open = false; }
    help_clicked
}

/// A pop-out window's header, stated once: the title (and the window's title,
/// when [`WindowHeader::show`] builds the window), its icon, the buttons
/// beside it and the gap below. Every window header in the app is drawn
/// through this.
///
/// [`WindowHeader::show`] builds the window as well, without egui's title bar;
/// [`WindowHeader::draw`] draws only the header, for windows built some other
/// way (a [`egui::Modal`], an [`egui::Area`], a window shared with other code).
pub(in crate::app) struct WindowHeader<'a> {
    title: &'a str,
    window_title: Option<&'a str>,
    icon: Option<ButtonIcon>,
    close: Option<&'a mut bool>,
    help: Option<(&'a str, egui::Id)>,
    toggle: Option<(&'a str, ButtonIcon, &'a mut bool)>,
    margin: Option<egui::Margin>,
    width: Option<f32>,
    gap: Option<f32>,
}

/// What [`WindowHeader::show`] returns: whether the header's About button was
/// clicked, and the window's own response.
pub(in crate::app) struct HeaderWindowResponse<R> {
    pub(in crate::app) help: bool,
    pub(in crate::app) window: Option<egui::InnerResponse<Option<R>>>,
}

/// The space below a window header, before the window's body.
pub(in crate::app) const WINDOW_HEADER_GAP: f32 = 8.0;

impl<'a> WindowHeader<'a> {
    /// A header titled `title`, without an icon or buttons, followed by
    /// [`WINDOW_HEADER_GAP`].
    pub(in crate::app) fn new(title: &'a str) -> Self {
        Self { title, window_title: None, icon: None, close: None, help: None, toggle: None, margin: None, width: None, gap: Some(WINDOW_HEADER_GAP) }
    }

    /// Give the window [`WindowHeader::show`] builds its own title, which is
    /// its accessibility label and, without an explicit id, its id, where
    /// that is not the header's.
    pub(in crate::app) fn window_title(mut self, title: &'a str) -> Self {
        self.window_title = Some(title);
        self
    }

    /// Paint `icon` before the title; the two are centred together.
    pub(in crate::app) fn icon(mut self, icon: ButtonIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Add Close, which clears `open` when clicked. A window without it closes
    /// from its own footer.
    pub(in crate::app) fn close(mut self, open: &'a mut bool) -> Self {
        self.close = Some(open);
        self
    }

    /// Add an About button with `tooltip`, sensed as `id`, beside Close (or in
    /// its place when there is no Close).
    pub(in crate::app) fn help(mut self, tooltip: &'a str, id: egui::Id) -> Self {
        self.help = Some((tooltip, id));
        self
    }

    /// Add a toggle beside Close: `icon`, filled with the accent while `on`,
    /// flips `on` when clicked.
    pub(in crate::app) fn toggle(mut self, tooltip: &'a str, icon: ButtonIcon, on: &'a mut bool) -> Self {
        self.toggle = Some((tooltip, icon, on));
        self
    }

    /// Set the content width to `width` before the header, so the header
    /// spans it.
    pub(in crate::app) fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The window's frame has `margin` as its inner margin, not the style's
    /// window margin: the header's band reaches out through `margin` instead.
    /// Sets `ui`'s window margin for the rest of the window.
    pub(in crate::app) fn margin(mut self, margin: egui::Margin) -> Self {
        self.margin = Some(margin);
        self
    }

    /// Leave `gap` points below the header instead of [`WINDOW_HEADER_GAP`].
    pub(in crate::app) fn gap(mut self, gap: f32) -> Self {
        self.gap = Some(gap);
        self
    }

    /// Leave no space below the header beyond the item spacing.
    pub(in crate::app) fn no_gap(mut self) -> Self {
        self.gap = None;
        self
    }

    /// Draw the header into `ui`, then its gap. Whether About was clicked.
    pub(in crate::app) fn draw(self, ui: &mut Ui) -> bool {
        if let Some(margin) = self.margin {
            ui.spacing_mut().window_margin = margin;
        }
        if let Some(width) = self.width {
            ui.set_width(width);
        }
        let help = draw_icon_window_header_impl(ui, self.title, self.icon, self.close, self.help, self.toggle);
        if let Some(gap) = self.gap {
            ui.add_space(gap);
        }
        help
    }

    /// Show a window titled with the header's title and without egui's title
    /// bar: `window` sets the rest of it up (id, size, anchor), and `body`
    /// draws below the header.
    pub(in crate::app) fn show<'w, R>(
        self,
        ctx: &egui::Context,
        window: impl FnOnce(egui::Window<'w>) -> egui::Window<'w>,
        body: impl FnOnce(&mut Ui) -> R,
    ) -> HeaderWindowResponse<R> {
        let mut help = false;
        let shown = window(egui::Window::new(self.window_title.unwrap_or(self.title))).title_bar(false).show(ctx, |ui| {
            help = self.draw(ui);
            body(ui)
        });
        HeaderWindowResponse { help, window: shown }
    }
}

/// A centred, fixed-size confirmation window: no title bar, `title` in its
/// icon header, then `body`. `id` is the window's [`egui::Id::unique`] salt and
/// `width` its content width before [`window_width`]. Returns `false` once the
/// header's Close was clicked; the body reports its own buttons.
pub(in crate::app) fn confirm_window(
    ctx: &egui::Context,
    title: &str,
    id: &str,
    width: f32,
    icon: ButtonIcon,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let mut open = true;
    WindowHeader::new(title).icon(icon).close(&mut open).show(
        ctx,
        |window| {
            window
                .id(egui::Id::unique(id))
                .collapsible(false)
                .resizable(false)
                .default_width(window_width(ctx, width))
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        },
        body,
    );
    open
}

fn window_headers_id() -> egui::Id {
    egui::Id::unique("window_headers")
}

/// Note where a pop-out window's header is, so the window moves only by it.
/// Headers note themselves every pass and the map is taken at the start of
/// the next, so a closed window's header does not linger in it.
fn header_moves_window(ui: &Ui, header: egui::Rect) {
    let layer = ui.layer_id().id;
    ui.ctx().data_mut(|data| {
        data.get_temp_mut_or_default::<std::collections::HashMap<egui::Id, egui::Rect>>(window_headers_id())
            .insert(layer, header);
    });
}

/// Register [`keep_windows_to_header_drags`] to run at the start of each
/// pass, once per context however often the context is configured.
pub(in crate::app) fn install(ctx: &egui::Context) {
    let registered = egui::Id::unique("window_header_moves_registered");
    if !ctx.data(|data| data.get_temp::<bool>(registered).unwrap_or(false)) {
        ctx.data_mut(|data| data.insert_temp(registered, true));
        ctx.on_begin_pass(
            "window_header_moves",
            std::sync::Arc::new(|ui: &mut egui::Ui| keep_windows_to_header_drags(ui.ctx())),
        );
    }
}

/// A pop-out window moves only by its header: a drag of the window that
/// started anywhere else in it is let go before the window can move, so a
/// drag that misses a control in its body leaves it where it is. Runs at the
/// start of each pass, before any window is placed.
pub(in crate::app) fn keep_windows_to_header_drags(ctx: &egui::Context) {
    // Last pass's headers, taken rather than copied: the headers drawn this
    // pass note themselves again, so windows that have closed drop out.
    let headers = ctx
        .data_mut(|data| data.remove_temp::<std::collections::HashMap<egui::Id, egui::Rect>>(window_headers_id()))
        .unwrap_or_default();
    // The drag already let through: the window follows it until it ends.
    let allowed_id = window_headers_id().with("allowed_drag");
    let Some(dragged) = ctx.dragged_id() else {
        ctx.data_mut(|data| data.remove::<egui::Id>(allowed_id));
        return;
    };
    if ctx.data(|data| data.get_temp::<egui::Id>(allowed_id)) == Some(dragged) {
        return;
    }
    let Some(origin) = ctx.input(|input| input.pointer.press_origin()) else {
        return;
    };
    let off_header =
        headers.iter().any(|(layer, header)| dragged == layer.with("move") && !header.contains(origin));
    if off_header {
        ctx.stop_dragging();
    } else {
        ctx.data_mut(|data| data.insert_temp(allowed_id, dragged));
    }
}

/// The height a window header takes from the window's content, before the
/// item spacing below it. A window that budgets its own height (a list that
/// fits the screen) counts this rather than a number of its own.
pub(in crate::app) const WINDOW_HEADER_HEIGHT: f32 = 28.0;

fn draw_icon_window_header_impl(
    ui: &mut Ui,
    title: &str,
    icon: Option<ButtonIcon>,
    open: Option<&mut bool>,
    help: Option<(&str, egui::Id)>,
    toggle: Option<(&str, ButtonIcon, &mut bool)>,
) -> bool {
    const TITLE_ICON_SIZE: f32 = 18.0;
    const TITLE_GAP: f32 = 7.0;

    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), WINDOW_HEADER_HEIGHT),
        Sense::hover(),
    );
    let margin = ui.spacing().window_margin;
    let mut background = rect;
    background.min.x -= f32::from(margin.left);
    background.max.x += f32::from(margin.right);
    background.min.y -= f32::from(margin.top);
    background.max.y += ui.spacing().item_spacing.y * 0.5;
    header_moves_window(ui, background);
    let fill = ui.painter().add(egui::Shape::Noop);
    paint_frame_band(ui, fill, background, ui.visuals().window_corner_radius,
        ui.visuals().window_stroke, foundation_block_bar(), true);
    let font = TextStyle::Heading.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_owned(), font, text_dark());
    // Without Close, About takes its place: as far from the band's side as
    // from its top.
    let help_x = if open.is_some() {
        rect.right() - 34.0
    } else {
        background.right() - background.height() * 0.5
    };
    // The icon and title are centred together; a title without an icon is
    // centred alone.
    let icon_width = if icon.is_some() { TITLE_ICON_SIZE + TITLE_GAP } else { 0.0 };
    let left = rect.center().x - (icon_width + galley.size().x) * 0.5;
    if let Some(icon) = icon {
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(left, background.center().y - TITLE_ICON_SIZE * 0.5),
            Vec2::splat(TITLE_ICON_SIZE),
        );
        paint_button_icon_at(ui, icon, icon_rect, text_dark());
    }
    ui.painter().galley(
        egui::pos2(left + icon_width, background.center().y - galley.size().y * 0.5),
        galley,
        text_dark(),
    );

    // The header's buttons sense drags as well as clicks. The whole band is the
    // window's move handle, and egui hands a drag to the drag-sensing widget
    // under the press: a button that only clicked gave a press-and-drag on Close
    // to the window, which moved, and the click was lost. (The same in
    // `draw_tabbed_window_header`; its tabs stay part of the handle.)
    if let Some(open) = open {
        let close_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 10.0, background.center().y),
            Vec2::splat(20.0),
        );
        let close = ui
            .interact(
                close_rect,
                ui.scope_id().with("window_header_close"),
                Sense::click_and_drag(),
            )
            .on_hover_ui(|ui| {
                ui.label(format!("Close {title}"));
            });
        let cross = close_rect.shrink(5.0);
        let stroke = Stroke::new(1.5_f32, ui.style().interact(&close).fg_stroke.color);
        ui.painter().line_segment([cross.left_top(), cross.right_bottom()], stroke);
        ui.painter().line_segment([cross.right_top(), cross.left_bottom()], stroke);
        if close.clicked() {
            *open = false;
        }
    }
    if let Some((tooltip, icon, on)) = toggle {
        let toggle_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 34.0, background.center().y),
            Vec2::splat(22.0),
        );
        let response = ui
            .interact(toggle_rect, ui.scope_id().with("window_header_toggle"), Sense::click_and_drag())
            .on_hover_text(tooltip);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *on, tooltip));
        if *on {
            ui.painter().rect_filled(toggle_rect, 3.0, ui.visuals().selection.bg_fill);
        } else if response.hovered() {
            ui.painter().rect_filled(toggle_rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        paint_button_icon_at(ui, icon, toggle_rect.shrink(3.0),
            if *on || response.hovered() { text_dark() } else { subtle_dark() });
        if response.clicked() {
            *on = !*on;
        }
    }
    let Some((tooltip, id)) = help else { return false };
    let help_rect = egui::Rect::from_center_size(
        egui::pos2(help_x, background.center().y),
        Vec2::splat(20.0),
    );
    let response = ui.interact(help_rect, id, Sense::click_and_drag()).on_hover_text(tooltip);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
    paint_button_icon_at(ui, ButtonIcon::About, help_rect.shrink(2.0),
        if response.hovered() { text_dark() } else { subtle_dark() });
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window header takes exactly [`WINDOW_HEADER_HEIGHT`] from the window,
    /// the height windows that budget their own content subtract for it.
    #[test]
    fn a_window_header_is_as_tall_as_its_constant() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut taken = 0.0;
        crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::Window::new("Measured").title_bar(false).show(ui.ctx(), |ui| {
                let top = ui.cursor().min.y;
                WindowHeader::new("Measured").icon(ButtonIcon::Recent).no_gap().draw(ui);
                taken = ui.cursor().min.y - top - ui.spacing().item_spacing.y;
            });
        });
        assert_eq!(taken, WINDOW_HEADER_HEIGHT);
    }

    /// A pop-out window moves when its header is dragged, and stays put when
    /// a drag starts in its body.
    #[test]
    fn pop_out_windows_move_only_by_their_headers() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>| {
            time += 1.0 / 60.0;
            let mut rect = egui::Rect::NOTHING;
            crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                    time: Some(time),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    let mut open = true;
                    rect = egui::Window::new("Dragged")
                        .title_bar(false)
                        .default_pos(egui::pos2(100.0, 100.0))
                        .default_size(Vec2::new(400.0, 300.0))
                        .show(ui.ctx(), |ui| {
                            WindowHeader::new("Dragged").icon(ButtonIcon::Find).close(&mut open).no_gap().draw(ui);
                            ui.allocate_space(Vec2::new(380.0, 240.0));
                        })
                        .unwrap()
                        .response
                        .rect;
                },
            );
            rect
        };
        let drag = |frame: &mut dyn FnMut(Vec<egui::Event>) -> egui::Rect, from: egui::Pos2| {
            let to = from + Vec2::new(150.0, 80.0);
            let press = |pos, pressed| crate::app::loose_fixture::primary(pos, pressed);
            frame(vec![egui::Event::PointerMoved(from)]);
            frame(vec![press(from, true)]);
            for step in 1..=10 {
                frame(vec![egui::Event::PointerMoved(from + (to - from) * (step as f32 / 10.0))]);
            }
            frame(vec![press(to, false)]);
            frame(Vec::new());
            frame(Vec::new())
        };
        frame(Vec::new());
        let start = frame(Vec::new());

        let body = drag(&mut frame, start.center() + Vec2::new(0.0, 60.0));
        assert_eq!(body.min, start.min, "a drag in the body leaves the window put");

        let header = drag(&mut frame, start.left_top() + Vec2::new(40.0, 12.0));
        assert_eq!(header.min, start.min + Vec2::new(150.0, 80.0), "a drag on the header moves it");

        // A press on the header's Close button belongs to the button: dragging
        // off it leaves the window where it is, rather than moving it and losing
        // the click. The button sits 10 points in from the header's right edge,
        // inside the window's margin, on the band's centre line.
        let margin = ctx.global_style().spacing.window_margin;
        let close = egui::pos2(
            header.right() - f32::from(margin.right) - 10.0,
            header.top() + f32::from(margin.top) + 10.0,
        );
        let off_close = drag(&mut frame, close);
        assert_eq!(off_close.min, header.min, "a drag that started on Close moved the window");
    }

    /// A closed window's header is not kept: the map of headers is rebuilt
    /// each pass from the windows still drawing one.
    #[test]
    fn a_closed_windows_header_is_forgotten() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let frame = |show: bool| {
            crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                if show {
                    let mut open = true;
                    egui::Window::new("Closing").title_bar(false).show(ui.ctx(), |ui| {
                        WindowHeader::new("Closing").icon(ButtonIcon::Find).close(&mut open).no_gap().draw(ui);
                    });
                }
            });
        };
        let headers = || {
            ctx.data(|data| {
                data.get_temp::<std::collections::HashMap<egui::Id, egui::Rect>>(window_headers_id())
                    .map_or(0, |headers| headers.len())
            })
        };
        frame(true);
        assert_eq!(headers(), 1);
        frame(false);
        assert_eq!(headers(), 0, "the closed window's header is still noted");
    }

    /// A window [`WindowHeader::show`] builds has the header and then
    /// [`WINDOW_HEADER_GAP`] above its body, as the windows did by hand; a
    /// header told to leave no gap (the disagreeing case) puts the body
    /// exactly that much higher.
    #[test]
    fn a_header_window_leaves_its_gap_above_the_body() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        // The body's start below the content's top edge.
        let measure = |header: WindowHeader<'_>| {
            let (mut header, mut offset) = (Some(header), f32::NAN);
            crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                let Some(header) = header.take() else { return };
                header.show(ui.ctx(), |window| window.id(egui::Id::unique("gap_measure")), |ui| {
                    offset = ui.cursor().min.y - ui.max_rect().min.y;
                });
            });
            offset
        };
        let spacing = ctx.global_style().spacing.item_spacing.y;
        let with_gap = measure(WindowHeader::new("Gap").icon(ButtonIcon::Find));
        let without = measure(WindowHeader::new("Gap").icon(ButtonIcon::Find).no_gap());
        assert_eq!(without, WINDOW_HEADER_HEIGHT + spacing, "the header's own height and spacing");
        assert_eq!(with_gap - without, WINDOW_HEADER_GAP, "the gap below the header");
    }

    /// [`WindowHeader::show`] names the window with the header's title, so a
    /// window without an id is the one its title makes, and
    /// [`WindowHeader::window_title`] names it otherwise.
    #[test]
    fn a_header_window_is_named_by_its_title_unless_given_its_own() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            WindowHeader::new("Header Only").show(ui.ctx(), |window| window, |_| {});
            WindowHeader::new("Shown Header").window_title("Own Window Title").show(ui.ctx(), |window| window, |_| {});
        });
        // The id egui's Window::new makes from a title: of its atoms' text,
        // an Option<Cow<str>>, which hashes unlike the bare str.
        let area = |title: &str| {
            let id = egui::Id::unique(egui::IntoAtoms::into_atoms(title).text());
            ctx.memory(|memory| memory.area_rect(id).is_some())
        };
        assert!(area("Header Only"), "a header's title names its window");
        assert!(area("Own Window Title"), "the window's own title names it");
        assert!(!area("Shown Header"), "the header's title named a window given its own");
    }

    /// Every window that hides egui's title bar draws its header through
    /// [`WindowHeader::show`], which hides it, rather than repeating the
    /// title and the builder calls. The files listed draw a header some
    /// other way: from a body shared with their tests, or a header of their
    /// own (Find's tabs, Tool Commands' bar, the Function Editor's header
    /// painted after its content width is known).
    #[test]
    fn windows_hide_the_title_bar_only_through_the_header_builder() {
        const OWN_HEADERS: &[&str] = &[
            "ui_kit/window_header.rs",
            "search/find_window.rs",
            "kits/tool_commands_window.rs",
            "editor/function_editor/mod.rs",
            "shell/settings.rs",
            "shell/theme_editor.rs",
            "tag_ops/rename_tag_window.rs",
            "tag_ops/loose_folder_rename_window.rs",
        ];
        let offenders: Vec<String> = crate::app::source_scan::app_product_sources()
            .into_iter()
            .filter(|(rel, code)| code.contains(".title_bar(false)") && !OWN_HEADERS.contains(&rel.as_str()))
            .map(|(rel, _)| rel)
            .collect();
        assert!(offenders.is_empty(), "windows hiding the title bar by hand: {offenders:?}");
        let listed_without_cause: Vec<&&str> = OWN_HEADERS
            .iter()
            .filter(|rel| {
                !crate::app::source_scan::app_product_sources()
                    .iter()
                    .any(|(path, code)| path == **rel && code.contains(".title_bar(false)"))
            })
            .collect();
        assert!(listed_without_cause.is_empty(), "listed but no longer hiding a title bar: {listed_without_cause:?}");
    }
}

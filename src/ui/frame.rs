//! The borderless window: with no title bar it is moved by dragging the top
//! or bottom bar, closed from a button there, and (outside macOS, which still does
//! it) resized from its edges.

use super::*;

use egui::ResizeDirection;

/// How close to the window's edge the pointer has to be to resize it.
const EDGE: f32 = 5.0;

/// The strips along `window`'s edges and corners, `edge` thick, and which
/// way each one resizes.
pub(super) fn edge_rects(window: Rect, edge: f32) -> [(ResizeDirection, Rect); 8] {
    let (l, r, t, b) = (window.left(), window.right(), window.top(), window.bottom());
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1));
    [
        (ResizeDirection::NorthWest, rect(l, t, l + edge, t + edge)),
        (ResizeDirection::NorthEast, rect(r - edge, t, r, t + edge)),
        (ResizeDirection::SouthWest, rect(l, b - edge, l + edge, b)),
        (ResizeDirection::SouthEast, rect(r - edge, b - edge, r, b)),
        (ResizeDirection::North, rect(l + edge, t, r - edge, t + edge)),
        (ResizeDirection::South, rect(l + edge, b - edge, r - edge, b)),
        (ResizeDirection::West, rect(l, t + edge, l + edge, b - edge)),
        (ResizeDirection::East, rect(r - edge, t + edge, r, b - edge)),
    ]
}

fn resize_cursor(dir: ResizeDirection) -> egui::CursorIcon {
    match dir {
        ResizeDirection::North | ResizeDirection::South => egui::CursorIcon::ResizeVertical,
        ResizeDirection::East | ResizeDirection::West => egui::CursorIcon::ResizeHorizontal,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => egui::CursorIcon::ResizeNeSw,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => egui::CursorIcon::ResizeNwSe,
    }
}

/// A hand cursor over `resp`, and dragging it moves the window.
fn move_window_with(ui: &Ui, resp: &egui::Response) {
    if resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    // On press, not after the pointer has moved: the system takes over the
    // drag from here, and must get it while the button is still down.
    if resp.hovered() && ui.input(|i| i.pointer.primary_pressed()) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

/// Shows or hides the title bar and frame.
pub(super) fn apply_borderless(ctx: &egui::Context, on: bool) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!on));
}

impl App {
    /// Grab handles on the edges of a borderless window. macOS resizes
    /// borderless windows itself; elsewhere the app has to.
    pub(super) fn resize_edges(&self, ctx: &egui::Context) {
        if !self.settings.borderless || cfg!(target_os = "macos") {
            return;
        }
        for (i, (dir, r)) in edge_rects(ctx.content_rect(), EDGE).into_iter().enumerate() {
            egui::Area::new(Id::unique(("resize edge", i)))
                .order(egui::Order::Foreground)
                .fixed_pos(r.min)
                .show(ctx, |ui| {
                    let (_, resp) = ui.allocate_exact_size(r.size(), Sense::drag());
                    if resp.hovered() {
                        ctx.set_cursor_icon(resize_cursor(dir));
                        if ui.input(|i| i.pointer.primary_pressed()) {
                            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
                        }
                    }
                });
        }
    }

    /// Lets a borderless window be moved by a bar's empty space and padding.
    /// Called before the bar's widgets, which then sit on top of it.
    pub(super) fn drag_area(&self, ui: &mut Ui) {
        if !self.settings.borderless {
            return;
        }
        // Reach into the panel's margin too (clipped to the panel).
        let area = ui.max_rect().expand2(Vec2::new(8.0, 6.0));
        let bar = ui.interact(area, ui.scope_id().with("drag window"), Sense::drag());
        move_window_with(ui, &bar);
    }

    /// The grip at the left of the top bar: a handle that's easy to find.
    pub(super) fn window_grip(&self, ui: &mut Ui) {
        if !self.settings.borderless {
            return;
        }
        let resp = grip(ui).on_hover_text("Drag to move the window");
        move_window_with(ui, &resp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::ResizeDirection as D;

    fn hit(p: Pos2) -> Vec<D> {
        let window = Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 600.0));
        edge_rects(window, 5.0)
            .into_iter()
            .filter(|(_, r)| r.contains(p))
            .map(|(d, _)| d)
            .collect()
    }

    #[test]
    fn corners_and_sides_resize_the_right_way() {
        assert_eq!(hit(Pos2::new(1.0, 1.0)), [D::NorthWest]);
        assert_eq!(hit(Pos2::new(299.0, 1.0)), [D::NorthEast]);
        assert_eq!(hit(Pos2::new(1.0, 599.0)), [D::SouthWest]);
        assert_eq!(hit(Pos2::new(299.0, 599.0)), [D::SouthEast]);
        assert_eq!(hit(Pos2::new(150.0, 1.0)), [D::North]);
        assert_eq!(hit(Pos2::new(150.0, 599.0)), [D::South]);
        assert_eq!(hit(Pos2::new(1.0, 300.0)), [D::West]);
        assert_eq!(hit(Pos2::new(299.0, 300.0)), [D::East]);
    }

    #[test]
    fn the_inside_is_left_alone() {
        assert!(hit(Pos2::new(150.0, 300.0)).is_empty());
        assert!(hit(Pos2::new(6.0, 6.0)).is_empty());
    }
}

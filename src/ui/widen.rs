//! The tab on the window's right edge: in the slim layout it widens the
//! window so the sidebar shows; clicked again it snaps back.

use super::*;

/// How wide the widened window gets the first time: room for the sidebar.
pub(super) const WIDE_W: f32 = 800.0;

/// The left edge for a window `outer` that grows by `extra` points. It
/// grows to the right unless that would leave its screen (`screen_w` wide;
/// screens assumed side by side from x = 0), then to the left.
pub(super) fn widened_left(outer: Rect, extra: f32, screen_w: Option<f32>) -> f32 {
    let Some(w) = screen_w.filter(|w| *w > 0.0) else {
        return outer.min.x;
    };
    let screen_left = (outer.center().x / w).floor() * w;
    let screen_right = screen_left + w;
    if outer.max.x + extra <= screen_right {
        outer.min.x
    } else {
        (screen_right - outer.width() - extra).max(screen_left)
    }
}

impl App {
    /// The tab: shown in the slim layout, and after widening (to go back).
    pub(super) fn widen_tab(&self, ctx: &egui::Context, list: Rect, actions: &mut Vec<Action>) {
        let widen = self.slim;
        if !widen && self.narrow.is_none() {
            return;
        }
        let size = Vec2::new(12.0, 40.0);
        let pos = Pos2::new(list.right() - size.x, list.center().y - size.y / 2.0);
        egui::Area::new(Id::unique("widen"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let tip = if widen {
                    "Widen to show your folders"
                } else {
                    "Back to the narrow size"
                };
                if edge_tab(ui, size, widen).on_hover_text(tip).clicked() {
                    actions.push(if widen { Action::Widen } else { Action::Narrow });
                }
            });
    }

    pub(super) fn widen(&mut self, ctx: &egui::Context) {
        let (outer, inner, monitor) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect, v.monitor_size)
        });
        let (Some(outer), Some(inner)) = (outer, inner) else {
            return;
        };
        let width = self.wide_w.max(inner.width());
        let left = widened_left(outer, width - inner.width(), monitor.map(|m| m.x));
        self.narrow = Some((outer.min.x, inner.width()));
        if left != outer.min.x {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(Pos2::new(left, outer.min.y)));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(width, inner.height())));
    }

    /// Back to the width and left edge from before widening; the height and
    /// top stay as they are now.
    pub(super) fn narrow(&mut self, ctx: &egui::Context) {
        let Some((left, width)) = self.narrow.take() else {
            return;
        };
        let (outer, inner) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
        let (Some(outer), Some(inner)) = (outer, inner) else {
            return;
        };
        if !is_slim(inner.width()) {
            // Next time, widen to the width they left it at.
            self.wide_w = inner.width();
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(Pos2::new(left, outer.min.y)));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(width, inner.height())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, w: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, 100.0), Vec2::new(w, 600.0))
    }

    #[test]
    fn widens_to_the_right_when_there_is_room() {
        assert_eq!(widened_left(rect(100.0, 300.0), 500.0, Some(1440.0)), 100.0);
    }

    #[test]
    fn widens_to_the_left_at_the_screen_edge() {
        // Parked at the right edge: the right edge stays put.
        assert_eq!(widened_left(rect(1140.0, 300.0), 500.0, Some(1440.0)), 640.0);
    }

    #[test]
    fn widens_within_a_second_screen() {
        assert_eq!(
            widened_left(rect(1440.0 + 1140.0, 300.0), 500.0, Some(1440.0)),
            1440.0 + 640.0
        );
    }

    #[test]
    fn wider_than_the_screen_starts_at_its_left() {
        assert_eq!(widened_left(rect(500.0, 300.0), 2000.0, Some(1440.0)), 0.0);
    }

    #[test]
    fn unknown_screen_grows_right() {
        assert_eq!(widened_left(rect(1140.0, 300.0), 500.0, None), 1140.0);
    }
}

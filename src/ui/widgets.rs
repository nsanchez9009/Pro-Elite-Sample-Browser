//! Small hand-drawn widgets.

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use super::{ROW_H, fmt_count, theme};

pub(super) struct NavRow<'a> {
    pub(super) text: &'a str,
    pub(super) count: Option<usize>,
    pub(super) selected: bool,
    pub(super) dimmed: bool,
}

impl<'a> NavRow<'a> {
    pub(super) fn plain(text: &'a str, count: Option<usize>, selected: bool) -> Self {
        Self {
            text,
            count,
            selected,
            dimmed: false,
        }
    }

    pub(super) fn dim(mut self) -> Self {
        self.dimmed = true;
        self
    }

    pub(super) fn show(&self, ui: &mut Ui) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
        let painter = ui.painter();
        if self.selected {
            painter.rect_filled(rect, CornerRadius::same(2), theme::pal().selected);
        } else if resp.hovered() {
            painter.rect_filled(rect, CornerRadius::same(2), theme::pal().hover);
        }
        let color = match (self.selected, self.dimmed) {
            (true, _) => theme::pal().selected_text,
            (false, true) => theme::pal().offline,
            (false, false) => theme::pal().text,
        };
        let x = rect.left() + 4.0;
        let font = FontId::proportional(12.0);
        let count_w = if let Some(n) = self.count {
            let r = painter.text(
                Pos2::new(rect.right() - 4.0, rect.center().y),
                Align2::RIGHT_CENTER,
                fmt_count(n),
                FontId::proportional(10.5),
                if self.selected {
                    theme::pal().selected_text
                } else {
                    theme::pal().section
                },
            );
            r.width() + 8.0
        } else {
            0.0
        };
        let clip = Rect::from_min_max(
            Pos2::new(x, rect.top()),
            Pos2::new(rect.right() - count_w, rect.bottom()),
        );
        painter.with_clip_rect(clip).text(
            Pos2::new(x, rect.center().y),
            Align2::LEFT_CENTER,
            self.text,
            font,
            color,
        );
        resp
    }
}

/// A tag with its count ("Kick 1,203"), highlighted when chosen. A count of
/// 0 is left out, for chips like "Clear".
pub(super) fn tag_chip(ui: &mut Ui, text: &str, count: u32, on: bool, sense: Sense) -> egui::Response {
    let font = FontId::proportional(11.0);
    let (fg, dim) = if on {
        (theme::pal().selected_text, theme::pal().selected_text)
    } else {
        (theme::pal().text, theme::pal().dim)
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(text, 0.0, egui::TextFormat::simple(font.clone(), fg));
    if count > 0 {
        job.append(
            &fmt_count(count as usize),
            5.0,
            egui::TextFormat::simple(font, dim),
        );
    }
    let galley = ui.painter().layout_job(job);
    let pad = Vec2::new(6.0, 2.0);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + 2.0 * pad, sense);
    if ui.is_rect_visible(rect) {
        let fill = match (on, resp.hovered() && sense.senses_click()) {
            (true, _) => theme::pal().selected,
            (false, true) => theme::pal().tag_hover,
            (false, false) => theme::pal().tag_bg,
        };
        ui.painter().rect_filled(rect, CornerRadius::same(3), fill);
        ui.painter().galley(rect.min + pad, galley, fg);
    }
    resp
}

pub(super) const DIE_SIZE: f32 = 16.0;

/// A small cog.
pub(super) fn gear_button(ui: &mut Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let color = if resp.hovered() {
            theme::pal().text
        } else {
            theme::pal().dim
        };
        let p = ui.painter();
        let c = rect.center();
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::TAU / 8.0;
            let dir = Vec2::angled(a);
            p.line_segment([c + dir * 4.5, c + dir * 7.5], Stroke::new(2.2, color));
        }
        p.circle_stroke(c, 4.5, Stroke::new(2.0, color));
    }
    resp
}

/// Play (triangle) or stop (square), dimmed when nothing is selected.
pub(super) fn transport_button(ui: &mut Ui, playing: bool, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() && enabled {
            theme::pal().tag_hover
        } else {
            theme::pal().tag_bg
        };
        let color = if enabled {
            theme::pal().text
        } else {
            theme::pal().offline
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), fill);
        let c = rect.center();
        if playing {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::splat(7.0)),
                CornerRadius::ZERO,
                color,
            );
        } else {
            let pts = vec![
                c + Vec2::new(-3.0, -4.5),
                c + Vec2::new(-3.0, 4.5),
                c + Vec2::new(4.5, 0.0),
            ];
            p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
    }
    resp
}

/// Two arrows chasing each other round, lit while looping is on.
pub(super) fn loop_button(ui: &mut Ui, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, color) = match (on, resp.hovered()) {
            (true, _) => (theme::pal().selected, theme::pal().selected_text),
            (false, true) => (theme::pal().tag_hover, theme::pal().text),
            (false, false) => (theme::pal().tag_bg, theme::pal().dim),
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), fill);
        let c = rect.center();
        let stroke = Stroke::new(1.4, color);
        let (w, h) = (5.0, 3.0);
        // A rounded loop: top line going right, bottom line going left.
        p.line_segment([c + Vec2::new(-w, -h), c + Vec2::new(w, -h)], stroke);
        p.line_segment([c + Vec2::new(w, h), c + Vec2::new(-w, h)], stroke);
        p.line_segment([c + Vec2::new(-w, -h), c + Vec2::new(-w, 0.0)], stroke);
        p.line_segment([c + Vec2::new(w, h), c + Vec2::new(w, 0.0)], stroke);
        let tip = |at: Pos2, dir: f32| {
            vec![
                at + Vec2::new(-2.0 * dir, -2.2),
                at + Vec2::new(-2.0 * dir, 2.2),
                at + Vec2::new(1.6 * dir, 0.0),
            ]
        };
        p.add(egui::Shape::convex_polygon(
            tip(c + Vec2::new(w, -h), 1.0),
            color,
            Stroke::NONE,
        ));
        p.add(egui::Shape::convex_polygon(
            tip(c + Vec2::new(-w, h), -1.0),
            color,
            Stroke::NONE,
        ));
    }
    resp
}

/// The slim layout's "what am I browsing" button, with a drop-down arrow.
pub(super) fn scope_button(ui: &mut Ui, text: &str) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(12.0), theme::pal().text);
    let size = Vec2::new(galley.size().x + 24.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() {
            theme::pal().tag_hover
        } else {
            theme::pal().tag_bg
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), fill);
        let text_pos = rect.left_center() + Vec2::new(8.0, -galley.size().y / 2.0);
        p.galley(text_pos, galley, theme::pal().text);
        sort_arrow(
            p,
            Pos2::new(rect.right() - 9.0, rect.center().y),
            false,
            theme::pal().dim,
        );
    }
    resp
}

/// A tab on the window's right edge with a chevron pointing right (widen)
/// or left (back).
pub(super) fn edge_tab(ui: &mut Ui, size: Vec2, right: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, color) = if resp.hovered() {
            (theme::pal().tag_hover, theme::pal().text)
        } else {
            (theme::pal().tag_bg, theme::pal().dim)
        };
        let p = ui.painter();
        let corners = CornerRadius {
            nw: 4,
            sw: 4,
            ne: 0,
            se: 0,
        };
        p.rect_filled(rect, corners, fill);
        let c = rect.center();
        let dir = if right { 1.0 } else { -1.0 };
        let stroke = Stroke::new(1.6, color);
        p.line_segment(
            [c + Vec2::new(-2.0 * dir, -4.0), c + Vec2::new(2.0 * dir, 0.0)],
            stroke,
        );
        p.line_segment(
            [c + Vec2::new(2.0 * dir, 0.0), c + Vec2::new(-2.0 * dir, 4.0)],
            stroke,
        );
    }
    resp
}

/// Six dots: a handle that moves the borderless window.
pub(super) fn grip(ui: &mut Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(14.0, 20.0), Sense::drag());
    if ui.is_rect_visible(rect) {
        let active = resp.hovered() || resp.dragged();
        let p = ui.painter();
        if active {
            p.rect_filled(rect, CornerRadius::same(3), theme::pal().tag_hover);
        }
        let color = if active {
            theme::pal().text
        } else {
            theme::pal().dim
        };
        let c = rect.center();
        for dx in [-2.5, 2.5] {
            for dy in [-5.0, 0.0, 5.0] {
                p.circle_filled(c + Vec2::new(dx, dy), 1.4, color);
            }
        }
    }
    resp
}

/// An × that closes the window, for the borderless window.
pub(super) fn close_button(ui: &mut Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let color = if resp.hovered() {
            theme::pal().heart
        } else {
            theme::pal().dim
        };
        let p = ui.painter();
        let c = rect.center();
        let stroke = Stroke::new(1.6, color);
        p.line_segment([c + Vec2::new(-4.5, -4.5), c + Vec2::new(4.5, 4.5)], stroke);
        p.line_segment([c + Vec2::new(4.5, -4.5), c + Vec2::new(-4.5, 4.5)], stroke);
    }
    resp
}

/// A pushpin; lit while the window is kept on top.
pub(super) fn pin_button(ui: &mut Ui, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, color) = match (on, resp.hovered()) {
            (true, _) => (theme::pal().selected, theme::pal().selected_text),
            (false, true) => (theme::pal().tag_hover, theme::pal().text),
            (false, false) => (theme::pal().tag_bg, theme::pal().dim),
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), fill);
        let c = rect.center();
        // Head, flared collar, then the needle.
        p.rect_filled(
            Rect::from_min_max(c + Vec2::new(-2.5, -6.0), c + Vec2::new(2.5, -4.5)),
            CornerRadius::ZERO,
            color,
        );
        p.add(egui::Shape::convex_polygon(
            vec![
                c + Vec2::new(-1.5, -4.5),
                c + Vec2::new(1.5, -4.5),
                c + Vec2::new(4.0, 1.0),
                c + Vec2::new(-4.0, 1.0),
            ],
            color,
            Stroke::NONE,
        ));
        p.line_segment(
            [c + Vec2::new(0.0, 1.0), c + Vec2::new(0.0, 6.5)],
            Stroke::new(1.4, color),
        );
    }
    resp
}

/// A heart centred on `c`, `r` wide each side; outlined unless `filled`.
pub(super) fn draw_heart(p: &egui::Painter, c: Pos2, r: f32, color: Color32, filled: bool) {
    // The classic heart curve, sampled; y points down on screen.
    let pts: Vec<Pos2> = (0..32)
        .map(|i| {
            let t = i as f32 / 32.0 * std::f32::consts::TAU;
            let x = 16.0 * t.sin().powi(3);
            let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
            c + Vec2::new(x, -y - 2.0) * (r / 16.0)
        })
        .collect();
    if filled {
        // Not convex: fill as a fan of triangles from the centre.
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(c, color);
        for &q in &pts {
            mesh.colored_vertex(q, color);
        }
        let n = pts.len() as u32;
        for i in 0..n {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
        }
        p.add(mesh);
    } else {
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.2, color)));
    }
}

/// The favorites filter chip: a heart and how many favorites it would show.
pub(super) fn heart_chip(ui: &mut Ui, count: u32, on: bool) -> egui::Response {
    let font = FontId::proportional(11.0);
    let text = if count > 0 {
        fmt_count(count as usize)
    } else {
        String::new()
    };
    let galley = ui.painter().layout_no_wrap(
        text,
        font,
        if on {
            theme::pal().selected_text
        } else {
            theme::pal().dim
        },
    );
    let w = 22.0
        + if galley.size().x > 0.0 {
            galley.size().x + 4.0
        } else {
            0.0
        };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = match (on, resp.hovered()) {
            (true, _) => theme::pal().selected,
            (false, true) => theme::pal().tag_hover,
            (false, false) => theme::pal().tag_bg,
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), fill);
        let heart = if on {
            theme::pal().selected_text
        } else {
            theme::pal().heart
        };
        draw_heart(
            p,
            Pos2::new(rect.left() + 11.0, rect.center().y),
            5.0,
            heart,
            true,
        );
        p.galley(
            Pos2::new(rect.left() + 20.0, rect.center().y - galley.size().y / 2.0),
            galley,
            theme::pal().dim,
        );
    }
    resp
}

/// A die face, lit while the list is shuffled.
pub(super) fn die_button(ui: &mut Ui, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(DIE_SIZE), Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, pip) = match (on, resp.hovered()) {
            (true, _) => (theme::pal().selected, theme::pal().selected_text),
            (false, true) => (theme::pal().tag_hover, theme::pal().text),
            (false, false) => (theme::pal().tag_bg, theme::pal().text),
        };
        let p = ui.painter();
        p.rect_filled(rect.shrink(1.0), CornerRadius::same(3), fill);
        let c = rect.center();
        let d = DIE_SIZE * 0.24;
        for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (0.0, 0.0), (-1.0, 1.0), (1.0, 1.0)] {
            p.circle_filled(c + Vec2::new(dx * d, dy * d), 1.4, pip);
        }
    }
    resp
}

pub(super) fn sort_arrow(painter: &egui::Painter, center: Pos2, ascending: bool, color: Color32) {
    let (w, h) = (3.5, 2.5);
    let dir = if ascending { -1.0 } else { 1.0 };
    let points = vec![
        Pos2::new(center.x - w, center.y - dir * h),
        Pos2::new(center.x + w, center.y - dir * h),
        Pos2::new(center.x, center.y + dir * h),
    ];
    painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

pub(super) fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(egui::RichText::new(title).color(theme::pal().section).size(11.0));
    ui.add_space(3.0);
}

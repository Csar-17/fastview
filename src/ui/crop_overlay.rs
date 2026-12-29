//! Superposición interactiva de recorte y vista previa de anotaciones sobre el lienzo.

use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, FontId, Painter, Pos2, Rect, Shape, Stroke,
    StrokeKind, Ui, pos2, vec2,
};

use super::ACCENT;
use crate::editor::{AspectRatio, CropRect, EditOp, EditTool};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HandleKind {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl HandleKind {
    const ALL: &[Self] = &[
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Right,
        Self::BottomRight,
        Self::Bottom,
        Self::BottomLeft,
        Self::Left,
    ];

    fn cursor(self) -> CursorIcon {
        match self {
            Self::TopLeft | Self::BottomRight => CursorIcon::ResizeNwSe,
            Self::TopRight | Self::BottomLeft => CursorIcon::ResizeNeSw,
            Self::Top | Self::Bottom => CursorIcon::ResizeVertical,
            Self::Left | Self::Right => CursorIcon::ResizeHorizontal,
        }
    }

    fn pos_in(self, rect: Rect) -> Pos2 {
        match self {
            Self::TopLeft => rect.left_top(),
            Self::Top => pos2(rect.center().x, rect.top()),
            Self::TopRight => rect.right_top(),
            Self::Right => pos2(rect.right(), rect.center().y),
            Self::BottomRight => rect.right_bottom(),
            Self::Bottom => pos2(rect.center().x, rect.bottom()),
            Self::BottomLeft => rect.left_bottom(),
            Self::Left => pos2(rect.left(), rect.center().y),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum CropDrag {
    Handle {
        kind: HandleKind,
        orig: (f32, f32, f32, f32),
    },
    Move {
        start_px: (f32, f32),
        orig: (f32, f32, f32, f32),
    },
    NewBox {
        start_px: (f32, f32),
    },
}

#[derive(Clone, Debug)]
pub struct CropOverlayState {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    bounds: (u32, u32),
    drag: Option<CropDrag>,
}

pub struct CropParams {
    pub canvas_rect: Rect,
    pub image_rect: Rect,
    pub aspect: AspectRatio,
    pub allow_primary_drag: bool,
}

impl CropOverlayState {
    pub fn new(bounds: (u32, u32)) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: bounds.0.max(1) as f32,
            h: bounds.1.max(1) as f32,
            bounds,
            drag: None,
        }
    }

    pub fn sync_bounds(&mut self, bounds: (u32, u32), aspect: AspectRatio) {
        if self.bounds != bounds {
            self.reset(bounds, aspect);
        }
    }

    pub fn reset(&mut self, bounds: (u32, u32), aspect: AspectRatio) {
        self.bounds = bounds;
        self.drag = None;
        self.x = 0.0;
        self.y = 0.0;
        self.w = bounds.0.max(1) as f32;
        self.h = bounds.1.max(1) as f32;
        if let Some(ratio) = aspect.ratio(bounds) {
            self.fit_centered_aspect(ratio, bounds);
        }
    }

    pub fn apply_aspect(&mut self, aspect: AspectRatio, bounds: (u32, u32)) {
        self.bounds = bounds;
        self.drag = None;
        if let Some(ratio) = aspect.ratio(bounds) {
            self.fit_centered_aspect(ratio, bounds);
        }
    }

    fn fit_centered_aspect(&mut self, ratio: f32, bounds: (u32, u32)) {
        let bw = bounds.0.max(1) as f32;
        let bh = bounds.1.max(1) as f32;
        let (w, h) = if bw / bh > ratio {
            (bh * ratio, bh)
        } else {
            (bw, bw / ratio)
        };
        self.w = w.clamp(1.0, bw);
        self.h = h.clamp(1.0, bh);
        self.x = ((bw - self.w) * 0.5).clamp(0.0, bw - self.w);
        self.y = ((bh - self.h) * 0.5).clamp(0.0, bh - self.h);
    }

    pub fn to_crop_rect(&self) -> CropRect {
        let bw = self.bounds.0.max(1);
        let bh = self.bounds.1.max(1);
        let x = (self.x.round() as i32).clamp(0, bw as i32 - 1) as u32;
        let y = (self.y.round() as i32).clamp(0, bh as i32 - 1) as u32;
        let w = (self.w.round() as u32).max(1).min(bw - x);
        let h = (self.h.round() as u32).max(1).min(bh - y);
        CropRect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    pub fn is_full_image(&self) -> bool {
        let c = self.to_crop_rect();
        c.x == 0 && c.y == 0 && c.width == self.bounds.0 && c.height == self.bounds.1
    }

    pub fn show(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        response: &egui::Response,
        params: CropParams,
    ) {
        let CropParams {
            canvas_rect,
            image_rect,
            aspect,
            allow_primary_drag,
        } = params;
        let (bw, bh) = (self.bounds.0.max(1), self.bounds.1.max(1));
        let ratio = aspect.ratio(self.bounds);
        let screen_rect = self.screen_rect(image_rect);

        let hovered_handle = if allow_primary_drag {
            ui.input(|i| i.pointer.hover_pos())
                .and_then(|pos| hit_test_handle(pos, screen_rect))
        } else {
            None
        };

        if allow_primary_drag
            && response.drag_started_by(egui::PointerButton::Primary)
            && let Some(pos) = response.interact_pointer_pos()
        {
            let px = screen_to_pixel(pos, image_rect, (bw, bh));
            if let Some(kind) = hit_test_handle(pos, screen_rect) {
                self.drag = Some(CropDrag::Handle {
                    kind,
                    orig: (self.x, self.y, self.w, self.h),
                });
            } else if screen_rect.contains(pos) && canvas_rect.contains(pos) {
                self.drag = Some(CropDrag::Move {
                    start_px: px,
                    orig: (self.x, self.y, self.w, self.h),
                });
            } else if canvas_rect.contains(pos) && image_rect.contains(pos) {
                self.drag = Some(CropDrag::NewBox { start_px: px });
            }
        }

        if let Some(drag) = self.drag {
            if allow_primary_drag
                && response.dragged_by(egui::PointerButton::Primary)
                && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
            {
                let cur = screen_to_pixel(pos, image_rect, (bw, bh));
                match drag {
                    CropDrag::Move { start_px, orig } => {
                        let dx = cur.0 - start_px.0;
                        let dy = cur.1 - start_px.1;
                        self.x = (orig.0 + dx).clamp(0.0, bw as f32 - orig.2);
                        self.y = (orig.1 + dy).clamp(0.0, bh as f32 - orig.3);
                    }
                    CropDrag::Handle { kind, orig } => {
                        self.resize_from_handle(kind, orig, cur, ratio, (bw as f32, bh as f32));
                    }
                    CropDrag::NewBox { start_px } => {
                        let (x, y, w, h) =
                            new_box_from_drag(start_px, cur, ratio, (bw as f32, bh as f32));
                        self.x = x;
                        self.y = y;
                        self.w = w;
                        self.h = h;
                    }
                }
            }
            if !allow_primary_drag
                || response.drag_stopped()
                || !ui.input(|i| i.pointer.primary_down())
            {
                self.drag = None;
            }
        }

        if let Some(drag) = self.drag {
            let icon = match drag {
                CropDrag::Handle { kind, .. } => kind.cursor(),
                CropDrag::Move { .. } => CursorIcon::Move,
                CropDrag::NewBox { .. } => CursorIcon::Crosshair,
            };
            ui.ctx().set_cursor_icon(icon);
        } else if allow_primary_drag
            && response.hovered()
            && !response.context_menu_opened()
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            if let Some(kind) = hovered_handle {
                ui.ctx().set_cursor_icon(kind.cursor());
            } else if screen_rect.contains(pos) {
                ui.ctx().set_cursor_icon(CursorIcon::Move);
            } else if image_rect.contains(pos) {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
        }

        let updated_screen = self.screen_rect(image_rect);
        paint_crop_overlay(
            painter,
            canvas_rect,
            image_rect,
            updated_screen,
            self.to_crop_rect(),
            hovered_handle,
            self.drag,
        );
    }

    fn screen_rect(&self, image_rect: Rect) -> Rect {
        let bw = self.bounds.0.max(1) as f32;
        let bh = self.bounds.1.max(1) as f32;
        let min = pixel_to_screen(self.x, self.y, image_rect, (bw, bh));
        let max = pixel_to_screen(self.x + self.w, self.y + self.h, image_rect, (bw, bh));
        Rect::from_min_max(min, max)
    }

    fn resize_from_handle(
        &mut self,
        kind: HandleKind,
        orig: (f32, f32, f32, f32),
        cur: (f32, f32),
        ratio: Option<f32>,
        bounds: (f32, f32),
    ) {
        let (ox, oy, ow, oh) = orig;
        let (bw, bh) = bounds;
        let cur_x = cur.0.clamp(0.0, bw);
        let cur_y = cur.1.clamp(0.0, bh);

        let Some(r) = ratio else {
            let mut l = ox;
            let mut t = oy;
            let mut r_edge = ox + ow;
            let mut b_edge = oy + oh;
            match kind {
                HandleKind::TopLeft => {
                    l = cur_x.min(r_edge - 1.0);
                    t = cur_y.min(b_edge - 1.0);
                }
                HandleKind::Top => {
                    t = cur_y.min(b_edge - 1.0);
                }
                HandleKind::TopRight => {
                    r_edge = cur_x.max(l + 1.0);
                    t = cur_y.min(b_edge - 1.0);
                }
                HandleKind::Right => {
                    r_edge = cur_x.max(l + 1.0);
                }
                HandleKind::BottomRight => {
                    r_edge = cur_x.max(l + 1.0);
                    b_edge = cur_y.max(t + 1.0);
                }
                HandleKind::Bottom => {
                    b_edge = cur_y.max(t + 1.0);
                }
                HandleKind::BottomLeft => {
                    l = cur_x.min(r_edge - 1.0);
                    b_edge = cur_y.max(t + 1.0);
                }
                HandleKind::Left => {
                    l = cur_x.min(r_edge - 1.0);
                }
            }
            self.x = l.clamp(0.0, bw - 1.0);
            self.y = t.clamp(0.0, bh - 1.0);
            self.w = (r_edge - self.x).clamp(1.0, bw - self.x);
            self.h = (b_edge - self.y).clamp(1.0, bh - self.y);
            return;
        };

        match kind {
            HandleKind::TopLeft
            | HandleKind::TopRight
            | HandleKind::BottomRight
            | HandleKind::BottomLeft => {
                let (ax, ay, sx, sy) = match kind {
                    HandleKind::TopLeft => (ox + ow, oy + oh, -1.0_f32, -1.0_f32),
                    HandleKind::TopRight => (ox, oy + oh, 1.0_f32, -1.0_f32),
                    HandleKind::BottomRight => (ox, oy, 1.0_f32, 1.0_f32),
                    HandleKind::BottomLeft => (ox + ow, oy, -1.0_f32, 1.0_f32),
                    _ => unreachable!(),
                };
                let max_w = if sx > 0.0 { bw - ax } else { ax };
                let max_h = if sy > 0.0 { bh - ay } else { ay };
                let rw = if sx > 0.0 {
                    (cur_x - ax).max(1.0)
                } else {
                    (ax - cur_x).max(1.0)
                };
                let rh = if sy > 0.0 {
                    (cur_y - ay).max(1.0)
                } else {
                    (ay - cur_y).max(1.0)
                };
                let (mut w, mut h) = if rw / r > rh {
                    (rw, rw / r)
                } else {
                    (rh * r, rh)
                };
                if w > max_w {
                    w = max_w;
                    h = w / r;
                }
                if h > max_h {
                    h = max_h;
                    w = h * r;
                }
                w = w.max(1.0).min(max_w.max(1.0));
                h = h.max(1.0).min(max_h.max(1.0));
                self.x = if sx > 0.0 { ax } else { ax - w };
                self.y = if sy > 0.0 { ay } else { ay - h };
                self.w = w;
                self.h = h;
            }
            HandleKind::Top | HandleKind::Bottom => {
                let cx = ox + ow * 0.5;
                let max_w_centered = (2.0 * cx.min(bw - cx)).max(1.0);
                let (ay, sy) = if kind == HandleKind::Top {
                    (oy + oh, -1.0_f32)
                } else {
                    (oy, 1.0_f32)
                };
                let max_h_edge = if sy > 0.0 { bh - ay } else { ay };
                let rh = if sy > 0.0 {
                    (cur_y - ay).max(1.0)
                } else {
                    (ay - cur_y).max(1.0)
                };
                let max_h = max_h_edge.min(max_w_centered / r).max(1.0);
                let h = rh.clamp(1.0, max_h);
                let w = (h * r).clamp(1.0, max_w_centered);
                self.x = (cx - w * 0.5).clamp(0.0, (bw - w).max(0.0));
                self.y = if sy > 0.0 { ay } else { ay - h };
                self.w = w;
                self.h = h;
            }
            HandleKind::Left | HandleKind::Right => {
                let cy = oy + oh * 0.5;
                let max_h_centered = (2.0 * cy.min(bh - cy)).max(1.0);
                let (ax, sx) = if kind == HandleKind::Left {
                    (ox + ow, -1.0_f32)
                } else {
                    (ox, 1.0_f32)
                };
                let max_w_edge = if sx > 0.0 { bw - ax } else { ax };
                let rw = if sx > 0.0 {
                    (cur_x - ax).max(1.0)
                } else {
                    (ax - cur_x).max(1.0)
                };
                let max_w = max_w_edge.min(max_h_centered * r).max(1.0);
                let w = rw.clamp(1.0, max_w);
                let h = (w / r).clamp(1.0, max_h_centered);
                self.x = if sx > 0.0 { ax } else { ax - w };
                self.y = (cy - h * 0.5).clamp(0.0, (bh - h).max(0.0));
                self.w = w;
                self.h = h;
            }
        }
    }
}

fn new_box_from_drag(
    start: (f32, f32),
    cur: (f32, f32),
    ratio: Option<f32>,
    bounds: (f32, f32),
) -> (f32, f32, f32, f32) {
    let (bw, bh) = bounds;
    let sx = if cur.0 >= start.0 { 1.0 } else { -1.0 };
    let sy = if cur.1 >= start.1 { 1.0 } else { -1.0 };
    let rw = (cur.0 - start.0).abs().max(1.0);
    let rh = (cur.1 - start.1).abs().max(1.0);
    let (w, h) = match ratio {
        None => (
            rw.min(if sx > 0.0 { bw - start.0 } else { start.0 })
                .max(1.0),
            rh.min(if sy > 0.0 { bh - start.1 } else { start.1 })
                .max(1.0),
        ),
        Some(r) => {
            let max_w = (if sx > 0.0 { bw - start.0 } else { start.0 }).max(1.0);
            let max_h = (if sy > 0.0 { bh - start.1 } else { start.1 }).max(1.0);
            let (mut w, mut h) = if rw / r > rh {
                (rw, rw / r)
            } else {
                (rh * r, rh)
            };
            if w > max_w {
                w = max_w;
                h = w / r;
            }
            if h > max_h {
                h = max_h;
                w = h * r;
            }
            (w.max(1.0), h.max(1.0))
        }
    };
    let x = if sx > 0.0 { start.0 } else { start.0 - w }.clamp(0.0, (bw - w).max(0.0));
    let y = if sy > 0.0 { start.1 } else { start.1 - h }.clamp(0.0, (bh - h).max(0.0));
    (x, y, w, h)
}

fn hit_test_handle(pos: Pos2, rect: Rect) -> Option<HandleKind> {
    let threshold = 10.0_f32;
    HandleKind::ALL
        .iter()
        .copied()
        .filter_map(|kind| {
            let dist = pos.distance(kind.pos_in(rect));
            (dist <= threshold).then_some((kind, dist))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(kind, _)| kind)
}

fn paint_crop_overlay(
    painter: &Painter,
    canvas_rect: Rect,
    image_rect: Rect,
    crop_screen: Rect,
    crop_px: CropRect,
    hovered_handle: Option<HandleKind>,
    drag: Option<CropDrag>,
) {
    let outer = image_rect.intersect(canvas_rect);
    let inner = crop_screen.intersect(outer);
    let shade = Color32::from_black_alpha(150);

    if inner.top() > outer.top() {
        painter.rect_filled(
            Rect::from_min_max(outer.min, pos2(outer.max.x, inner.top())),
            0,
            shade,
        );
    }
    if inner.bottom() < outer.bottom() {
        painter.rect_filled(
            Rect::from_min_max(pos2(outer.min.x, inner.bottom()), outer.max),
            0,
            shade,
        );
    }
    if inner.left() > outer.left() {
        painter.rect_filled(
            Rect::from_min_max(
                pos2(outer.left(), inner.top()),
                pos2(inner.left(), inner.bottom()),
            ),
            0,
            shade,
        );
    }
    if inner.right() < outer.right() {
        painter.rect_filled(
            Rect::from_min_max(
                pos2(inner.right(), inner.top()),
                pos2(outer.right(), inner.bottom()),
            ),
            0,
            shade,
        );
    }

    let clipped = painter.with_clip_rect(canvas_rect);

    // Regla de tercios sutil dentro del área seleccionada.
    let grid_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 42));
    for frac in [1.0 / 3.0, 2.0 / 3.0] {
        let gx = crop_screen.left() + crop_screen.width() * frac;
        let gy = crop_screen.top() + crop_screen.height() * frac;
        clipped.line_segment(
            [pos2(gx, crop_screen.top()), pos2(gx, crop_screen.bottom())],
            grid_stroke,
        );
        clipped.line_segment(
            [pos2(crop_screen.left(), gy), pos2(crop_screen.right(), gy)],
            grid_stroke,
        );
    }

    clipped.rect_stroke(
        crop_screen,
        0,
        Stroke::new(2.0, Color32::from_black_alpha(120)),
        StrokeKind::Outside,
    );
    let border_color = if drag.is_some() {
        ACCENT
    } else {
        Color32::from_gray(244)
    };
    clipped.rect_stroke(
        crop_screen,
        0,
        Stroke::new(1.5, border_color),
        StrokeKind::Middle,
    );

    let active_handle = match drag {
        Some(CropDrag::Handle { kind, .. }) => Some(kind),
        _ => hovered_handle,
    };

    for &kind in HandleKind::ALL {
        let center = kind.pos_in(crop_screen);
        if !canvas_rect.expand(12.0).contains(center) {
            continue;
        }
        let highlighted = active_handle == Some(kind);
        let fill = if highlighted { ACCENT } else { Color32::WHITE };
        let size = match kind {
            HandleKind::Top | HandleKind::Bottom => vec2(18.0, 5.0),
            HandleKind::Left | HandleKind::Right => vec2(5.0, 18.0),
            _ => vec2(9.0, 9.0),
        };
        let handle_rect = Rect::from_center_size(center, size);
        painter.rect(
            handle_rect,
            2,
            fill,
            Stroke::new(1.0, Color32::from_rgb(15, 17, 21)),
            StrokeKind::Outside,
        );
    }

    let label = format!("{} × {} px", crop_px.width, crop_px.height);
    paint_dimension_pill(painter, canvas_rect, inner, &label);
}

fn paint_dimension_pill(painter: &Painter, canvas_rect: Rect, target: Rect, text: &str) {
    let font = FontId::proportional(11.5);
    let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::from_rgb(235, 240, 246));
    let pill_size = galley.size() + vec2(14.0, 6.0);
    let preferred_y = if target.bottom() + pill_size.y + 10.0 <= canvas_rect.bottom() {
        target.bottom() + 6.0
    } else if target.top() - pill_size.y - 10.0 >= canvas_rect.top() {
        target.top() - pill_size.y - 6.0
    } else {
        (target.bottom() - pill_size.y - 8.0).max(canvas_rect.top() + 8.0)
    };
    let x = (target.center().x - pill_size.x * 0.5).clamp(
        canvas_rect.left() + 8.0,
        (canvas_rect.right() - pill_size.x - 8.0).max(canvas_rect.left() + 8.0),
    );
    let y = preferred_y.clamp(
        canvas_rect.top() + 8.0,
        (canvas_rect.bottom() - pill_size.y - 8.0).max(canvas_rect.top() + 8.0),
    );
    let pill_rect = Rect::from_min_size(pos2(x, y), pill_size);
    painter.rect(
        pill_rect,
        CornerRadius::same(5),
        Color32::from_rgba_unmultiplied(15, 17, 21, 220),
        Stroke::new(1.0, Color32::from_rgb(56, 62, 74)),
        StrokeKind::Inside,
    );
    painter.galley(pill_rect.min + vec2(7.0, 3.0), galley, Color32::WHITE);
}

#[derive(Default)]
pub struct AnnotationOverlayState {
    drag: Option<AnnotationDrag>,
}

pub struct CanvasGeometry {
    pub canvas_rect: Rect,
    pub image_rect: Rect,
    pub img_size: (u32, u32),
}

#[derive(Clone, Copy)]
pub struct AnnotationStyle {
    pub tool: EditTool,
    pub color: [u8; 4],
    pub thickness_px: u32,
    pub pixelate_block_px: u32,
}

#[derive(Clone, Copy)]
struct AnnotationDrag {
    tool: EditTool,
    start_px: (f32, f32),
    current_px: (f32, f32),
}

impl AnnotationOverlayState {
    pub fn clear(&mut self) {
        self.drag = None;
    }

    pub fn show(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        response: &egui::Response,
        geom: CanvasGeometry,
        style: AnnotationStyle,
        allow_primary_drag: bool,
    ) -> Option<EditOp> {
        let CanvasGeometry {
            canvas_rect,
            image_rect,
            img_size,
        } = geom;
        let mut committed = None;
        if allow_primary_drag && response.hovered() && !response.context_menu_opened() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }

        if allow_primary_drag
            && response.drag_started_by(egui::PointerButton::Primary)
            && let Some(pos) = response.interact_pointer_pos()
            && canvas_rect.contains(pos)
            && image_rect.contains(pos)
        {
            let px = screen_to_pixel(pos, image_rect, img_size);
            self.drag = Some(AnnotationDrag {
                tool: style.tool,
                start_px: px,
                current_px: px,
            });
        }

        if let Some(drag) = &mut self.drag {
            if allow_primary_drag
                && response.dragged_by(egui::PointerButton::Primary)
                && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
            {
                drag.current_px = screen_to_pixel(pos, image_rect, img_size);
            }
            if !allow_primary_drag
                || response.drag_stopped()
                || !ui.input(|i| i.pointer.primary_down())
            {
                let d = *drag;
                self.drag = None;
                committed = build_annotation_op(
                    d,
                    style.color,
                    style.thickness_px,
                    style.pixelate_block_px,
                );
            }
        }

        if let Some(drag) = self.drag {
            let clipped = painter.with_clip_rect(canvas_rect);
            paint_annotation_preview(
                &clipped,
                canvas_rect,
                image_rect,
                img_size,
                drag,
                style.color,
                style.thickness_px,
            );
        }

        committed
    }
}

fn build_annotation_op(
    drag: AnnotationDrag,
    color: [u8; 4],
    thickness_px: u32,
    pixelate_block_px: u32,
) -> Option<EditOp> {
    let dx = (drag.current_px.0 - drag.start_px.0).abs();
    let dy = (drag.current_px.1 - drag.start_px.1).abs();
    let x0 = drag.start_px.0.round() as i32;
    let y0 = drag.start_px.1.round() as i32;
    let x1 = drag.current_px.0.round() as i32;
    let y1 = drag.current_px.1.round() as i32;

    match drag.tool {
        EditTool::Rect if dx >= 2.0 && dy >= 2.0 => Some(EditOp::Rect {
            x0,
            y0,
            x1,
            y1,
            color,
            thickness: thickness_px,
        }),
        EditTool::Arrow if (dx * dx + dy * dy).sqrt() >= 4.0 => Some(EditOp::Arrow {
            x0,
            y0,
            x1,
            y1,
            color,
            thickness: thickness_px,
        }),
        EditTool::Pixelate if dx >= 2.0 && dy >= 2.0 => Some(EditOp::Pixelate {
            x0,
            y0,
            x1,
            y1,
            block_size: pixelate_block_px,
        }),
        _ => None,
    }
}

fn paint_annotation_preview(
    painter: &Painter,
    canvas_rect: Rect,
    image_rect: Rect,
    img_size: (u32, u32),
    drag: AnnotationDrag,
    color: [u8; 4],
    thickness_px: u32,
) {
    let img_f = (img_size.0.max(1) as f32, img_size.1.max(1) as f32);
    let a = pixel_to_screen(drag.start_px.0, drag.start_px.1, image_rect, img_f);
    let b = pixel_to_screen(drag.current_px.0, drag.current_px.1, image_rect, img_f);
    let scale = image_rect.width() / img_f.0;
    let screen_stroke_w = (thickness_px as f32 * scale).clamp(1.5, 48.0);
    let col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3]);

    match drag.tool {
        EditTool::Rect => {
            let r = Rect::from_two_pos(a, b);
            painter.rect_stroke(r, 0, Stroke::new(screen_stroke_w, col), StrokeKind::Middle);
        }
        EditTool::Arrow => {
            let dir = b - a;
            let len = dir.length();
            if len >= 2.0 {
                let u = dir / len;
                let p = vec2(-u.y, u.x);
                let head_len = (screen_stroke_w * 3.6).min(len * 0.5).max(3.0);
                let head_half = head_len * 0.54;
                let base = b - u * head_len;
                let shaft_end = b - u * (head_len * 0.72);
                painter.line_segment([a, shaft_end], Stroke::new(screen_stroke_w, col));
                painter.add(Shape::convex_polygon(
                    vec![b, base + p * head_half, base - p * head_half],
                    col,
                    Stroke::NONE,
                ));
            }
        }
        EditTool::Pixelate => {
            let r = Rect::from_two_pos(a, b);
            painter.rect_filled(r, 0, Color32::from_rgba_unmultiplied(15, 17, 21, 115));
            painter.rect_stroke(r, 0, Stroke::new(1.5, ACCENT), StrokeKind::Inside);
            let w = (drag.current_px.0 - drag.start_px.0).abs().round() as u32;
            let h = (drag.current_px.1 - drag.start_px.1).abs().round() as u32;
            if w > 0 && h > 0 {
                paint_dimension_pill(painter, canvas_rect, r, &format!("Pixelar {w} × {h} px"));
            }
        }
        _ => {}
    }
}

pub fn screen_to_pixel(pos: Pos2, image_rect: Rect, img_size: (u32, u32)) -> (f32, f32) {
    let px = ((pos.x - image_rect.left()) / image_rect.width().max(1.0) * img_size.0 as f32)
        .clamp(0.0, img_size.0 as f32);
    let py = ((pos.y - image_rect.top()) / image_rect.height().max(1.0) * img_size.1 as f32)
        .clamp(0.0, img_size.1 as f32);
    (px, py)
}

pub fn pixel_to_screen(px: f32, py: f32, image_rect: Rect, img_size: (f32, f32)) -> Pos2 {
    pos2(
        image_rect.left() + (px / img_size.0.max(1.0)) * image_rect.width(),
        image_rect.top() + (py / img_size.1.max(1.0)) * image_rect.height(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_aspect_fits_bounds_and_clamps_crop() {
        let mut overlay = CropOverlayState::new((1600, 900));
        overlay.apply_aspect(AspectRatio::Square, (1600, 900));
        assert_eq!(
            overlay.to_crop_rect(),
            CropRect {
                x: 350,
                y: 0,
                width: 900,
                height: 900,
            }
        );

        overlay.apply_aspect(AspectRatio::R9_16, (1600, 900));
        let rect = overlay.to_crop_rect();
        assert_eq!(rect.height, 900);
        assert_eq!(rect.width, 506);
        assert!(rect.x + rect.width <= 1600);
    }

    #[test]
    fn maps_coordinates_accurately_under_zoom_and_pan_across_dpi() {
        use crate::viewport::Viewport;

        for dpi in [1.0_f32, 1.5, 2.0] {
            let img_size = (1200_u32, 800_u32);
            let mut view = Viewport::new(img_size.0, img_size.1);
            view.set_canvas(
                Rect::from_min_size(pos2(0.0, 46.0), vec2(1000.0, 640.0)),
                dpi,
            );
            view.zoom_at(3.0, Some(pos2(500.0, 366.0)));
            view.pan(vec2(-140.0, 95.0));

            let image_rect = view.rect();
            let target_px = (340.5_f32, 512.25_f32);
            let screen = pixel_to_screen(
                target_px.0,
                target_px.1,
                image_rect,
                (img_size.0 as f32, img_size.1 as f32),
            );
            let recovered = screen_to_pixel(screen, image_rect, img_size);
            assert!((recovered.0 - target_px.0).abs() < 0.01);
            assert!((recovered.1 - target_px.1).abs() < 0.01);

            // Anotación sobre píxeles reales con zoom y paneo activos.
            let p1 = pixel_to_screen(100.0, 200.0, image_rect, (1200.0, 800.0));
            let p2 = pixel_to_screen(450.0, 620.0, image_rect, (1200.0, 800.0));
            let drag = AnnotationDrag {
                tool: EditTool::Rect,
                start_px: screen_to_pixel(p1, image_rect, img_size),
                current_px: screen_to_pixel(p2, image_rect, img_size),
            };
            let op = build_annotation_op(drag, [110, 218, 206, 255], 4, 12).unwrap();
            assert_eq!(
                op,
                EditOp::Rect {
                    x0: 100,
                    y0: 200,
                    x1: 450,
                    y1: 620,
                    color: [110, 218, 206, 255],
                    thickness: 4,
                }
            );
        }
    }
}

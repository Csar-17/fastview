//! Íconos vectoriales minimalistas dibujados con `egui::Painter` sin dependencias SVG.

use std::f32::consts::PI;

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    OpenFolder,
    Prev,
    Next,
    Fit,
    ActualSize,
    RotateLeft,
    RotateRight,
    Checkerboard,
    Copy,
    RevealFolder,
    More,
    HideBar,
    ShowBar,
    Fullscreen,
    DefaultApp,
    ExternalApps,
    RemoveAssoc,
    Edit,
    Crop,
    Transform,
    FlipH,
    FlipV,
    Straighten,
    RectTool,
    ArrowTool,
    Pixelate,
    Undo,
    Redo,
    Revert,
    Save,
    SaveAs,
    Check,
    Trash,
    Play,
    Pause,
    SortName,
    SortDate,
}

pub fn paint(icon: Icon, painter: &Painter, rect: Rect, color: Color32) {
    let side = rect.width().min(rect.height());
    let square = Rect::from_center_size(rect.center(), vec2(side, side));
    let w = (side * 0.095).clamp(1.25, 2.1);
    let stroke = Stroke::new(w, color);
    let p = |x: f32, y: f32| pos2(square.left() + x * side, square.top() + y * side);

    match icon {
        Icon::OpenFolder => {
            let pts = vec![
                p(0.12, 0.24),
                p(0.39, 0.24),
                p(0.47, 0.34),
                p(0.88, 0.34),
                p(0.88, 0.78),
                p(0.12, 0.78),
            ];
            painter.add(Shape::closed_line(pts, stroke));
        }
        Icon::Prev => {
            painter.line(vec![p(0.62, 0.22), p(0.34, 0.50), p(0.62, 0.78)], stroke);
        }
        Icon::Next => {
            painter.line(vec![p(0.38, 0.22), p(0.66, 0.50), p(0.38, 0.78)], stroke);
        }
        Icon::Fit => {
            for corner in [
                vec![p(0.14, 0.34), p(0.14, 0.14), p(0.34, 0.14)],
                vec![p(0.66, 0.14), p(0.86, 0.14), p(0.86, 0.34)],
                vec![p(0.86, 0.66), p(0.86, 0.86), p(0.66, 0.86)],
                vec![p(0.34, 0.86), p(0.14, 0.86), p(0.14, 0.66)],
            ] {
                painter.line(corner, stroke);
            }
            painter.rect_stroke(
                Rect::from_min_max(p(0.33, 0.33), p(0.67, 0.67)),
                1.5,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
        }
        Icon::ActualSize => {
            painter.line(vec![p(0.20, 0.34), p(0.28, 0.25), p(0.28, 0.75)], stroke);
            painter.line(vec![p(0.20, 0.75), p(0.36, 0.75)], stroke);
            let r = (side * 0.055).clamp(1.0, 1.8);
            painter.circle_filled(p(0.50, 0.38), r, color);
            painter.circle_filled(p(0.50, 0.63), r, color);
            painter.line(vec![p(0.65, 0.34), p(0.73, 0.25), p(0.73, 0.75)], stroke);
            painter.line(vec![p(0.65, 0.75), p(0.81, 0.75)], stroke);
        }
        Icon::RotateLeft => paint_rotate(painter, square, stroke, false),
        Icon::RotateRight => paint_rotate(painter, square, stroke, true),
        Icon::Checkerboard => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.16, 0.16), p(0.84, 0.84)),
                2.0,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            let soft = Color32::from_rgba_unmultiplied(
                color.r(),
                color.g(),
                color.b(),
                (u16::from(color.a()) * 2 / 3) as u8,
            );
            for row in 0..3 {
                for col in 0..3 {
                    if (row + col) % 2 == 0 {
                        let x0 = 0.20 + col as f32 * 0.20;
                        let y0 = 0.20 + row as f32 * 0.20;
                        painter.rect_filled(
                            Rect::from_min_max(p(x0, y0), p(x0 + 0.20, y0 + 0.20)),
                            0.0,
                            soft,
                        );
                    }
                }
            }
        }
        Icon::Copy => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.36, 0.36), p(0.84, 0.84)),
                2.0,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            painter.line(vec![p(0.64, 0.22), p(0.20, 0.22), p(0.20, 0.66)], stroke);
        }
        Icon::RevealFolder => {
            let folder = vec![
                p(0.12, 0.26),
                p(0.37, 0.26),
                p(0.45, 0.35),
                p(0.86, 0.35),
                p(0.86, 0.78),
                p(0.12, 0.78),
            ];
            painter.add(Shape::closed_line(folder, stroke));
            painter.line_segment([p(0.46, 0.65), p(0.70, 0.45)], stroke);
            painter.line(vec![p(0.54, 0.45), p(0.70, 0.45), p(0.70, 0.61)], stroke);
        }
        Icon::More => {
            let r = (side * 0.075).clamp(1.2, 2.0);
            for x in [0.24, 0.50, 0.76] {
                painter.circle_filled(p(x, 0.50), r, color);
            }
        }
        Icon::HideBar | Icon::ShowBar => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.14, 0.16), p(0.86, 0.84)),
                2.0,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            painter.line_segment([p(0.14, 0.34), p(0.86, 0.34)], stroke);
            let chevron = if icon == Icon::HideBar {
                vec![p(0.36, 0.65), p(0.50, 0.49), p(0.64, 0.65)]
            } else {
                vec![p(0.36, 0.50), p(0.50, 0.66), p(0.64, 0.50)]
            };
            painter.line(chevron, stroke);
        }
        Icon::Fullscreen => {
            for (corner, diag) in [
                (
                    vec![p(0.15, 0.35), p(0.15, 0.15), p(0.35, 0.15)],
                    [p(0.15, 0.15), p(0.38, 0.38)],
                ),
                (
                    vec![p(0.65, 0.15), p(0.85, 0.15), p(0.85, 0.35)],
                    [p(0.85, 0.15), p(0.62, 0.38)],
                ),
                (
                    vec![p(0.85, 0.65), p(0.85, 0.85), p(0.65, 0.85)],
                    [p(0.85, 0.85), p(0.62, 0.62)],
                ),
                (
                    vec![p(0.35, 0.85), p(0.15, 0.85), p(0.15, 0.65)],
                    [p(0.15, 0.85), p(0.38, 0.62)],
                ),
            ] {
                painter.line(corner, stroke);
                painter.line_segment(diag, stroke);
            }
        }
        Icon::DefaultApp => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.16, 0.16), p(0.84, 0.84)),
                2.5,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            painter.line(vec![p(0.31, 0.52), p(0.44, 0.65), p(0.69, 0.37)], stroke);
        }
        Icon::ExternalApps => {
            painter.line(
                vec![
                    p(0.50, 0.20),
                    p(0.18, 0.20),
                    p(0.18, 0.82),
                    p(0.80, 0.82),
                    p(0.80, 0.50),
                ],
                stroke,
            );
            painter.line_segment([p(0.46, 0.54), p(0.82, 0.18)], stroke);
            painter.line(vec![p(0.60, 0.18), p(0.82, 0.18), p(0.82, 0.40)], stroke);
        }
        Icon::RemoveAssoc => {
            painter.circle_stroke(p(0.50, 0.50), side * 0.34, stroke);
            painter.line_segment([p(0.34, 0.50), p(0.66, 0.50)], stroke);
        }
        Icon::Edit => {
            painter.add(Shape::closed_line(
                vec![
                    p(0.18, 0.82),
                    p(0.22, 0.62),
                    p(0.68, 0.16),
                    p(0.84, 0.32),
                    p(0.38, 0.78),
                ],
                stroke,
            ));
            painter.line_segment([p(0.58, 0.26), p(0.74, 0.42)], stroke);
        }
        Icon::Crop => {
            painter.line(vec![p(0.28, 0.14), p(0.28, 0.72), p(0.86, 0.72)], stroke);
            painter.line(vec![p(0.14, 0.28), p(0.72, 0.28), p(0.72, 0.86)], stroke);
        }
        Icon::Transform => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.18, 0.22), p(0.66, 0.70)),
                2.0,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            painter.line(vec![p(0.42, 0.84), p(0.82, 0.84), p(0.82, 0.42)], stroke);
        }
        Icon::FlipH => {
            painter.line_segment([p(0.50, 0.16), p(0.50, 0.84)], stroke);
            painter.add(Shape::closed_line(
                vec![p(0.16, 0.28), p(0.38, 0.50), p(0.16, 0.72)],
                stroke,
            ));
            painter.add(Shape::closed_line(
                vec![p(0.84, 0.28), p(0.62, 0.50), p(0.84, 0.72)],
                stroke,
            ));
        }
        Icon::FlipV => {
            painter.line_segment([p(0.16, 0.50), p(0.84, 0.50)], stroke);
            painter.add(Shape::closed_line(
                vec![p(0.28, 0.16), p(0.50, 0.38), p(0.72, 0.16)],
                stroke,
            ));
            painter.add(Shape::closed_line(
                vec![p(0.28, 0.84), p(0.50, 0.62), p(0.72, 0.84)],
                stroke,
            ));
        }
        Icon::Straighten => {
            painter.line_segment([p(0.14, 0.76), p(0.86, 0.76)], stroke);
            painter.line_segment([p(0.18, 0.56), p(0.82, 0.34)], stroke);
            painter.circle_filled(p(0.50, 0.45), (side * 0.08).clamp(1.2, 2.2), color);
        }
        Icon::RectTool => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.18, 0.22), p(0.82, 0.78)),
                2.0,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
        }
        Icon::ArrowTool => {
            painter.line_segment([p(0.20, 0.80), p(0.80, 0.20)], stroke);
            painter.line(vec![p(0.46, 0.20), p(0.80, 0.20), p(0.80, 0.54)], stroke);
        }
        Icon::Pixelate => {
            let step = 0.22;
            for row in 0..3 {
                for col in 0..3 {
                    if (row + col) % 2 == 0 {
                        let x0 = 0.17 + col as f32 * step;
                        let y0 = 0.17 + row as f32 * step;
                        painter.rect_filled(
                            Rect::from_min_max(p(x0, y0), p(x0 + step, y0 + step)),
                            1.0,
                            color,
                        );
                    }
                }
            }
        }
        Icon::Undo => {
            painter.line(
                vec![p(0.20, 0.40), p(0.56, 0.40), p(0.78, 0.52), p(0.78, 0.74)],
                stroke,
            );
            painter.line(vec![p(0.36, 0.24), p(0.20, 0.40), p(0.36, 0.56)], stroke);
        }
        Icon::Redo => {
            painter.line(
                vec![p(0.80, 0.40), p(0.44, 0.40), p(0.22, 0.52), p(0.22, 0.74)],
                stroke,
            );
            painter.line(vec![p(0.64, 0.24), p(0.80, 0.40), p(0.64, 0.56)], stroke);
        }
        Icon::Revert => {
            paint_rotate(painter, square, stroke, false);
        }
        Icon::Save => {
            painter.add(Shape::closed_line(
                vec![
                    p(0.18, 0.16),
                    p(0.70, 0.16),
                    p(0.84, 0.30),
                    p(0.84, 0.84),
                    p(0.18, 0.84),
                ],
                stroke,
            ));
            painter.rect_stroke(
                Rect::from_min_max(p(0.32, 0.52), p(0.70, 0.84)),
                1.0,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
        }
        Icon::SaveAs => {
            painter.line(
                vec![
                    p(0.54, 0.18),
                    p(0.20, 0.18),
                    p(0.20, 0.84),
                    p(0.82, 0.84),
                    p(0.82, 0.46),
                ],
                stroke,
            );
            painter.line_segment([p(0.51, 0.18), p(0.51, 0.62)], stroke);
            painter.line(vec![p(0.37, 0.48), p(0.51, 0.62), p(0.65, 0.48)], stroke);
        }
        Icon::Check => {
            painter.line(vec![p(0.20, 0.54), p(0.42, 0.76), p(0.82, 0.26)], stroke);
        }
        Icon::Trash => {
            painter.line_segment([p(0.20, 0.29), p(0.80, 0.29)], stroke);
            painter.line(
                vec![p(0.38, 0.29), p(0.38, 0.17), p(0.62, 0.17), p(0.62, 0.29)],
                stroke,
            );
            painter.line(
                vec![p(0.27, 0.29), p(0.31, 0.84), p(0.69, 0.84), p(0.73, 0.29)],
                stroke,
            );
            painter.line_segment([p(0.43, 0.43), p(0.44, 0.71)], stroke);
            painter.line_segment([p(0.57, 0.43), p(0.56, 0.71)], stroke);
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![p(0.28, 0.18), p(0.80, 0.50), p(0.28, 0.82)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            painter.rect_filled(Rect::from_min_max(p(0.24, 0.20), p(0.41, 0.80)), 1.0, color);
            painter.rect_filled(Rect::from_min_max(p(0.59, 0.20), p(0.76, 0.80)), 1.0, color);
        }
        Icon::SortName => {
            // Flecha descendente a la izquierda + barras de longitud creciente a la derecha.
            painter.line_segment([p(0.26, 0.18), p(0.26, 0.82)], stroke);
            painter.line(vec![p(0.14, 0.68), p(0.26, 0.82), p(0.38, 0.68)], stroke);
            painter.line_segment([p(0.50, 0.26), p(0.66, 0.26)], stroke);
            painter.line_segment([p(0.50, 0.50), p(0.76, 0.50)], stroke);
            painter.line_segment([p(0.50, 0.74), p(0.88, 0.74)], stroke);
        }
        Icon::SortDate => {
            painter.circle_stroke(p(0.50, 0.50), side * 0.34, stroke);
            painter.line(vec![p(0.50, 0.29), p(0.50, 0.52), p(0.66, 0.62)], stroke);
        }
    }
}

fn paint_rotate(painter: &Painter, square: Rect, stroke: Stroke, clockwise: bool) {
    let center = pos2(square.center().x, square.top() + square.height() * 0.54);
    let radius = square.width() * 0.30;
    let steps = 16;
    // Arco de ~230° dejando una apertura superior clara para distinguir la flecha.
    let start = 0.56 * PI;
    let end = -0.72 * PI;

    let map_x = |pt: Pos2| {
        if clockwise {
            pos2(2.0 * square.center().x - pt.x, pt.y)
        } else {
            pt
        }
    };

    let mut arc = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = start + (end - start) * t;
        let pt = center + vec2(angle.cos(), angle.sin()) * radius;
        arc.push(map_x(pt));
    }
    let tip_raw = center + vec2(end.cos(), end.sin()) * radius;
    let tip = map_x(tip_raw);
    painter.line(arc, stroke);

    // Punta de flecha abierta hacia atrás respecto a la tangente en `end`.
    let back = vec2(-end.sin(), end.cos());
    let head = square.width() * 0.25;
    let wing = |deg: f32| {
        let a = deg.to_radians();
        let dir = vec2(
            back.x * a.cos() - back.y * a.sin(),
            back.x * a.sin() + back.y * a.cos(),
        );
        map_x(tip_raw + dir * head)
    };
    painter.line(vec![wing(-44.0), tip, wing(44.0)], stroke);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, LayerId, Order};

    #[test]
    fn paints_all_vector_icons_without_panicking() {
        let ctx = Context::default();
        let painter = ctx.layer_painter(LayerId::new(
            Order::Middle,
            eframe::egui::Id::unique("icons"),
        ));
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(18.0, 18.0));
        for icon in [
            Icon::OpenFolder,
            Icon::Prev,
            Icon::Next,
            Icon::Fit,
            Icon::ActualSize,
            Icon::RotateLeft,
            Icon::RotateRight,
            Icon::Checkerboard,
            Icon::Copy,
            Icon::RevealFolder,
            Icon::More,
            Icon::HideBar,
            Icon::ShowBar,
            Icon::Fullscreen,
            Icon::DefaultApp,
            Icon::ExternalApps,
            Icon::RemoveAssoc,
            Icon::Edit,
            Icon::Crop,
            Icon::Transform,
            Icon::FlipH,
            Icon::FlipV,
            Icon::Straighten,
            Icon::RectTool,
            Icon::ArrowTool,
            Icon::Pixelate,
            Icon::Undo,
            Icon::Redo,
            Icon::Revert,
            Icon::Save,
            Icon::SaveAs,
            Icon::Check,
            Icon::Trash,
            Icon::Play,
            Icon::Pause,
            Icon::SortName,
            Icon::SortDate,
        ] {
            paint(icon, &painter, rect, Color32::WHITE);
        }
    }
}

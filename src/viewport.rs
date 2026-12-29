//! Coordenadas del lienzo en puntos de egui, zoom en píxeles físicos por píxel original.

use eframe::egui::{Pos2, Rect, Vec2, vec2};

#[derive(Clone, Copy)]
enum Scale {
    Fit,
    Manual(f32),
}

#[derive(Clone, Copy)]
pub struct Viewport {
    pixels: Vec2,
    canvas: Rect,
    pixels_per_point: f32,
    scale: Scale,
    offset: Vec2,
    turns: u8,
}

impl Viewport {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            pixels: vec2(width as f32, height as f32),
            canvas: Rect::ZERO,
            pixels_per_point: 1.0,
            scale: Scale::Fit,
            offset: Vec2::ZERO,
            turns: 0,
        }
    }

    pub fn set_canvas(&mut self, canvas: Rect, pixels_per_point: f32) {
        self.canvas = canvas;
        self.pixels_per_point = pixels_per_point;
    }

    pub fn reset(&mut self, width: u32, height: u32) {
        self.pixels = vec2(width as f32, height as f32);
        self.scale = Scale::Fit;
        self.offset = Vec2::ZERO;
        self.turns = 0;
    }

    pub fn fit(&mut self) {
        self.scale = Scale::Fit;
        self.offset = Vec2::ZERO;
    }

    pub fn actual_size(&mut self) {
        self.scale = Scale::Manual(1.0);
        self.offset = Vec2::ZERO;
    }

    pub fn set_zoom(&mut self, target: f32) {
        let old = self.zoom();
        let target = target.clamp(0.0001, 256.0);
        self.offset *= target / old;
        self.scale = Scale::Manual(target);
    }

    pub fn toggle_fit_actual(&mut self) {
        if self.is_fit() {
            self.actual_size();
        } else {
            self.fit();
        }
    }

    pub fn is_fit(&self) -> bool {
        matches!(self.scale, Scale::Fit)
    }

    pub fn is_actual_size(&self) -> bool {
        matches!(self.scale, Scale::Manual(factor) if (factor - 1.0).abs() < 1e-4)
    }

    pub fn zoom(&self) -> f32 {
        match self.scale {
            Scale::Fit if self.canvas.is_positive() => {
                let ratios = self.canvas.size() / self.pixels;
                ratios.x.min(ratios.y) * self.pixels_per_point
            }
            Scale::Fit => 1.0,
            Scale::Manual(factor) => factor,
        }
    }

    pub fn zoom_at(&mut self, factor: f32, cursor: Option<Pos2>) {
        let old = self.zoom();
        // El ajuste de una imagen diminuta ya puede superar el límite manual.
        let new = (old * factor).clamp(old.min(0.0001), old.max(256.0));
        let center = self.canvas.center();
        let anchor = cursor
            .filter(|p| self.canvas.contains(*p))
            .unwrap_or(center);
        // El mismo punto de la imagen debe seguir debajo del cursor.
        let from_center = anchor - center;
        self.offset = from_center + (self.offset - from_center) * (new / old);
        self.scale = Scale::Manual(new);
    }

    pub fn pan(&mut self, delta: Vec2) {
        self.scale = Scale::Manual(self.zoom());
        self.offset += delta;
    }

    pub fn rotate(&mut self, clockwise: bool) {
        self.turns = (self.turns + if clockwise { 1 } else { 3 }) % 4;
        self.pixels = vec2(self.pixels.y, self.pixels.x);
        self.offset = if clockwise {
            vec2(-self.offset.y, self.offset.x)
        } else {
            vec2(self.offset.y, -self.offset.x)
        };
    }

    pub fn turns(&self) -> u8 {
        self.turns
    }

    pub fn rect(&self) -> Rect {
        let size = self.pixels * (self.zoom() / self.pixels_per_point);
        let mut rect = Rect::from_center_size(self.canvas.center() + self.offset, size);
        if self.zoom() == 1.0 {
            // Evita que el filtrado mezcle píxeles en la vista 1:1 con DPI alto.
            let p = self.pixels_per_point;
            let aligned = (rect.min.to_vec2() * p).round() / p;
            rect = Rect::from_min_size(aligned.to_pos2(), size);
        }
        rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn view() -> Viewport {
        let mut view = Viewport::new(1600, 800);
        view.set_canvas(Rect::from_min_size(pos2(10., 40.), vec2(800., 600.)), 1.0);
        view
    }

    #[test]
    fn fit_tracks_window_size_and_preserves_aspect_ratio() {
        let mut view = view();
        assert_eq!(view.rect().size(), vec2(800., 400.));
        assert_eq!(view.rect().center(), view.canvas.center());
        view.set_canvas(Rect::from_min_size(Pos2::ZERO, vec2(900., 300.)), 1.5);
        assert_eq!(view.rect().size(), vec2(600., 300.));
        view.actual_size();
        assert_eq!(view.zoom(), 1.0);
        assert!((view.rect().width() * 1.5 - 1600.).abs() < 0.001);
    }

    #[test]
    fn zoom_keeps_cursor_over_the_same_pixel_after_pan() {
        let mut view = view();
        let initial = view.rect();
        view.pan(vec2(-20., 35.));
        let cursor = pos2(200., 250.);
        let pixel = (cursor - view.rect().min) / view.zoom();
        view.zoom_at(2., Some(cursor));
        assert_eq!(view.zoom(), 1.);
        assert_eq!((cursor - view.rect().min) / view.zoom(), pixel);
        view.fit();
        assert_eq!(view.rect(), initial);
    }

    #[test]
    fn quarter_turns_refit_and_are_reversible() {
        let mut view = view();
        let initial = view.rect();
        view.rotate(true);
        assert_eq!(view.turns(), 1);
        assert_eq!(view.rect().size(), vec2(300., 600.));
        view.rotate(false);
        assert_eq!(view.rect(), initial);
        view.rotate(false);
        assert_eq!(view.turns(), 3);
        view.actual_size();
        assert_eq!(view.rect().size(), vec2(800., 1600.));
    }

    #[test]
    fn reset_clears_pan_rotation_and_restores_centered_fit() {
        let mut view = view();
        view.set_canvas(Rect::from_min_size(pos2(10., 40.), vec2(800., 600.)), 1.5);
        view.pan(vec2(120., -85.));
        view.rotate(true);
        view.zoom_at(1.75, Some(pos2(300., 200.)));
        assert_ne!(view.turns(), 0);
        assert_ne!(view.rect().center(), view.canvas.center());

        view.reset(600, 1200);

        assert_eq!(view.turns(), 0);
        assert_eq!(view.offset, Vec2::ZERO);
        assert_eq!(view.rect().size(), vec2(300., 600.));
        assert_eq!(view.rect().center(), view.canvas.center());
        // Sigue en modo Ajustar cuando cambia el tamaño del lienzo.
        view.set_canvas(Rect::from_min_size(Pos2::ZERO, vec2(400., 400.)), 1.5);
        assert_eq!(view.rect().size(), vec2(200., 400.));
        assert_eq!(view.rect().center(), view.canvas.center());
    }

    #[test]
    fn actual_size_sets_exact_physical_pixels_without_double_dpi_or_stuck_fit() {
        for dpi in [1.0, 1.25, 1.5, 2.0] {
            let mut view = Viewport::new(300, 200);
            view.set_canvas(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.)), dpi);
            // Una imagen pequeña en Fit supera el 200 % al rellenar el lienzo.
            assert!(view.zoom() > 2.5, "Fit zoom con dpi={dpi}");

            view.actual_size();
            assert_eq!(view.zoom(), 1.0);
            let physical = view.rect().size() * dpi;
            assert!((physical.x - 300.).abs() < 0.001);
            assert!((physical.y - 200.).abs() < 0.001);
            assert!((view.rect().center().x - 400.).abs() <= 1.0 / dpi);
            assert!((view.rect().center().y - 300.).abs() <= 1.0 / dpi);
        }
    }

    #[test]
    fn exif_oriented_dimensions_drive_fit_and_actual_size() {
        // Imagen 800x400 tras aplicar orientación EXIF 6 pasa a 400x800.
        let mut view = Viewport::new(400, 800);
        view.set_canvas(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.)), 1.25);
        assert_eq!(view.rect().size(), vec2(300., 600.));
        assert_eq!(view.rect().center(), view.canvas.center());
        view.actual_size();
        assert_eq!(view.zoom(), 1.0);
        assert!((view.rect().width() * 1.25 - 400.).abs() < 0.001);
        assert!((view.rect().height() * 1.25 - 800.).abs() < 0.001);
    }

    #[test]
    fn double_click_toggles_between_fit_and_actual_size() {
        let mut view = view();
        assert!(view.is_fit());
        assert!(!view.is_actual_size());

        view.toggle_fit_actual();
        assert!(!view.is_fit());
        assert!(view.is_actual_size());
        assert_eq!(view.zoom(), 1.0);

        view.toggle_fit_actual();
        assert!(view.is_fit());
        assert!(!view.is_actual_size());

        view.set_zoom(2.0);
        assert_eq!(view.zoom(), 2.0);
        assert!(!view.is_fit());
        assert!(!view.is_actual_size());
        view.toggle_fit_actual();
        assert!(view.is_fit());
    }
}

//! Estado de la imagen, avisos temporales, control de animación y selector de zoom.

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, CursorIcon, FontId, Label, Layout, Popup, RichText, Sense, Stroke, Ui,
    pos2, vec2,
};

use super::icons::{self, Icon};
use super::toolbar;
use crate::{actions::Action, image_loader::Metadata};

pub const HEIGHT: f32 = 30.0;

pub struct Notice {
    text: String,
    color: Color32,
    until: Instant,
}

impl Notice {
    pub fn new(result: Result<&str, String>) -> Self {
        let (text, color, seconds) = match result {
            Ok(message) => (message.to_owned(), super::ACCENT, 2),
            Err(error) => (error, Color32::from_rgb(255, 151, 138), 5),
        };
        Self {
            text,
            color,
            until: Instant::now() + Duration::from_secs(seconds),
        }
    }

    pub fn hint(message: &str) -> Self {
        Self::info(message)
    }

    pub fn info(message: impl Into<String>) -> Self {
        Self {
            text: message.into(),
            color: super::ACCENT,
            until: Instant::now() + Duration::from_secs(4),
        }
    }
}

fn file_size(bytes: u64) -> String {
    let kb = bytes as f64 / 1024.;
    if kb < 1024. {
        format!("{kb:.1} KB")
    } else {
        format!("{:.2} MB", kb / 1024.)
    }
}

pub struct StatusState<'a> {
    pub image: Option<(&'a Metadata, f32, bool)>,
    pub position: usize,
    pub count: usize,
    pub loading: bool,
    pub editing: bool,
    pub anim_playing: bool,
    pub notice: Option<&'a Notice>,
}

pub fn show(ui: &mut Ui, state: StatusState<'_>) -> Option<Action> {
    let StatusState {
        image,
        position,
        count,
        loading,
        editing,
        anim_playing,
        notice,
    } = state;
    let mut action = None;
    egui::Frame::NONE
        .fill(ui.visuals().panel_fill)
        .inner_margin(egui::Margin::symmetric(14, 0))
        .show(ui, |ui| {
            ui.set_height(HEIGHT);
            ui.horizontal_centered(|ui| {
                if count > 0 {
                    ui.label(RichText::new(format!("{position} / {count}")).color(super::ACCENT));
                    ui.separator();
                }
                // Otro evento puede adelantar el repintado. Conserva la fecha de caducidad.
                let notice = notice.filter(|msg| {
                    let remaining = msg.until.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return false;
                    }
                    ui.ctx().request_repaint_after(remaining);
                    true
                });
                if let Some((meta, zoom, is_fit)) = image {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        action = zoom_selector(ui, zoom, is_fit);
                        if meta.is_animated && !editing {
                            ui.separator();
                            if playback_button(ui, anim_playing, ui.available_width() > 420.0) {
                                action = Some(Action::TogglePlayback);
                            }
                        }
                        if ui.available_width() > 490. || notice.is_none() && !loading {
                            ui.separator();
                            ui.label(meta.format);
                            ui.label(file_size(meta.bytes));
                            let (w, h) = meta.original_size;
                            ui.label(format!("{w} × {h}"));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            if !message(ui, notice, loading) {
                                ui.add(Label::new(&meta.name).truncate())
                                    .on_hover_text(meta.path.to_string_lossy());
                            }
                        });
                    });
                } else if !message(ui, notice, loading) {
                    ui.weak("Ctrl+O   Abrir imagen");
                }
            });
        });
    action
}

fn playback_button(ui: &mut Ui, playing: bool, show_label: bool) -> bool {
    let label = if playing { "Pausar" } else { "Animar" };
    let font = FontId::proportional(12.0);
    let galley = show_label.then(|| {
        ui.painter()
            .layout_no_wrap(label.to_owned(), font, Color32::WHITE)
    });
    let width = galley.as_ref().map_or(24.0, |g| g.size().x + 26.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click());
    let hovered = response.hovered();
    let down = response.is_pointer_button_down_on();
    let (fill, stroke, fg) = if playing {
        (
            if down {
                Color32::from_rgb(20, 62, 64)
            } else {
                Color32::from_rgb(24, 72, 74)
            },
            Stroke::new(1.0, super::ACCENT),
            super::ACCENT,
        )
    } else if hovered {
        (
            if down {
                Color32::from_rgb(56, 63, 75)
            } else {
                Color32::from_rgb(42, 47, 56)
            },
            Stroke::new(1.0, Color32::from_rgb(70, 78, 92)),
            super::ACCENT,
        )
    } else {
        (
            Color32::from_rgb(33, 37, 44),
            Stroke::new(1.0, Color32::from_rgb(52, 58, 68)),
            Color32::from_rgb(218, 224, 232),
        )
    };
    ui.painter()
        .rect(rect, 5, fill, stroke, egui::StrokeKind::Inside);
    let icon = if playing { Icon::Pause } else { Icon::Play };
    let icon_center = if galley.is_some() {
        pos2(rect.left() + 11.0, rect.center().y)
    } else {
        rect.center()
    };
    icons::paint(
        icon,
        ui.painter(),
        egui::Rect::from_center_size(icon_center, vec2(11.0, 11.0)),
        fg,
    );
    if let Some(galley) = galley {
        ui.painter().galley(
            pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
    }
    let clicked = response.clicked();
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if playing {
            "Pausar animación (P)"
        } else {
            "Reproducir animación (P)"
        });
    clicked
}

fn zoom_selector(ui: &mut Ui, zoom: f32, is_fit: bool) -> Option<Action> {
    let text = format!("{:.1} %", zoom * 100.0);
    let font = FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(text, font, Color32::WHITE);
    let width = (galley.size().x + 24.0).max(66.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click());
    let popup_open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
    if popup_open || response.hovered() {
        ui.painter()
            .rect_filled(rect, 5, Color32::from_rgb(42, 47, 56));
    }
    let color = if popup_open || response.hovered() {
        super::ACCENT
    } else {
        Color32::from_rgb(225, 230, 238)
    };
    let text_pos = pos2(rect.left() + 8.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, color);
    // Pequeño indicador de menú desplegable hacia arriba.
    let cx = rect.right() - 9.0;
    let cy = rect.center().y;
    ui.painter().line(
        vec![
            pos2(cx - 3.0, cy + 1.5),
            pos2(cx, cy - 1.5),
            pos2(cx + 3.0, cy + 1.5),
        ],
        Stroke::new(1.2, color),
    );

    let mut chosen = None;
    Popup::menu(&response).show(|ui| {
        ui.set_min_width(175.0);
        if toolbar::menu_row(ui, Icon::Fit, "Ajustar", "0", true, is_fit) {
            chosen = Some(Action::Fit);
            ui.close();
        }
        ui.separator();
        for (label, shortcut, target) in [
            ("50%", "", 0.5_f32),
            ("100%", "1", 1.0_f32),
            ("200%", "", 2.0_f32),
            ("400%", "", 4.0_f32),
        ] {
            let active = !is_fit && (zoom - target).abs() < 0.005;
            let icon = if (target - 1.0).abs() < f32::EPSILON {
                Icon::ActualSize
            } else {
                Icon::Fit
            };
            if toolbar::menu_row(ui, icon, label, shortcut, true, active) {
                chosen = Some(if (target - 1.0).abs() < f32::EPSILON {
                    Action::ActualSize
                } else {
                    Action::ZoomTo(target)
                });
                ui.close();
            }
        }
    });
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Opciones de zoom");
    chosen
}

fn message(ui: &mut Ui, notice: Option<&Notice>, loading: bool) -> bool {
    if let Some(msg) = notice {
        ui.add(Label::new(RichText::new(&msg.text).color(msg.color)).truncate())
            .on_hover_text(&msg.text);
    } else if loading {
        ui.label("Cargando…");
    } else {
        return false;
    }
    true
}

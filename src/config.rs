//! Preferencias de la sesión. No se escriben en disco.

use eframe::egui::Color32;

pub struct Config {
    pub background: Color32,
    pub alpha_grid: bool,
    pub toolbar: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            background: Color32::from_rgb(15, 17, 21),
            alpha_grid: true,
            toolbar: true,
        }
    }
}

//! Preferencias de sesión y persistencia TOML opcional (solo al cambiar preferencias).

use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use eframe::egui::Color32;

use crate::editor::{QUICK_COLORS, StrokeSize};

static CONFIG_TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortMode {
    #[default]
    Name,
    ModifiedDesc,
}

impl SortMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::Name => Self::ModifiedDesc,
            Self::ModifiedDesc => Self::Name,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Nombre",
            Self::ModifiedDesc => "Fecha (recientes)",
        }
    }

    fn as_toml(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::ModifiedDesc => "modified_desc",
        }
    }

    fn from_toml(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "name" | "nombre" => Some(Self::Name),
            "modified_desc" | "modified" | "date" | "fecha" => Some(Self::ModifiedDesc),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub background: Color32,
    pub alpha_grid: bool,
    pub toolbar: bool,
    pub sort_mode: SortMode,
    pub last_annotation_color: usize,
    pub last_stroke_size: StrokeSize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            background: Color32::from_rgb(15, 17, 21),
            alpha_grid: true,
            toolbar: true,
            sort_mode: SortMode::Name,
            last_annotation_color: 0,
            last_stroke_size: StrokeSize::Medium,
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let Some(path) = default_config_path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_toml(&raw)
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = default_config_path() else {
            return Err("No se pudo determinar la ruta de configuración".to_owned());
        };
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)
            .map_err(|e| format!("No se pudo crear la carpeta de configuración · {e}"))?;

        let content = self.to_toml();
        let pid = std::process::id();
        let mut tmp_file = None;
        for _ in 0..32 {
            let seq = CONFIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!(".config.tmp-{pid}-{seq}"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => {
                    tmp_file = Some((candidate, file));
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(format!("No se pudo crear configuración temporal · {err}"));
                }
            }
        }
        let Some((tmp_path, mut file)) = tmp_file else {
            return Err("No se pudo reservar archivo temporal para config.toml".to_owned());
        };

        let write_res = file
            .write_all(content.as_bytes())
            .and_then(|()| file.flush())
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(err) = write_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("Error al escribir config.toml · {err}"));
        }

        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("No se pudo guardar config.toml · {err}"));
        }
        Ok(())
    }

    pub fn to_toml(&self) -> String {
        let color = color_to_toml(self.last_annotation_color);
        let stroke = stroke_to_toml(self.last_stroke_size);
        format!(
            "alpha_grid = {}\nshow_toolbar = {}\nsort_mode = \"{}\"\nlast_annotation_color = \"{}\"\nlast_stroke_size = \"{}\"\n",
            self.alpha_grid,
            self.toolbar,
            self.sort_mode.as_toml(),
            color,
            stroke,
        )
    }

    pub fn from_toml(raw: &str) -> Self {
        let mut cfg = Self::default();
        let text = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
        for line in text.lines() {
            let cleaned = strip_toml_comment(line).trim();
            if cleaned.is_empty() || cleaned.starts_with('[') {
                continue;
            }
            let Some((raw_key, raw_val)) = cleaned.split_once('=') else {
                continue;
            };
            let key = raw_key.trim();
            let val = raw_val.trim();
            match key {
                "alpha_grid" => {
                    if let Some(parsed) = parse_toml_bool(val) {
                        cfg.alpha_grid = parsed;
                    }
                }
                "show_toolbar" => {
                    if let Some(parsed) = parse_toml_bool(val) {
                        cfg.toolbar = parsed;
                    }
                }
                "sort_mode" => {
                    if let Some(s) = parse_toml_str(val)
                        && let Some(mode) = SortMode::from_toml(s)
                    {
                        cfg.sort_mode = mode;
                    }
                }
                "last_annotation_color" => {
                    if let Some(idx) = parse_color_value(val) {
                        cfg.last_annotation_color = idx;
                    }
                }
                "last_stroke_size" => {
                    if let Some(s) = parse_toml_str(val)
                        && let Some(size) = stroke_from_toml(s)
                    {
                        cfg.last_stroke_size = size;
                    }
                }
                _ => {}
            }
        }
        cfg
    }
}

pub fn default_config_path() -> Option<PathBuf> {
    let exe_path = std::env::current_exe().ok();
    let appdata = std::env::var_os("APPDATA");
    resolve_config_path(exe_path.as_deref(), appdata.as_deref())
}

pub fn resolve_config_path(exe_path: Option<&Path>, appdata: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(exe_dir) = exe_path.and_then(|p| p.parent())
        && exe_dir.join("portable").is_file()
    {
        return Some(exe_dir.join("config.toml"));
    }
    appdata
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join("fastview").join("config.toml"))
}

fn color_to_toml(idx: usize) -> &'static str {
    match idx.min(QUICK_COLORS.len().saturating_sub(1)) {
        0 => "red",
        1 => "teal",
        2 => "yellow",
        3 => "white",
        4 => "black",
        _ => "red",
    }
}

fn parse_color_value(val: &str) -> Option<usize> {
    if let Some(s) = parse_toml_str(val) {
        return match s.trim().to_ascii_lowercase().as_str() {
            "red" | "rojo" => Some(0),
            "teal" | "verde agua" | "verde_agua" => Some(1),
            "yellow" | "amarillo" => Some(2),
            "white" | "blanco" => Some(3),
            "black" | "negro" => Some(4),
            other => other
                .parse::<usize>()
                .ok()
                .filter(|&i| i < QUICK_COLORS.len()),
        };
    }
    val.parse::<usize>()
        .ok()
        .filter(|&i| i < QUICK_COLORS.len())
}

fn stroke_to_toml(size: StrokeSize) -> &'static str {
    match size {
        StrokeSize::Thin => "thin",
        StrokeSize::Medium => "medium",
        StrokeSize::Thick => "thick",
    }
}

fn stroke_from_toml(value: &str) -> Option<StrokeSize> {
    match value.trim().to_ascii_lowercase().as_str() {
        "thin" | "fino" => Some(StrokeSize::Thin),
        "medium" | "medio" => Some(StrokeSize::Medium),
        "thick" | "grueso" => Some(StrokeSize::Thick),
        _ => None,
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_toml_bool(val: &str) -> Option<bool> {
    match val {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn parse_toml_str(val: &str) -> Option<&str> {
    val.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("config-test-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn resolves_portable_or_appdata_config_path() {
        let dir = TempDir::new("paths");
        let exe = dir.0.join("fastview.exe");
        let appdata = OsString::from(r"C:\Users\Test\AppData\Roaming");

        assert_eq!(
            resolve_config_path(Some(&exe), Some(&appdata)),
            Some(PathBuf::from(
                r"C:\Users\Test\AppData\Roaming\fastview\config.toml"
            ))
        );

        fs::write(dir.0.join("portable"), b"").unwrap();
        assert_eq!(
            resolve_config_path(Some(&exe), Some(&appdata)),
            Some(dir.0.join("config.toml"))
        );
    }

    #[test]
    fn loading_missing_config_does_not_create_files_or_dirs() {
        let dir = TempDir::new("no-write-on-load");
        let missing_path = dir.0.join("nested").join("config.toml");
        let cfg = Config::load_from(&missing_path);
        assert_eq!(cfg, Config::default());
        assert!(!missing_path.exists());
        assert!(!missing_path.parent().unwrap().exists());
    }

    #[test]
    fn saves_and_loads_only_allowed_keys_safely() {
        let dir = TempDir::new("roundtrip");
        let path = dir.0.join("fastview").join("config.toml");
        let cfg = Config {
            background: Color32::from_rgb(15, 17, 21),
            alpha_grid: false,
            toolbar: false,
            sort_mode: SortMode::ModifiedDesc,
            last_annotation_color: 2,
            last_stroke_size: StrokeSize::Thick,
        };
        cfg.save_to(&path).unwrap();

        let written = fs::read_to_string(&path).unwrap();
        let keys: Vec<&str> = written
            .lines()
            .filter_map(|line| line.split_once('=').map(|(k, _)| k.trim()))
            .collect();
        assert_eq!(
            keys,
            vec![
                "alpha_grid",
                "show_toolbar",
                "sort_mode",
                "last_annotation_color",
                "last_stroke_size",
            ]
        );

        let loaded = Config::load_from(&path);
        assert_eq!(loaded, cfg);

        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".config.tmp-"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn parser_ignores_comments_unknown_keys_and_invalid_values() {
        let raw = r#"
# Comentario inicial
alpha_grid = false # en línea
show_toolbar = "invalido"
sort_mode = 'modified_desc'
last_annotation_color = 3
last_stroke_size = "thin"
unknown_key = 123
"#;
        let parsed = Config::from_toml(raw);
        assert!(!parsed.alpha_grid);
        assert!(parsed.toolbar); // inválido -> conserva default
        assert_eq!(parsed.sort_mode, SortMode::ModifiedDesc);
        assert_eq!(parsed.last_annotation_color, 3);
        assert_eq!(parsed.last_stroke_size, StrokeSize::Thin);
    }
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{ffi::OsString, path::PathBuf, process::ExitCode};

use eframe::egui;

mod actions;
mod app;
mod config;
mod editor;
mod image_loader;
#[cfg(windows)]
mod trash;
mod ui;
mod viewport;
#[cfg(windows)]
mod windows_assoc;

const EMBEDDED_ICO: &[u8] = include_bytes!("../assets/icon.ico");

#[derive(Debug, PartialEq, Eq)]
enum LaunchMode {
    Viewer {
        path: Option<PathBuf>,
        open_in_edit: bool,
    },
    Register,
    Unregister,
}

fn parse_launch_mode<I>(args: I) -> LaunchMode
where
    I: Iterator<Item = OsString>,
{
    let mut path = None;
    let mut open_in_edit = false;
    for arg in args.skip(1) {
        if arg == "--register" {
            return LaunchMode::Register;
        }
        if arg == "--unregister" {
            return LaunchMode::Unregister;
        }
        if arg == "--edit" {
            open_in_edit = true;
        } else if path.is_none() {
            path = Some(PathBuf::from(arg));
        }
    }
    LaunchMode::Viewer { path, open_in_edit }
}

fn parse_ico_entries(ico_bytes: &[u8]) -> Vec<(u32, u32, u16, &[u8])> {
    if ico_bytes.len() < 6 {
        return Vec::new();
    }
    let kind = u16::from_le_bytes([ico_bytes[2], ico_bytes[3]]);
    let count = u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]) as usize;
    if kind != 1 || ico_bytes.len() < 6 + count * 16 {
        return Vec::new();
    }
    (0..count)
        .filter_map(|i| {
            let entry = &ico_bytes[6 + i * 16..6 + (i + 1) * 16];
            let w = if entry[0] == 0 {
                256
            } else {
                u32::from(entry[0])
            };
            let h = if entry[1] == 0 {
                256
            } else {
                u32::from(entry[1])
            };
            let bpp = u16::from_le_bytes([entry[6], entry[7]]);
            let len = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
            let off = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
            ico_bytes
                .get(off..off.saturating_add(len))
                .map(|slice| (w, h, bpp, slice))
        })
        .collect()
}

fn decode_ico_entry_rgba(w: u32, h: u32, payload: &[u8]) -> Option<egui::IconData> {
    if payload.starts_with(b"\x89PNG\r\n\x1a\n") {
        let img = image::load_from_memory_with_format(payload, image::ImageFormat::Png)
            .ok()?
            .into_rgba8();
        let (width, height) = img.dimensions();
        return Some(egui::IconData {
            rgba: img.into_raw(),
            width,
            height,
        });
    }
    if payload.len() < 40 {
        return None;
    }
    let header_sz = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
    let bpp = u16::from_le_bytes([payload[14], payload[15]]);
    let pixel_bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if bpp != 32 || payload.len() < header_sz.checked_add(pixel_bytes)? {
        return None;
    }
    let src = &payload[header_sz..header_sz + pixel_bytes];
    let mut rgba = vec![0u8; pixel_bytes];
    let row_bytes = w as usize * 4;
    for y in 0..h as usize {
        let src_row = &src[(h as usize - 1 - y) * row_bytes..(h as usize - y) * row_bytes];
        let dst_row = &mut rgba[y * row_bytes..(y + 1) * row_bytes];
        for (s, d) in src_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
        {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
    }
    Some(egui::IconData {
        rgba,
        width: w,
        height: h,
    })
}

fn window_icon() -> Option<egui::IconData> {
    let entries = parse_ico_entries(EMBEDDED_ICO);
    for preferred in [64_u32, 48, 32, 256] {
        if let Some(&(w, h, _, payload)) = entries
            .iter()
            .find(|&&(w, h, _, _)| w == preferred && h == preferred)
            && let Some(icon) = decode_ico_entry_rgba(w, h, payload)
        {
            return Some(icon);
        }
    }
    let img = image::load_from_memory_with_format(EMBEDDED_ICO, image::ImageFormat::Ico)
        .ok()?
        .into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn run_viewer(path: Option<PathBuf>, open_in_edit: bool) -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("fastview")
        .with_inner_size([1100.0, 720.0])
        .with_min_inner_size([440.0, 280.0])
        .with_resizable(true)
        .with_drag_and_drop(true);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "fastview",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::FastView::new(
                &cc.egui_ctx,
                path,
                open_in_edit,
            )?))
        }),
    )
}

#[cfg(windows)]
fn run_assoc_cli(register: bool) -> ExitCode {
    windows_assoc::attach_parent_console();
    if register {
        if let Ok(info) = windows_assoc::inspect_current_exe()
            && info.in_target_dir
        {
            eprintln!(
                "Aviso: el ejecutable está dentro de \\target\\ ({}). Se recomienda copiar fastview.exe a una carpeta fija (p. ej. C:\\Apps\\fastview\\ o E:\\Apps\\fastview\\).",
                info.display_path
            );
        }
        match windows_assoc::register_and_open_settings() {
            Ok(info) => {
                println!(
                    "fastview registrado en HKCU ({}) y Configuración de Windows abierta.",
                    info.display_path
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("Error al registrar fastview: {error}");
                ExitCode::FAILURE
            }
        }
    } else {
        match windows_assoc::unregister() {
            Ok(()) => {
                println!("Registro de fastview en HKCU eliminado.");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("Error al quitar el registro de fastview: {error}");
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(not(windows))]
fn run_assoc_cli(_register: bool) -> ExitCode {
    eprintln!("El registro de asociaciones solo está disponible en Windows.");
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    match parse_launch_mode(std::env::args_os()) {
        LaunchMode::Register => run_assoc_cli(true),
        LaunchMode::Unregister => run_assoc_cli(false),
        LaunchMode::Viewer { path, open_in_edit } => match run_viewer(path, open_in_edit) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_window_icon_decodes_valid_rgba() {
        let icon = window_icon().expect("assets/icon.ico debe decodificarse");
        assert_eq!((icon.width, icon.height), (64, 64));
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
        assert!(icon.rgba.as_chunks::<4>().0.iter().any(|px| px[3] == 255));
    }

    #[test]
    fn embedded_ico_has_all_standard_32bit_sizes() {
        let entries = parse_ico_entries(EMBEDDED_ICO);
        let sizes: Vec<(u32, u32, u16)> =
            entries.iter().map(|&(w, h, bpp, _)| (w, h, bpp)).collect();
        for expected in [16_u32, 24, 32, 48, 64, 256] {
            assert!(
                sizes.contains(&(expected, expected, 32)),
                "Falta tamaño {expected}x{expected} 32-bit en assets/icon.ico: {sizes:?}"
            );
        }
        for &(w, h, _, payload) in &entries {
            let decoded = decode_ico_entry_rgba(w, h, payload)
                .unwrap_or_else(|| panic!("No se pudo decodificar entrada {w}x{h}"));
            assert_eq!((decoded.width, decoded.height), (w, h));
        }
    }

    #[test]
    fn parses_cli_launch_modes() {
        let args = |items: &[&str]| {
            items
                .iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
                .into_iter()
        };

        assert_eq!(
            parse_launch_mode(args(&["fastview.exe"])),
            LaunchMode::Viewer {
                path: None,
                open_in_edit: false,
            }
        );
        assert_eq!(
            parse_launch_mode(args(&["fastview.exe", r"C:\Fotos\Mi imagen.jpg"])),
            LaunchMode::Viewer {
                path: Some(PathBuf::from(r"C:\Fotos\Mi imagen.jpg")),
                open_in_edit: false,
            }
        );
        assert_eq!(
            parse_launch_mode(args(&["fastview.exe", "--edit", r"C:\Fotos\Mi imagen.jpg"])),
            LaunchMode::Viewer {
                path: Some(PathBuf::from(r"C:\Fotos\Mi imagen.jpg")),
                open_in_edit: true,
            }
        );
        assert_eq!(
            parse_launch_mode(args(&["fastview.exe", r"C:\Fotos\Mi imagen.jpg", "--edit"])),
            LaunchMode::Viewer {
                path: Some(PathBuf::from(r"C:\Fotos\Mi imagen.jpg")),
                open_in_edit: true,
            }
        );
        assert_eq!(
            parse_launch_mode(args(&["fastview.exe", "--edit"])),
            LaunchMode::Viewer {
                path: None,
                open_in_edit: true,
            }
        );
        assert_eq!(
            parse_launch_mode(args(&["fastview.exe", "--register"])),
            LaunchMode::Register
        );
        assert_eq!(
            parse_launch_mode(args(&["fastview.exe", "--unregister"])),
            LaunchMode::Unregister
        );
    }
}

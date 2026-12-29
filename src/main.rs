#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{ffi::OsString, path::PathBuf, process::ExitCode};

use eframe::egui;

mod actions;
mod app;
mod config;
mod editor;
mod image_loader;
mod ui;
mod viewport;
#[cfg(windows)]
mod windows_assoc;

#[derive(Debug, PartialEq, Eq)]
enum LaunchMode {
    Viewer(Option<PathBuf>),
    Register,
    Unregister,
}

fn parse_launch_mode<I>(mut args: I) -> LaunchMode
where
    I: Iterator<Item = OsString>,
{
    match args.nth(1) {
        Some(arg) if arg == "--register" => LaunchMode::Register,
        Some(arg) if arg == "--unregister" => LaunchMode::Unregister,
        other => LaunchMode::Viewer(other.map(PathBuf::from)),
    }
}

fn window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory_with_format(
        include_bytes!("../assets/icon.ico"),
        image::ImageFormat::Ico,
    )
    .ok()?
    .into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn run_viewer(path: Option<PathBuf>) -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("fastview")
        .with_inner_size([1100.0, 720.0])
        .with_min_inner_size([440.0, 280.0])
        .with_resizable(true)
        .with_drag_and_drop(true);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let mut options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    // Conserva el renderer wgpu. En Windows algunos controladores mantienen un hilo
    // activo incluso sin repintados con Vulkan y DX12. Respeta la selección explícita.
    if cfg!(windows)
        && eframe::wgpu::Backends::from_env().is_none()
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup
    {
        setup.native_adapter_selector = Some(std::sync::Arc::new(|adapters, surface| {
            adapters
                .iter()
                .filter(|adapter| surface.is_none_or(|s| adapter.is_surface_supported(s)))
                .min_by_key(|adapter| {
                    let info = adapter.get_info();
                    (
                        info.device_type == eframe::wgpu::DeviceType::Cpu,
                        info.backend != eframe::wgpu::Backend::Gl,
                    )
                })
                .cloned()
                .ok_or_else(|| "No hay adaptadores gráficos compatibles".to_owned())
        }));
    }
    eframe::run_native(
        "fastview",
        options,
        Box::new(move |cc| Ok(Box::new(app::FastView::new(&cc.egui_ctx, path)?))),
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
        LaunchMode::Viewer(path) => match run_viewer(path) {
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
        assert!(icon.width > 0 && icon.height > 0);
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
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
            LaunchMode::Viewer(None)
        );
        assert_eq!(
            parse_launch_mode(args(&["fastview.exe", r"C:\Fotos\Mi imagen.jpg"])),
            LaunchMode::Viewer(Some(PathBuf::from(r"C:\Fotos\Mi imagen.jpg")))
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

//! Acciones de la barra y atajos, y operaciones nativas de Windows.

use std::{
    borrow::Cow,
    io,
    path::{Path, PathBuf},
};

use arboard::{Clipboard, ImageData};
use eframe::egui::{Event, Key};
use image::DynamicImage;

use crate::config::SortMode;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Open,
    Previous,
    Next,
    ToggleSortMode,
    SetSortMode(SortMode),
    TogglePlayback,
    Fit,
    ActualSize,
    ZoomTo(f32),
    ZoomIn,
    ZoomOut,
    RotateLeft,
    RotateRight,
    Grid,
    CopyImage,
    CopyPath,
    ShowInFolder,
    DeleteToTrash,
    Edit,
    Undo,
    Redo,
    Save,
    SaveAs,
    PromptDefaultViewer,
    OpenWindowsDefaultApps,
    UnregisterWindowsAssoc,
    Fullscreen,
    Toolbar,
    Escape,
}

impl Action {
    pub fn shortcut(event: &Event) -> Option<Self> {
        // egui-winit puede consumir Ctrl+C antes de generar el evento de tecla.
        if matches!(event, Event::Copy) {
            return Some(Self::CopyImage);
        }
        let Event::Key {
            key,
            pressed: true,
            repeat,
            modifiers,
            ..
        } = event
        else {
            return None;
        };
        if modifiers.alt
            || (*repeat
                && !matches!(
                    key,
                    Key::ArrowLeft
                        | Key::ArrowRight
                        | Key::PageUp
                        | Key::PageDown
                        | Key::Space
                        | Key::Backspace
                        | Key::Plus
                        | Key::Equals
                        | Key::Minus
                        | Key::Z
                        | Key::Y
                ))
        {
            return None;
        }
        if modifiers.command || modifiers.ctrl {
            return match key {
                Key::C if modifiers.shift => Some(Self::CopyPath),
                Key::C => Some(Self::CopyImage),
                Key::O => Some(Self::Open),
                Key::Z if modifiers.shift => Some(Self::Redo),
                Key::Z => Some(Self::Undo),
                Key::Y => Some(Self::Redo),
                Key::S if modifiers.shift => Some(Self::SaveAs),
                Key::S => Some(Self::Save),
                _ => None,
            };
        }
        Some(match key {
            Key::ArrowLeft => Self::Previous,
            Key::ArrowRight => Self::Next,
            Key::Backspace | Key::PageUp if !modifiers.shift => Self::Previous,
            Key::Space | Key::PageDown if !modifiers.shift => Self::Next,
            Key::Plus | Key::Equals => Self::ZoomIn,
            Key::Minus => Self::ZoomOut,
            Key::Num0 => Self::Fit,
            Key::Num1 => Self::ActualSize,
            Key::R if modifiers.shift => Self::RotateLeft,
            Key::R => Self::RotateRight,
            Key::E => Self::Edit,
            Key::P if !modifiers.shift => Self::TogglePlayback,
            Key::Delete if !modifiers.shift && !modifiers.alt => Self::DeleteToTrash,
            Key::F11 => Self::Fullscreen,
            Key::T => Self::Toolbar,
            Key::G => Self::Grid,
            Key::Escape => Self::Escape,
            _ => return None,
        })
    }

    pub fn allowed_for_shortcut(self, wants_text_input: bool, editing: bool) -> bool {
        if wants_text_input {
            return matches!(
                self,
                Self::Escape | Self::Fullscreen | Self::Open | Self::Save | Self::SaveAs
            );
        }
        if editing {
            return !matches!(
                self,
                Self::DeleteToTrash | Self::Previous | Self::Next | Self::TogglePlayback
            );
        }
        true
    }
}

pub fn open(frame: &eframe::Frame) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_parent(frame)
        .set_title("Abrir imagen")
        .add_filter("Imágenes", crate::image_loader::EXTENSIONS)
        .pick_file()
}

fn clipboard_pixels(image: &DynamicImage, turns: u8) -> ImageData<'_> {
    let rotated = match turns {
        1 => Some(image.rotate90()),
        2 => Some(image.rotate180()),
        3 => Some(image.rotate270()),
        _ => None,
    };
    let (width, height) = if turns % 2 == 1 {
        (image.height(), image.width())
    } else {
        (image.width(), image.height())
    };
    let bytes = match rotated {
        Some(pixels) => Cow::Owned(pixels.into_rgba8().into_raw()),
        None => match image.as_rgba8() {
            Some(rgba) => Cow::Borrowed(rgba.as_raw().as_slice()),
            None => Cow::Owned(image.to_rgba8().into_raw()),
        },
    };
    ImageData {
        width: width as usize,
        height: height as usize,
        bytes,
    }
}

pub fn copy_image(image: &DynamicImage, turns: u8) -> Result<(), arboard::Error> {
    Clipboard::new()?.set_image(clipboard_pixels(image, turns))
}

pub fn copy_path(path: &Path) -> Result<(), arboard::Error> {
    Clipboard::new()?.set_text(path.to_string_lossy())
}

#[cfg(windows)]
pub fn show_in_folder(path: &Path) -> io::Result<()> {
    use std::{ffi::OsString, os::windows::process::CommandExt, process::Command};

    let mut argument = OsString::from("/select,\"");
    argument.push(path);
    argument.push("\"");
    Command::new("explorer.exe").raw_arg(argument).spawn()?;
    Ok(())
}

#[cfg(not(windows))]
pub fn show_in_folder(_: &Path) -> io::Result<()> {
    Err(io::Error::other(
        "El Explorador solo está disponible en Windows",
    ))
}

#[cfg(windows)]
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    crate::trash::move_to_trash(path)
}

#[cfg(not(windows))]
pub fn move_to_trash(_: &Path) -> Result<(), String> {
    Err("La Papelera de reciclaje solo está disponible en Windows".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Modifiers;

    #[test]
    fn distinguishes_copy_image_from_copy_path() {
        let shortcut = |shift| Event::Key {
            key: Key::C,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers {
                ctrl: true,
                command: true,
                shift,
                ..Default::default()
            },
        };
        assert_eq!(Action::shortcut(&Event::Copy), Some(Action::CopyImage));
        assert_eq!(Action::shortcut(&shortcut(false)), Some(Action::CopyImage));
        assert_eq!(Action::shortcut(&shortcut(true)), Some(Action::CopyPath));
    }

    #[test]
    fn copy_uses_full_resolution_and_display_rotation() {
        let first = image::Rgba([200, 10, 5, 100]);
        let second = image::Rgba([11, 9, 3, 255]);
        let mut rgba = image::RgbaImage::new(2, 1);
        rgba.put_pixel(0, 0, first);
        rgba.put_pixel(1, 0, second);
        let image = DynamicImage::ImageRgba8(rgba);
        let copied = clipboard_pixels(&image, 3);
        assert_eq!((copied.width, copied.height), (1, 2));
        assert_eq!(&copied.bytes[..4], &second.0);
        assert_eq!(&copied.bytes[4..], &first.0);
    }

    #[test]
    fn recognizes_edit_and_history_shortcuts() {
        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let ctrl_shift = Modifiers {
            shift: true,
            ..ctrl
        };
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        assert_eq!(
            Action::shortcut(&key(Key::E, Modifiers::NONE)),
            Some(Action::Edit)
        );
        assert_eq!(Action::shortcut(&key(Key::Z, ctrl)), Some(Action::Undo));
        assert_eq!(Action::shortcut(&key(Key::Y, ctrl)), Some(Action::Redo));
        assert_eq!(
            Action::shortcut(&key(Key::Z, ctrl_shift)),
            Some(Action::Redo)
        );
        assert_eq!(Action::shortcut(&key(Key::S, ctrl)), Some(Action::Save));
        assert_eq!(
            Action::shortcut(&key(Key::S, ctrl_shift)),
            Some(Action::SaveAs)
        );
        assert_eq!(
            Action::shortcut(&key(Key::Delete, Modifiers::NONE)),
            Some(Action::DeleteToTrash)
        );
        assert_eq!(
            Action::shortcut(&key(
                Key::Delete,
                Modifiers {
                    shift: true,
                    ..Default::default()
                }
            )),
            None
        );
    }

    #[test]
    fn supports_space_backspace_page_navigation_and_playback_without_edit_interference() {
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };

        assert_eq!(
            Action::shortcut(&key(Key::Space, Modifiers::NONE)),
            Some(Action::Next)
        );
        assert_eq!(
            Action::shortcut(&key(Key::PageDown, Modifiers::NONE)),
            Some(Action::Next)
        );
        assert_eq!(
            Action::shortcut(&key(Key::Backspace, Modifiers::NONE)),
            Some(Action::Previous)
        );
        assert_eq!(
            Action::shortcut(&key(Key::PageUp, Modifiers::NONE)),
            Some(Action::Previous)
        );
        assert_eq!(
            Action::shortcut(&key(Key::P, Modifiers::NONE)),
            Some(Action::TogglePlayback)
        );

        assert!(Action::Next.allowed_for_shortcut(false, false));
        assert!(!Action::Next.allowed_for_shortcut(false, true));
        assert!(!Action::Next.allowed_for_shortcut(true, false));
        assert!(!Action::Previous.allowed_for_shortcut(false, true));
        assert!(!Action::Previous.allowed_for_shortcut(true, false));
        assert!(!Action::TogglePlayback.allowed_for_shortcut(false, true));
        assert!(!Action::TogglePlayback.allowed_for_shortcut(true, false));
        assert!(Action::CopyImage.allowed_for_shortcut(false, true));
        assert!(!Action::CopyImage.allowed_for_shortcut(true, false));
    }
}

//! Envío seguro de archivos a la Papelera de reciclaje de Windows mediante SHFileOperationW.

use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, PathBuf, Prefix},
    ptr,
};

use windows_sys::Win32::{
    Foundation::S_OK,
    Storage::FileSystem::GetDriveTypeW,
    System::{
        Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        WindowsProgramming::{DRIVE_CDROM, DRIVE_REMOTE},
    },
    UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
        SHFileOperationW, SHQUERYRBINFO, SHQueryRecycleBinW,
    },
};

pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(unc) = raw.strip_prefix(r"\\?\unc\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(local) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(local)
    } else {
        path.to_path_buf()
    }
}

pub fn normalize_for_shell(path: &Path) -> Result<PathBuf, String> {
    let abs = std::path::absolute(path)
        .map_err(|err| format!("No se pudo resolver la ruta absoluta · {err}"))?;
    Ok(strip_verbatim_prefix(&abs))
}

pub fn encode_double_null_utf16(path: &Path) -> Result<Vec<u16>, String> {
    let os_str: &OsStr = path.as_os_str();
    let mut wide: Vec<u16> = os_str.encode_wide().collect();
    if wide.is_empty() || wide.contains(&0) {
        return Err("La ruta contiene caracteres nulos o está vacía".to_owned());
    }
    wide.push(0);
    wide.push(0);
    Ok(wide)
}

fn drive_root_string(path: &Path) -> Option<String> {
    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some(format!("{}:\\", letter as char))
            }
            Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _) => None,
            _ => None,
        },
        _ => None,
    }
}

fn ensure_recycle_bin_available(path: &Path) -> Result<(), String> {
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\") {
        return Err(
            "Las rutas de red no admiten Papelera de reciclaje; no se borró el archivo".to_owned(),
        );
    }
    let Some(root) = drive_root_string(path) else {
        return Err("Esta ubicación no admite Papelera de reciclaje".to_owned());
    };
    let root_w: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let drive_type = unsafe { GetDriveTypeW(root_w.as_ptr()) };
    if drive_type == DRIVE_REMOTE || drive_type == DRIVE_CDROM {
        return Err("La unidad no admite Papelera de reciclaje; no se borró el archivo".to_owned());
    }
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    let hr = unsafe { SHQueryRecycleBinW(root_w.as_ptr(), &mut info) };
    if hr != S_OK {
        return Err(
            "La Papelera de reciclaje no está habilitada en esta unidad; no se borró el archivo"
                .to_owned(),
        );
    }
    Ok(())
}

pub fn move_to_trash(path: &Path) -> Result<(), String> {
    let normalized = normalize_for_shell(path)?;
    match normalized.try_exists() {
        Ok(true) => {}
        Ok(false) => return Err("El archivo ya no existe".to_owned()),
        Err(err) => return Err(format!("No se pudo acceder al archivo · {err}")),
    }

    ensure_recycle_bin_available(&normalized)?;
    let from_wide = encode_double_null_utf16(&normalized)?;

    let _com = ComGuard::init();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from_wide.as_ptr(),
        pTo: ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: ptr::null_mut(),
        lpszProgressTitle: ptr::null(),
    };

    let status = unsafe { SHFileOperationW(&mut op) };
    if status != 0 {
        return Err(describe_shfileop_error(status));
    }
    if op.fAnyOperationsAborted != 0 {
        return Err("Se canceló el envío a la Papelera".to_owned());
    }
    if matches!(normalized.try_exists(), Ok(true)) {
        return Err("Windows no movió el archivo a la Papelera".to_owned());
    }
    Ok(())
}

fn describe_shfileop_error(code: i32) -> String {
    let detail = match code {
        0x02 => "el archivo no existe",
        0x05 | 0x78 => "permiso denegado",
        0x20 => "el archivo está en uso por otro proceso",
        0x71..=0x75 | 0x7C => "ruta no válida para la Papelera",
        0x7A => "operación cancelada o bloqueada por el sistema",
        _ => return format!("No se pudo mover a la Papelera (código {code:#x})"),
    };
    format!("No se pudo mover a la Papelera · {detail}")
}

struct ComGuard(bool);

impl ComGuard {
    fn init() -> Self {
        let hr = unsafe {
            CoInitializeEx(
                ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        Self(hr == 0 || hr == 1)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_verbatim_prefix_and_preserves_unc() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\E:\Fotos\Mi imagen.png")),
            PathBuf::from(r"E:\Fotos\Mi imagen.png")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\servidor\carpeta\foto.jpg")),
            PathBuf::from(r"\\servidor\carpeta\foto.jpg")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"C:\Imagenes\test.webp")),
            PathBuf::from(r"C:\Imagenes\test.webp")
        );
    }

    #[test]
    fn encodes_double_null_terminated_utf16() {
        let path = Path::new(r"E:\Fotos\cámara 1.png");
        let encoded = encode_double_null_utf16(path).unwrap();
        let expected: Vec<u16> = r"E:\Fotos\cámara 1.png"
            .encode_utf16()
            .chain([0, 0])
            .collect();
        assert_eq!(encoded, expected);
        assert!(encoded.ends_with(&[0, 0]));
        assert_eq!(encoded[encoded.len() - 3..], [b'g' as u16, 0, 0]);
    }
}

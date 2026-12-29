//! Envío seguro de archivos a la Papelera de reciclaje de Windows mediante `SHFileOperationW`.
//!
//! Protección frente a eliminación permanente silenciosa en Windows 11:
//! 1. Antes de invocar `SHFileOperationW`, inspeccionamos la configuración real de la Papelera
//!    en el volumen destino (`BitBucket\Volume\{GUID}\NukeOnDelete` y `MaxCapacity` en MiB,
//!    además de políticas `NoRecycleFiles` y `SHQueryRecycleBinW`). Si la Papelera está
//!    desactivada o el archivo supera la cuota máxima disponible de la unidad, abortamos con un
//!    error descriptivo sin recurrir jamás a `std::fs::remove_file`.
//! 2. En `SHFileOperationW` activamos `FOF_WANTNUKEWARNING` (que anula parcialmente
//!    `FOF_NOCONFIRMATION` cuando un archivo sería destruido permanentemente en lugar de
//!    reciclarse) y omitimos `FOF_NOERRORUI` para no conformar el patrón `FOF_NO_UI` ni suprimir
//!    el diálogo de advertencia nativo de Windows 11 si faltase `MaxCapacity` en el registro o no
//!    se pudiera liberar espacio en `$Recycle.Bin`.

use std::{
    ffi::OsStr,
    fs,
    mem::size_of,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, PathBuf, Prefix},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, S_OK},
    Storage::FileSystem::{GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW},
    System::{
        Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW},
        WindowsProgramming::{DRIVE_CDROM, DRIVE_NO_ROOT_DIR, DRIVE_REMOTE, DRIVE_UNKNOWN},
    },
    UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING,
        SHFILEOPSTRUCTW, SHFileOperationW, SHQUERYRBINFO, SHQueryRecycleBinW,
    },
};

const BITBUCKET_VOLUME_PREFIX: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
const EXPLORER_POLICIES_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
const RECYCLE_METADATA_RESERVE_BYTES: u64 = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecycleBinSettings {
    pub nuke_on_delete: bool,
    pub max_capacity_bytes: Option<u64>,
}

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

pub fn extract_volume_guid(volume_name: &str) -> Option<&str> {
    let start = volume_name.find('{')?;
    let rest = &volume_name[start..];
    let end = rest.find('}')?;
    (end > 1).then_some(&rest[..=end])
}

pub fn max_capacity_mib_to_bytes(mib: u32) -> u64 {
    u64::from(mib).saturating_mul(1024 * 1024)
}

pub fn trash_operation_flags() -> u16 {
    (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING) as u16
}

pub fn validate_recycle_bin_quota(
    file_size: u64,
    settings: &RecycleBinSettings,
) -> Result<(), String> {
    if settings.nuke_on_delete {
        return Err(
            "La Papelera de reciclaje está configurada para eliminar directamente en esta unidad; no se borró el archivo"
                .to_owned(),
        );
    }
    if let Some(max_bytes) = settings.max_capacity_bytes
        && (max_bytes == 0 || file_size.saturating_add(RECYCLE_METADATA_RESERVE_BYTES) > max_bytes)
    {
        return Err(format!(
            "El archivo ({}) supera la cuota máxima de la Papelera en esta unidad ({}); no se borró para evitar su eliminación permanente",
            format_bytes(file_size),
            format_bytes(max_bytes),
        ));
    }
    Ok(())
}

fn format_bytes(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * MIB;
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GiB", bytes as f64 / GIB)
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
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

fn resolve_volume_root(path: &Path) -> Option<String> {
    let path_w: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = vec![0u16; 260];
    let ok = unsafe { GetVolumePathNameW(path_w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if ok != 0 {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let root = String::from_utf16_lossy(&buf[..len]);
        if !root.is_empty() {
            return Some(root);
        }
    }
    drive_root_string(path)
}

fn volume_guid_for_root(volume_root: &str) -> Option<String> {
    let root_w: Vec<u16> = volume_root
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = [0u16; 64];
    let ok = unsafe {
        GetVolumeNameForVolumeMountPointW(root_w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32)
    };
    if ok == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let vol_name = String::from_utf16_lossy(&buf[..len]);
    extract_volume_guid(&vol_name).map(str::to_owned)
}

fn read_reg_dword(root: HKEY, subkey: &str, name: &str) -> Option<u32> {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let name_w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            subkey_w.as_ptr(),
            name_w.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut value).cast::<core::ffi::c_void>(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

fn read_recycle_bin_settings(volume_root: &str) -> RecycleBinSettings {
    let policy_disabled = read_reg_dword(
        HKEY_CURRENT_USER,
        EXPLORER_POLICIES_SUBKEY,
        "NoRecycleFiles",
    )
    .is_some_and(|v| v != 0)
        || read_reg_dword(
            HKEY_LOCAL_MACHINE,
            EXPLORER_POLICIES_SUBKEY,
            "NoRecycleFiles",
        )
        .is_some_and(|v| v != 0);

    let mut settings = RecycleBinSettings {
        nuke_on_delete: policy_disabled,
        max_capacity_bytes: None,
    };

    if let Some(guid) = volume_guid_for_root(volume_root) {
        let vol_subkey = format!(r"{BITBUCKET_VOLUME_PREFIX}\{guid}");
        if read_reg_dword(HKEY_CURRENT_USER, &vol_subkey, "NukeOnDelete").is_some_and(|v| v != 0) {
            settings.nuke_on_delete = true;
        }
        if let Some(max_mib) = read_reg_dword(HKEY_CURRENT_USER, &vol_subkey, "MaxCapacity") {
            settings.max_capacity_bytes = Some(max_capacity_mib_to_bytes(max_mib));
        }
    }

    settings
}

fn ensure_recycle_bin_available(path: &Path, file_size: u64) -> Result<(), String> {
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\") {
        return Err(
            "Las rutas de red no admiten Papelera de reciclaje; no se borró el archivo".to_owned(),
        );
    }
    let Some(root) = resolve_volume_root(path) else {
        return Err("Esta ubicación no admite Papelera de reciclaje".to_owned());
    };
    let root_w: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let drive_type = unsafe { GetDriveTypeW(root_w.as_ptr()) };
    if matches!(
        drive_type,
        DRIVE_REMOTE | DRIVE_CDROM | DRIVE_UNKNOWN | DRIVE_NO_ROOT_DIR
    ) {
        return Err("La unidad no admite Papelera de reciclaje; no se borró el archivo".to_owned());
    }
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    let hr = unsafe { SHQueryRecycleBinW(root_w.as_ptr(), &mut info) };
    if hr != S_OK {
        return Err(
            "La Papelera de reciclaje no está habilitada en esta unidad; no se borró el archivo"
                .to_owned(),
        );
    }

    let settings = read_recycle_bin_settings(&root);
    validate_recycle_bin_quota(file_size, &settings)?;
    Ok(())
}

pub fn move_to_trash(path: &Path) -> Result<(), String> {
    let normalized = normalize_for_shell(path)?;
    let meta = match fs::metadata(&normalized) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err("El archivo ya no existe".to_owned());
        }
        Err(err) => return Err(format!("No se pudo acceder al archivo · {err}")),
    };

    ensure_recycle_bin_available(&normalized, meta.len())?;
    let from_wide = encode_double_null_utf16(&normalized)?;

    let _com = ComGuard::init();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: crate::windows_assoc::find_main_window_on_thread(),
        wFunc: FO_DELETE,
        pFrom: from_wide.as_ptr(),
        pTo: ptr::null(),
        fFlags: trash_operation_flags(),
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

    #[test]
    fn extracts_volume_guid_and_converts_mib_quota() {
        assert_eq!(
            extract_volume_guid(r"\\?\Volume{10a929d4-999e-4c4f-b63a-29484e9888d6}\"),
            Some("{10a929d4-999e-4c4f-b63a-29484e9888d6}")
        );
        assert_eq!(extract_volume_guid(r"C:\"), None);
        assert_eq!(max_capacity_mib_to_bytes(0), 0);
        assert_eq!(max_capacity_mib_to_bytes(10), 10 * 1024 * 1024);
    }

    #[test]
    fn blocks_deletion_when_file_exceeds_quota_or_nuke_on_delete_is_active() {
        let quota_10mib = RecycleBinSettings {
            nuke_on_delete: false,
            max_capacity_bytes: Some(max_capacity_mib_to_bytes(10)),
        };
        assert!(validate_recycle_bin_quota(5 * 1024 * 1024, &quota_10mib).is_ok());
        assert!(validate_recycle_bin_quota(10 * 1024 * 1024, &quota_10mib).is_err());
        assert!(validate_recycle_bin_quota(25 * 1024 * 1024, &quota_10mib).is_err());

        let zero_quota = RecycleBinSettings {
            nuke_on_delete: false,
            max_capacity_bytes: Some(0),
        };
        assert!(validate_recycle_bin_quota(0, &zero_quota).is_err());
        assert!(validate_recycle_bin_quota(1024, &zero_quota).is_err());

        let nuke_enabled = RecycleBinSettings {
            nuke_on_delete: true,
            max_capacity_bytes: Some(max_capacity_mib_to_bytes(5000)),
        };
        assert!(validate_recycle_bin_quota(1024, &nuke_enabled).is_err());

        let unknown_quota = RecycleBinSettings {
            nuke_on_delete: false,
            max_capacity_bytes: None,
        };
        assert!(validate_recycle_bin_quota(50 * 1024 * 1024, &unknown_quota).is_ok());
    }

    #[test]
    fn shfileop_flags_include_nuke_warning_without_suppressing_permanent_delete_ui() {
        use windows_sys::Win32::UI::Shell::FOF_NOERRORUI;

        let flags = u32::from(trash_operation_flags());
        assert_ne!(flags & FOF_ALLOWUNDO, 0);
        assert_ne!(flags & FOF_NOCONFIRMATION, 0);
        assert_ne!(flags & FOF_WANTNUKEWARNING, 0);
        assert_eq!(flags & FOF_NOERRORUI, 0);
    }
}

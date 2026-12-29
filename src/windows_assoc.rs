//! Registro opcional en HKCU para integrar FastView en Aplicaciones predeterminadas de Windows.

use std::{
    io,
    mem::size_of,
    path::{Component, Path, PathBuf},
    ptr,
    sync::OnceLock,
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, HWND, INVALID_HANDLE_VALUE,
        LPARAM, S_FALSE, S_OK,
    },
    System::{
        Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        },
        LibraryLoader::GetModuleHandleW,
        Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
            RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW,
            RegGetValueW, RegOpenKeyExW, RegSetValueExW,
        },
        Threading::GetCurrentThreadId,
    },
    UI::{
        Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW},
        WindowsAndMessaging::{
            CreateIconFromResourceEx, EnumThreadWindows, GCLP_HICON, GCLP_HICONSM, GW_OWNER,
            GetSystemMetrics, GetWindow, GetWindowTextW, ICON_BIG, ICON_SMALL, IMAGE_ICON,
            LR_DEFAULTCOLOR, LR_SHARED, LoadImageW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON,
            SW_SHOWNORMAL, SendMessageW, SetClassLongPtrW, WM_GETICON, WM_SETICON,
        },
    },
};

pub const APP_NAME: &str = "fastview";
pub const APP_DESCRIPTION: &str = "Visor de imágenes instantáneo y ligero";
pub const PROG_ID: &str = "fastview.Image";
pub const PROG_ID_DESCRIPTION: &str = "Imagen de fastview";
pub const SUPPORTED_EXTENSIONS: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"];

const CAPABILITIES_SUBKEY: &str = r"Software\fastview\Capabilities";
const FASTVIEW_ROOT_SUBKEY: &str = r"Software\fastview";
const REGISTERED_APPS_SUBKEY: &str = r"Software\RegisteredApplications";
const APPLICATIONS_SUBKEY: &str = r"Software\Classes\Applications\fastview.exe";
const PROG_ID_SUBKEY: &str = r"Software\Classes\fastview.Image";

const DEFAULT_APPS_APP_URI: &str = "ms-settings:defaultapps?registeredAppUser=fastview";
const DEFAULT_APPS_FALLBACK_URI: &str = "ms-settings:defaultapps";

const TREES_TO_DELETE: &[&str] = &[APPLICATIONS_SUBKEY, PROG_ID_SUBKEY, FASTVIEW_ROOT_SUBKEY];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryKeySpec {
    pub subkey: String,
    pub values: Vec<(Option<&'static str>, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationPlan {
    pub exe_path: String,
    pub command: String,
    pub icon: String,
    pub keys: Vec<RegistryKeySpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExeInspection {
    pub exe_path: PathBuf,
    pub display_path: String,
    pub in_target_dir: bool,
}

pub fn normalize_exe_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(local) = raw.strip_prefix(r"\\?\") {
        local.to_owned()
    } else {
        raw.into_owned()
    }
}

pub fn open_command_for_exe(exe_path: &Path) -> String {
    format!("\"{}\" \"%1\"", normalize_exe_path(exe_path))
}

pub fn icon_location_for_exe(exe_path: &Path) -> String {
    format!("\"{}\",0", normalize_exe_path(exe_path))
}

pub fn is_in_target_dir(exe_path: &Path) -> bool {
    exe_path.parent().is_some_and(|parent| {
        parent.components().any(|component| match component {
            Component::Normal(part) => part.to_string_lossy().eq_ignore_ascii_case("target"),
            _ => false,
        })
    })
}

pub fn inspect_current_exe() -> Result<ExeInspection, String> {
    let exe_path = std::env::current_exe()
        .map_err(|err| format!("No se pudo localizar el ejecutable actual: {err}"))?;
    let display_path = normalize_exe_path(&exe_path);
    let in_target_dir = is_in_target_dir(&exe_path);
    Ok(ExeInspection {
        exe_path,
        display_path,
        in_target_dir,
    })
}

pub fn open_with_progids_subkey(ext: &str) -> String {
    format!(r"Software\Classes\{ext}\OpenWithProgids")
}

pub fn build_registration_plan(exe_path: &Path) -> RegistrationPlan {
    let normalized = normalize_exe_path(exe_path);
    let command = open_command_for_exe(exe_path);
    let icon = icon_location_for_exe(exe_path);

    let supported_types_values = SUPPORTED_EXTENSIONS
        .iter()
        .map(|&ext| (Some(ext), String::new()))
        .collect();
    let file_assoc_values = SUPPORTED_EXTENSIONS
        .iter()
        .map(|&ext| (Some(ext), PROG_ID.to_owned()))
        .collect();

    let mut keys = vec![
        RegistryKeySpec {
            subkey: APPLICATIONS_SUBKEY.to_owned(),
            values: vec![(Some("FriendlyAppName"), APP_NAME.to_owned())],
        },
        RegistryKeySpec {
            subkey: format!(r"{APPLICATIONS_SUBKEY}\DefaultIcon"),
            values: vec![(None, icon.clone())],
        },
        RegistryKeySpec {
            subkey: format!(r"{APPLICATIONS_SUBKEY}\shell\open\command"),
            values: vec![(None, command.clone())],
        },
        RegistryKeySpec {
            subkey: format!(r"{APPLICATIONS_SUBKEY}\SupportedTypes"),
            values: supported_types_values,
        },
        RegistryKeySpec {
            subkey: PROG_ID_SUBKEY.to_owned(),
            values: vec![(None, PROG_ID_DESCRIPTION.to_owned())],
        },
        RegistryKeySpec {
            subkey: format!(r"{PROG_ID_SUBKEY}\DefaultIcon"),
            values: vec![(None, icon.clone())],
        },
        RegistryKeySpec {
            subkey: format!(r"{PROG_ID_SUBKEY}\shell\open"),
            values: vec![(Some("FriendlyAppName"), APP_NAME.to_owned())],
        },
        RegistryKeySpec {
            subkey: format!(r"{PROG_ID_SUBKEY}\shell\open\command"),
            values: vec![(None, command.clone())],
        },
        RegistryKeySpec {
            subkey: CAPABILITIES_SUBKEY.to_owned(),
            values: vec![
                (Some("ApplicationName"), APP_NAME.to_owned()),
                (Some("ApplicationDescription"), APP_DESCRIPTION.to_owned()),
                (Some("ApplicationIcon"), icon.clone()),
            ],
        },
        RegistryKeySpec {
            subkey: format!(r"{CAPABILITIES_SUBKEY}\FileAssociations"),
            values: file_assoc_values,
        },
        RegistryKeySpec {
            subkey: REGISTERED_APPS_SUBKEY.to_owned(),
            values: vec![(Some(APP_NAME), CAPABILITIES_SUBKEY.to_owned())],
        },
    ];

    for &ext in SUPPORTED_EXTENSIONS {
        keys.push(RegistryKeySpec {
            subkey: open_with_progids_subkey(ext),
            values: vec![(Some(PROG_ID), String::new())],
        });
    }

    RegistrationPlan {
        exe_path: normalized,
        command,
        icon,
        keys,
    }
}

pub fn values_to_delete() -> Vec<(String, &'static str)> {
    let mut values = Vec::with_capacity(1 + SUPPORTED_EXTENSIONS.len());
    values.push((REGISTERED_APPS_SUBKEY.to_owned(), APP_NAME));
    for &ext in SUPPORTED_EXTENSIONS {
        values.push((open_with_progids_subkey(ext), PROG_ID));
    }
    values
}

pub fn is_registered_for_current_exe() -> bool {
    let Ok(exe_path) = std::env::current_exe() else {
        return false;
    };
    let expected_command = open_command_for_exe(&exe_path);
    let expected_icon = icon_location_for_exe(&exe_path);

    let registered_cap = read_hkcu_sz(REGISTERED_APPS_SUBKEY, Some(APP_NAME));
    let prog_id_cmd = read_hkcu_sz(&format!(r"{PROG_ID_SUBKEY}\shell\open\command"), None);
    let app_cmd = read_hkcu_sz(&format!(r"{APPLICATIONS_SUBKEY}\shell\open\command"), None);
    let cap_icon = read_hkcu_sz(CAPABILITIES_SUBKEY, Some("ApplicationIcon"));

    registered_cap.is_some_and(|val| val.eq_ignore_ascii_case(CAPABILITIES_SUBKEY))
        && prog_id_cmd.is_some_and(|val| val.eq_ignore_ascii_case(&expected_command))
        && app_cmd.is_some_and(|val| val.eq_ignore_ascii_case(&expected_command))
        && cap_icon.is_some_and(|val| val.eq_ignore_ascii_case(&expected_icon))
}

pub fn register_current_exe() -> Result<ExeInspection, String> {
    let inspection = inspect_current_exe()?;
    let plan = build_registration_plan(&inspection.exe_path);
    for spec in &plan.keys {
        let key = create_hkcu_key(&spec.subkey)?;
        for (name, value) in &spec.values {
            key.set_sz(*name, value)?;
        }
    }
    notify_associations_changed();
    Ok(inspection)
}

pub fn register_and_open_settings() -> Result<ExeInspection, String> {
    let inspection = register_current_exe()?;
    open_default_apps_settings().map_err(|err| {
        format!("Asociaciones registradas en HKCU, pero no se pudo abrir Configuración ({err})")
    })?;
    Ok(inspection)
}

pub fn unregister() -> Result<(), String> {
    for subkey in TREES_TO_DELETE {
        delete_hkcu_tree(subkey)?;
    }
    for (subkey, value_name) in values_to_delete() {
        delete_hkcu_value(&subkey, value_name)?;
    }
    notify_associations_changed();
    Ok(())
}

pub fn open_default_apps_settings() -> Result<(), String> {
    let _com = ComGuard::init();
    if shell_open_uri(DEFAULT_APPS_APP_URI).is_ok() {
        return Ok(());
    }
    shell_open_uri(DEFAULT_APPS_FALLBACK_URI)
        .map_err(|code| format!("No se pudo abrir Configuración de Windows (código {code})"))
}

pub fn attach_parent_console() {
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        let err = GetStdHandle(STD_ERROR_HANDLE);
        let needs_console =
            |handle: *mut core::ffi::c_void| handle.is_null() || handle == INVALID_HANDLE_VALUE;
        if needs_console(out) || needs_console(err) {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

pub fn ensure_window_icons(ico_bytes: &[u8]) -> bool {
    let hwnd = find_main_window_on_thread();
    if hwnd.is_null() {
        return false;
    }

    static CACHED_ICONS: OnceLock<(isize, isize)> = OnceLock::new();
    let &(h_big, h_small) = CACHED_ICONS.get_or_init(|| {
        let (cx_big, cy_big, cx_sm, cy_sm) = unsafe {
            (
                GetSystemMetrics(SM_CXICON).max(32),
                GetSystemMetrics(SM_CYICON).max(32),
                GetSystemMetrics(SM_CXSMICON).max(16),
                GetSystemMetrics(SM_CYSMICON).max(16),
            )
        };
        let big = load_exe_icon(cx_big, cy_big)
            .or_else(|| create_icon_from_ico(ico_bytes, cx_big))
            .unwrap_or(0);
        let small = load_exe_icon(cx_sm, cy_sm)
            .or_else(|| create_icon_from_ico(ico_bytes, cx_sm))
            .unwrap_or(0);
        (big, small)
    });

    unsafe {
        if h_big != 0 && SendMessageW(hwnd, WM_GETICON, ICON_BIG as usize, 0) != h_big {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, h_big);
            SetClassLongPtrW(hwnd, GCLP_HICON, h_big);
        }
        if h_small != 0 && SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0) != h_small {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, h_small);
            SetClassLongPtrW(hwnd, GCLP_HICONSM, h_small);
        }
    }
    true
}

pub(crate) fn find_main_window_on_thread() -> HWND {
    let mut found: HWND = ptr::null_mut();
    let tid = unsafe { GetCurrentThreadId() };
    unsafe {
        EnumThreadWindows(tid, Some(enum_fastview_hwnd), (&raw mut found) as LPARAM);
    }
    found
}

unsafe extern "system" fn enum_fastview_hwnd(hwnd: HWND, lparam: LPARAM) -> i32 {
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) };
    if !owner.is_null() {
        return 1;
    }
    let mut buf = [0u16; 32];
    let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == "fastview" {
        let out = unsafe { &mut *(lparam as *mut HWND) };
        *out = hwnd;
        return 0;
    }
    1
}

fn load_exe_icon(cx: i32, cy: i32) -> Option<isize> {
    const IDI_MAIN: *const u16 = ptr::without_provenance(1);
    let hinst = unsafe { GetModuleHandleW(ptr::null()) };
    if hinst.is_null() {
        return None;
    }
    let handle = unsafe { LoadImageW(hinst, IDI_MAIN, IMAGE_ICON, cx, cy, LR_SHARED) };
    (!handle.is_null()).then_some(handle as isize)
}

fn create_icon_from_ico(ico_bytes: &[u8], target_size: i32) -> Option<isize> {
    if ico_bytes.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]) as usize;
    if ico_bytes.len() < 6 + count * 16 || count == 0 {
        return None;
    }
    let target = target_size.max(16) as u32;
    let best = (0..count)
        .filter_map(|i| {
            let entry = &ico_bytes[6 + i * 16..6 + (i + 1) * 16];
            let w = if entry[0] == 0 {
                256
            } else {
                u32::from(entry[0])
            };
            let len = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
            let off = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
            ico_bytes
                .get(off..off.saturating_add(len))
                .map(|slice| (w, slice))
        })
        .min_by_key(|(w, _)| (*w < target, w.abs_diff(target)));
    let (_, payload) = best?;
    let handle = unsafe {
        CreateIconFromResourceEx(
            payload.as_ptr(),
            payload.len() as u32,
            1,
            0x0003_0000,
            target as i32,
            target as i32,
            LR_DEFAULTCOLOR,
        )
    };
    (!handle.is_null()).then_some(handle as isize)
}

fn notify_associations_changed() {
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            ptr::null(),
            ptr::null(),
        );
    }
}

fn shell_open_uri(uri: &str) -> Result<(), isize> {
    let verb = to_wide("open");
    let target = to_wide(uri);
    let hinst = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = hinst as isize;
    if code > 32 { Ok(()) } else { Err(code) }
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
        Self(hr == S_OK || hr == S_FALSE)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { RegCloseKey(self.0) };
        }
    }
}

impl RegKey {
    fn set_sz(&self, name: Option<&str>, value: &str) -> Result<(), String> {
        let name_w = name.map(to_wide);
        let name_ptr = name_w.as_ref().map_or(ptr::null(), Vec::as_ptr);
        let value_w = to_wide(value);
        let byte_len = u32::try_from(value_w.len() * size_of::<u16>())
            .map_err(|_| "Valor demasiado largo para el registro de Windows".to_owned())?;
        let status = unsafe {
            RegSetValueExW(
                self.0,
                name_ptr,
                0,
                REG_SZ,
                value_w.as_ptr().cast::<u8>(),
                byte_len,
            )
        };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(win32_error(
                "RegSetValueExW",
                name.unwrap_or("(Default)"),
                status,
            ))
        }
    }
}

fn create_hkcu_key(subkey: &str) -> Result<RegKey, String> {
    let subkey_w = to_wide(subkey);
    let mut handle: HKEY = ptr::null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut handle,
            ptr::null_mut(),
        )
    };
    if status == ERROR_SUCCESS {
        Ok(RegKey(handle))
    } else {
        Err(win32_error("RegCreateKeyExW", subkey, status))
    }
}

fn read_hkcu_sz(subkey: &str, name: Option<&str>) -> Option<String> {
    let subkey_w = to_wide(subkey);
    let name_w = name.map(to_wide);
    let name_ptr = name_w.as_ref().map_or(ptr::null(), Vec::as_ptr);
    let mut bytes_needed: u32 = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            name_ptr,
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut bytes_needed,
        )
    };
    if status != ERROR_SUCCESS || bytes_needed == 0 {
        return None;
    }
    let mut buffer = vec![0u16; (bytes_needed as usize).div_ceil(size_of::<u16>())];
    let mut bytes_read = bytes_needed;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            name_ptr,
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buffer.as_mut_ptr().cast::<core::ffi::c_void>(),
            &mut bytes_read,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let len_u16 = (bytes_read as usize) / size_of::<u16>();
    let slice = &buffer[..len_u16.min(buffer.len())];
    let trimmed = slice.strip_suffix(&[0]).unwrap_or(slice);
    Some(String::from_utf16_lossy(trimmed))
}

fn delete_hkcu_tree(subkey: &str) -> Result<(), String> {
    let subkey_w = to_wide(subkey);
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, subkey_w.as_ptr()) };
    if is_ok_or_missing(status) {
        Ok(())
    } else {
        Err(win32_error("RegDeleteTreeW", subkey, status))
    }
}

fn delete_hkcu_value(subkey: &str, name: &str) -> Result<(), String> {
    let subkey_w = to_wide(subkey);
    let mut handle: HKEY = ptr::null_mut();
    let open_status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut handle,
        )
    };
    if is_missing(open_status) {
        return Ok(());
    }
    if open_status != ERROR_SUCCESS {
        return Err(win32_error("RegOpenKeyExW", subkey, open_status));
    }
    let key = RegKey(handle);
    let name_w = to_wide(name);
    let del_status = unsafe { RegDeleteValueW(key.0, name_w.as_ptr()) };
    if is_ok_or_missing(del_status) {
        Ok(())
    } else {
        Err(win32_error("RegDeleteValueW", name, del_status))
    }
}

fn is_missing(status: u32) -> bool {
    status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND
}

fn is_ok_or_missing(status: u32) -> bool {
    status == ERROR_SUCCESS || is_missing(status)
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn win32_error(op: &str, target: &str, status: u32) -> String {
    let err = io::Error::from_raw_os_error(status as i32);
    format!("{op}({target}) falló: {err}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_command_and_icon_quoting_paths_with_spaces() {
        let exe = Path::new(r"C:\Program Files\FastView App\fastview.exe");
        assert_eq!(
            open_command_for_exe(exe),
            r#""C:\Program Files\FastView App\fastview.exe" "%1""#
        );
        assert_eq!(
            icon_location_for_exe(exe),
            r#""C:\Program Files\FastView App\fastview.exe",0"#
        );

        let unc_extended = Path::new(r"\\?\E:\Apps\Mi Visor\fastview.exe");
        assert_eq!(
            open_command_for_exe(unc_extended),
            r#""E:\Apps\Mi Visor\fastview.exe" "%1""#
        );
    }

    #[test]
    fn detects_target_directories_without_false_positives() {
        assert!(is_in_target_dir(Path::new(
            r"E:\proyectos-rust\fastview\target\release\fastview.exe"
        )));
        assert!(is_in_target_dir(Path::new(
            r"E:\proyectos-rust\fastview\target\debug\fastview.exe"
        )));
        assert!(is_in_target_dir(Path::new(
            r"E:\proyectos-rust\fastview\TARGET\x86_64-pc-windows-msvc\release\fastview.exe"
        )));
        assert!(is_in_target_dir(Path::new(
            "E:/proyectos-rust/fastview/target/debug/fastview.exe"
        )));

        assert!(!is_in_target_dir(Path::new(
            r"C:\Apps\fastview\fastview.exe"
        )));
        assert!(!is_in_target_dir(Path::new(
            r"E:\Apps\fastview\fastview.exe"
        )));
        assert!(!is_in_target_dir(Path::new(
            r"C:\Apps\fastview-target\fastview.exe"
        )));
        assert!(!is_in_target_dir(Path::new(r"C:\Apps\target.exe")));
    }

    #[test]
    fn registration_plan_covers_all_extensions_and_hkcu_keys_without_user_choice() {
        let exe = Path::new(r"E:\Apps\Fast View\fastview.exe");
        let plan = build_registration_plan(exe);

        assert_eq!(plan.command, r#""E:\Apps\Fast View\fastview.exe" "%1""#);
        assert_eq!(plan.icon, r#""E:\Apps\Fast View\fastview.exe",0"#);

        let find_key = |subkey: &str| {
            plan.keys
                .iter()
                .find(|k| k.subkey == subkey)
                .unwrap_or_else(|| panic!("Falta clave {subkey}"))
        };

        let app_key = find_key(r"Software\Classes\Applications\fastview.exe");
        assert!(
            app_key
                .values
                .contains(&(Some("FriendlyAppName"), "fastview".to_owned()))
        );
        assert_eq!(
            find_key(r"Software\Classes\Applications\fastview.exe\DefaultIcon").values,
            vec![(None, plan.icon.clone())]
        );
        assert_eq!(
            find_key(r"Software\Classes\Applications\fastview.exe\shell\open\command").values,
            vec![(None, plan.command.clone())]
        );

        let supported_types =
            &find_key(r"Software\Classes\Applications\fastview.exe\SupportedTypes").values;
        assert_eq!(supported_types.len(), 6);
        for ext in SUPPORTED_EXTENSIONS {
            assert!(supported_types.contains(&(Some(*ext), String::new())));
        }

        assert_eq!(
            find_key(r"Software\Classes\fastview.Image\DefaultIcon").values,
            vec![(None, plan.icon.clone())]
        );
        assert_eq!(
            find_key(r"Software\Classes\fastview.Image\shell\open\command").values,
            vec![(None, plan.command.clone())]
        );

        let caps = &find_key(r"Software\fastview\Capabilities").values;
        assert!(caps.contains(&(Some("ApplicationName"), "fastview".to_owned())));
        assert!(caps.contains(&(
            Some("ApplicationDescription"),
            "Visor de imágenes instantáneo y ligero".to_owned()
        )));
        assert!(caps.contains(&(Some("ApplicationIcon"), plan.icon.clone())));

        let file_assocs = &find_key(r"Software\fastview\Capabilities\FileAssociations").values;
        assert_eq!(file_assocs.len(), 6);
        for ext in SUPPORTED_EXTENSIONS {
            assert!(file_assocs.contains(&(Some(*ext), "fastview.Image".to_owned())));
        }

        assert_eq!(
            find_key(r"Software\RegisteredApplications").values,
            vec![(
                Some("fastview"),
                r"Software\fastview\Capabilities".to_owned()
            )]
        );

        for ext in SUPPORTED_EXTENSIONS {
            let open_with = find_key(&format!(r"Software\Classes\{ext}\OpenWithProgids"));
            assert_eq!(
                open_with.values,
                vec![(Some("fastview.Image"), String::new())]
            );
        }

        assert!(
            plan.keys
                .iter()
                .all(|k| !k.subkey.contains("UserChoice") && !k.subkey.contains("HKLM"))
        );
    }

    #[test]
    fn unregister_targets_only_fastview_owned_keys_and_values() {
        assert_eq!(
            TREES_TO_DELETE,
            &[
                r"Software\Classes\Applications\fastview.exe",
                r"Software\Classes\fastview.Image",
                r"Software\fastview",
            ]
        );
        let values = values_to_delete();
        assert_eq!(values.len(), 1 + SUPPORTED_EXTENSIONS.len());
        assert!(values.contains(&(r"Software\RegisteredApplications".to_owned(), "fastview")));
        for ext in SUPPORTED_EXTENSIONS {
            assert!(values.contains(&(
                format!(r"Software\Classes\{ext}\OpenWithProgids"),
                "fastview.Image"
            )));
        }
    }

    #[test]
    fn supported_extensions_match_image_loader_extensions() {
        let from_loader: Vec<String> = crate::image_loader::EXTENSIONS
            .iter()
            .map(|ext| format!(".{ext}"))
            .collect();
        let expected: Vec<&str> = from_loader.iter().map(String::as_str).collect();
        assert_eq!(SUPPORTED_EXTENSIONS, expected.as_slice());
    }
}

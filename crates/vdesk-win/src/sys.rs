use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use vdesk_core::{RgbColor, TaskbarTheme};
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{BOOL, CloseHandle, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_LCONTROL, VK_LEFT, VK_LWIN, VK_RIGHT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SystemParametersInfoW,
};

const CF_UNICODETEXT: u32 = 13;
const RUN_SUBKEY: PCWSTR = w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE_NAME: PCWSTR = w!("vdesk-bar");

pub fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn path_to_wide_null(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn reg_read_dword(root: HKEY, subkey: PCWSTR, value_name: PCWSTR) -> Option<u32> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut data: u32 = 0;
        let mut data_len = size_of::<u32>() as u32;
        let mut value_type = REG_VALUE_TYPE::default();
        let res = RegQueryValueExW(
            hkey,
            value_name,
            None,
            Some(&mut value_type),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut data_len),
        );
        let _ = RegCloseKey(hkey);
        if res.is_ok() && value_type == REG_DWORD && data_len == 4 {
            Some(data)
        } else {
            None
        }
    }
}

pub fn reg_read_string(root: HKEY, subkey: PCWSTR, value_name: PCWSTR) -> Option<String> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let result = reg_read_string_from_hkey(hkey, value_name);
        let _ = RegCloseKey(hkey);
        result
    }
}

pub fn reg_read_string_from_hkey(hkey: HKEY, value_name: PCWSTR) -> Option<String> {
    unsafe {
        let mut data_len: u32 = 0;
        let mut value_type = REG_VALUE_TYPE::default();
        if RegQueryValueExW(
            hkey,
            value_name,
            None,
            Some(&mut value_type),
            None,
            Some(&mut data_len),
        )
        .is_err()
        {
            return None;
        }
        if value_type != REG_SZ || data_len == 0 {
            return None;
        }
        let mut buf = vec![0u16; (data_len as usize).div_ceil(2)];
        if RegQueryValueExW(
            hkey,
            value_name,
            None,
            Some(&mut value_type),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut data_len),
        )
        .is_err()
        {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

pub fn windows_version_and_build() -> (String, String) {
    let subkey = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let display_version = reg_read_string(HKEY_LOCAL_MACHINE, subkey, w!("DisplayVersion"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Windows 11".to_owned());
    let build = reg_read_string(HKEY_LOCAL_MACHINE, subkey, w!("CurrentBuildNumber"))
        .or_else(|| reg_read_string(HKEY_LOCAL_MACHINE, subkey, w!("CurrentBuild")))
        .unwrap_or_else(|| "unknown".to_owned());
    let ubr = reg_read_dword(HKEY_LOCAL_MACHINE, subkey, w!("UBR"));
    let full_build = match ubr {
        Some(u) => format!("{build}.{u}"),
        None => build,
    };
    (format!("Windows 11 {display_version}"), full_build)
}

pub fn read_taskbar_theme() -> TaskbarTheme {
    let subkey = w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    match reg_read_dword(HKEY_CURRENT_USER, subkey, w!("SystemUsesLightTheme")) {
        Some(1) => TaskbarTheme::Light,
        _ => TaskbarTheme::Dark,
    }
}

pub fn read_windows_accent() -> Option<RgbColor> {
    unsafe {
        let mut color: u32 = 0;
        let mut opaque = BOOL(0);
        if DwmGetColorizationColor(&mut color, &mut opaque).is_ok() {
            let r = ((color >> 16) & 0xFF) as u8;
            let g = ((color >> 8) & 0xFF) as u8;
            let b = (color & 0xFF) as u8;
            return Some(RgbColor::new(r, g, b));
        }
    }
    None
}

pub fn is_reduced_motion() -> bool {
    unsafe {
        let mut enabled = BOOL(1);
        let ok = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut BOOL as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if ok.is_ok() {
            !enabled.as_bool()
        } else {
            false
        }
    }
}

pub fn current_exe_path_string() -> Result<String, String> {
    unsafe {
        let mut buf = vec![0u16; 1024];
        let len = GetModuleFileNameW(None, &mut buf) as usize;
        if len == 0 || len >= buf.len() {
            return Err("GetModuleFileNameW failed".to_owned());
        }
        Ok(String::from_utf16_lossy(&buf[..len]))
    }
}

pub fn sync_launch_at_login(enabled: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        let err = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            0,
            None,
            windows::Win32::System::Registry::REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        );
        if err.is_err() {
            return Err(format!("RegCreateKeyExW failed: {:?}", err));
        }

        let res = if enabled {
            let exe = current_exe_path_string()?;
            let quoted = format!("\"{exe}\"");
            let wide = to_wide_null(&quoted);
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let werr = RegSetValueExW(hkey, RUN_VALUE_NAME, 0, REG_SZ, Some(bytes));
            if werr.is_err() {
                Err(format!("RegSetValueExW failed: {:?}", werr))
            } else {
                Ok(())
            }
        } else {
            let derr = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            // ERROR_FILE_NOT_FOUND (2) is fine when removing an absent value.
            if derr.is_ok() || derr.0 == 2 {
                Ok(())
            } else {
                Err(format!("RegDeleteValueW failed: {:?}", derr))
            }
        };

        let _ = RegCloseKey(hkey);
        res
    }
}

pub fn open_file_in_shell(path: &Path) -> Result<(), String> {
    let wide = path_to_wide_null(path);
    unsafe {
        let hinst = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
        if (hinst.0 as isize) <= 32 {
            return Err(format!("ShellExecuteW failed with code {}", hinst.0 as isize));
        }
    }
    Ok(())
}

pub fn copy_text_to_clipboard(hwnd: HWND, text: &str) -> Result<(), String> {
    let wide = to_wide_null(text);
    let byte_len = wide.len() * size_of::<u16>();
    unsafe {
        OpenClipboard(hwnd).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let _ = EmptyClipboard();

        let hmem: HGLOBAL = match GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            Ok(h) => h,
            Err(e) => {
                let _ = CloseClipboard();
                return Err(format!("GlobalAlloc failed: {e}"));
            }
        };

        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = CloseClipboard();
            return Err("GlobalLock returned null".to_owned());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
        let _ = GlobalUnlock(hmem);

        if SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0)).is_err() {
            let _ = CloseClipboard();
            return Err("SetClipboardData failed".to_owned());
        }
        let _ = CloseClipboard();
    }
    Ok(())
}

pub fn send_desktop_step_keys(delta: isize) {
    if delta == 0 {
        return;
    }
    let arrow = if delta > 0 { VK_RIGHT } else { VK_LEFT };
    let steps = delta.unsigned_abs().min(32);

    let make_key = |vk: VIRTUAL_KEY, up: bool, extended: bool| -> INPUT {
        let mut flags = windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0);
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    };

    for _ in 0..steps {
        let inputs = [
            make_key(VK_LWIN, false, false),
            make_key(VK_LCONTROL, false, false),
            make_key(arrow, false, true),
            make_key(arrow, true, true),
            make_key(VK_LCONTROL, true, false),
            make_key(VK_LWIN, true, false),
        ];
        unsafe {
            let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
        }
    }
}

pub fn is_process_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut TOKEN_ELEVATION as *mut _),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        let _ = CloseHandle(token);
        ok.is_ok() && elevation.TokenIsElevated != 0
    }
}

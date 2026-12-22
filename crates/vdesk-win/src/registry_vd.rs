use crate::sys::{reg_read_string_from_hkey, to_wide_null};
use vdesk_core::{format_guid, parse_guid};
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, REG_BINARY, REG_NOTIFY_CHANGE_LAST_SET,
    REG_NOTIFY_CHANGE_NAME, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegNotifyChangeKeyValue,
    RegOpenKeyExW, RegQueryValueExW,
};

const VD_ROOT_SUBKEY: PCWSTR = w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");

#[derive(Debug, Clone)]
pub struct RegistryDesktopEntry {
    pub id: [u8; 16],
    pub name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RegistryDesktopState {
    pub desktops: Vec<RegistryDesktopEntry>,
    pub current: Option<[u8; 16]>,
}

pub fn read_registry_desktops() -> Result<RegistryDesktopState, String> {
    unsafe {
        let mut hkey = HKEY::default();
        let err = RegOpenKeyExW(HKEY_CURRENT_USER, VD_ROOT_SUBKEY, 0, KEY_READ, &mut hkey);
        if err.is_err() {
            return Err(format!("failed to open VirtualDesktops registry key: {:?}", err));
        }

        let ids_raw = query_binary_value(hkey, w!("VirtualDesktopIDs"));
        let current = query_current_guid(hkey);

        let mut desktops = Vec::new();
        if let Some(bytes) = ids_raw {
            for chunk in bytes.chunks_exact(16) {
                let mut id = [0u8; 16];
                id.copy_from_slice(chunk);
                let name = read_desktop_name(hkey, &id);
                desktops.push(RegistryDesktopEntry { id, name });
            }
        } else if let Some(cur) = current {
            let name = read_desktop_name(hkey, &cur);
            desktops.push(RegistryDesktopEntry { id: cur, name });
        }

        let _ = RegCloseKey(hkey);

        Ok(RegistryDesktopState { desktops, current })
    }
}

unsafe fn query_binary_value(hkey: HKEY, name: PCWSTR) -> Option<Vec<u8>> {
    let mut len = 0u32;
    let mut ty = REG_VALUE_TYPE::default();
    if RegQueryValueExW(hkey, name, None, Some(&mut ty), None, Some(&mut len)).is_err() {
        return None;
    }
    if ty != REG_BINARY || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    if RegQueryValueExW(
        hkey,
        name,
        None,
        Some(&mut ty),
        Some(buf.as_mut_ptr()),
        Some(&mut len),
    )
    .is_err()
    {
        return None;
    }
    buf.truncate(len as usize);
    Some(buf)
}

unsafe fn query_current_guid(hkey: HKEY) -> Option<[u8; 16]> {
    let mut len = 0u32;
    let mut ty = REG_VALUE_TYPE::default();
    let name = w!("CurrentVirtualDesktop");
    if RegQueryValueExW(hkey, name, None, Some(&mut ty), None, Some(&mut len)).is_err() {
        return None;
    }
    if ty == REG_BINARY && len == 16 {
        let mut out = [0u8; 16];
        if RegQueryValueExW(
            hkey,
            name,
            None,
            Some(&mut ty),
            Some(out.as_mut_ptr()),
            Some(&mut len),
        )
        .is_ok()
            && len == 16
        {
            return Some(out);
        }
    } else if ty == REG_SZ && len > 0 {
        let s = reg_read_string_from_hkey(hkey, name)?;
        return parse_guid(&s);
    }
    None
}

unsafe fn read_desktop_name(root_hkey: HKEY, id: &[u8; 16]) -> Option<String> {
    let sub = format!("Desktops\\{{{}}}", format_guid(id));
    let wide = to_wide_null(&sub);
    let mut sub_hkey = HKEY::default();
    if RegOpenKeyExW(
        root_hkey,
        PCWSTR(wide.as_ptr()),
        0,
        KEY_READ,
        &mut sub_hkey,
    )
    .is_err()
    {
        return None;
    }
    let name = reg_read_string_from_hkey(sub_hkey, w!("Name"))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let _ = RegCloseKey(sub_hkey);
    name
}

pub struct RegistryKeyWatch {
    hkey: HKEY,
}

impl RegistryKeyWatch {
    pub fn open() -> Result<Self, String> {
        unsafe {
            let mut hkey = HKEY::default();
            let err = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                VD_ROOT_SUBKEY,
                0,
                KEY_NOTIFY | KEY_READ,
                &mut hkey,
            );
            if err.is_err() {
                return Err(format!("RegOpenKeyExW(KEY_NOTIFY) failed: {:?}", err));
            }
            Ok(Self { hkey })
        }
    }

    pub fn arm(&self, event: HANDLE) -> Result<(), String> {
        unsafe {
            let err = RegNotifyChangeKeyValue(
                self.hkey,
                true,
                REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME,
                event,
                true,
            );
            if err.is_err() {
                return Err(format!("RegNotifyChangeKeyValue failed: {:?}", err));
            }
            Ok(())
        }
    }
}

impl Drop for RegistryKeyWatch {
    fn drop(&mut self) {
        unsafe {
            if !self.hkey.is_invalid() {
                let _ = RegCloseKey(self.hkey);
            }
        }
    }
}

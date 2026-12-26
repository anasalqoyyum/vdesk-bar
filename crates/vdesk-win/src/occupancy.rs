use std::collections::HashSet;
use std::mem::size_of;
use windows::core::{GUID, HRESULT};
use windows::Win32::Foundation::{BOOL, CO_E_OBJNOTCONNECTED, HWND, LPARAM, RPC_E_DISCONNECTED};
use windows::Win32::Graphics::Dwm::{
    DWM_CLOAKED_APP, DWM_CLOAKED_INHERITED, DWMWA_CLOAKED, DwmGetWindowAttribute,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

const RPC_S_SERVER_UNAVAILABLE: HRESULT = HRESULT(0x8007_06BA_u32 as i32);

pub fn guid_to_bytes(g: &GUID) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&g.data1.to_le_bytes());
    out[4..6].copy_from_slice(&g.data2.to_le_bytes());
    out[6..8].copy_from_slice(&g.data3.to_le_bytes());
    out[8..16].copy_from_slice(&g.data4);
    out
}

pub fn bytes_to_guid(bytes: &[u8; 16]) -> GUID {
    let data1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let data2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let data3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    let mut data4 = [0u8; 8];
    data4.copy_from_slice(&bytes[8..16]);
    GUID::from_values(data1, data2, data3, data4)
}

pub struct OccupancyScanner {
    vdm: Option<IVirtualDesktopManager>,
    self_pid: u32,
    last_scan_complete: bool,
}

impl Default for OccupancyScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl OccupancyScanner {
    pub fn new() -> Self {
        let vdm = unsafe {
            CoCreateInstance::<_, IVirtualDesktopManager>(
                &VirtualDesktopManager,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .ok()
        };
        let self_pid = std::process::id();
        Self {
            vdm,
            self_pid,
            last_scan_complete: false,
        }
    }

    pub fn reconnect(&mut self) {
        self.vdm = unsafe {
            CoCreateInstance::<_, IVirtualDesktopManager>(
                &VirtualDesktopManager,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .ok()
        };
    }

    /// False when Explorer was unreachable during the last scan, so windows may be missing from it.
    pub fn last_scan_complete(&self) -> bool {
        self.last_scan_complete
    }

    /// Scans all qualifying visible top-level windows and returns the set of occupied desktop GUIDs.
    pub fn scan(&mut self, active_desktop_id: Option<[u8; 16]>, use_winvd_pin_check: bool) -> HashSet<[u8; 16]> {
        self.last_scan_complete = false;
        if self.vdm.is_none() {
            self.reconnect();
        }
        let Some(vdm) = &self.vdm else {
            return HashSet::new();
        };

        let mut occupied = HashSet::new();
        let mut complete = true;
        for hwnd in top_level_windows() {
            if !self.is_candidate_window(hwnd) {
                continue;
            }

            let guid = match unsafe { vdm.GetWindowDesktopId(hwnd) } {
                Ok(g) if g != GUID::zeroed() => g,
                Ok(_) => continue,
                Err(err) => {
                    complete &= !is_explorer_unreachable(err.code());
                    continue;
                }
            };

            if use_winvd_pin_check && is_pinned(hwnd) {
                continue;
            }

            let desktop_bytes = guid_to_bytes(&guid);
            let cloaked = get_cloaked_flags(hwnd);
            let on_active = active_desktop_id == Some(desktop_bytes);

            if on_active {
                if cloaked != 0 {
                    continue;
                }
            } else {
                // Inactive desktops have windows cloaked by the shell (DWM_CLOAKED_SHELL).
                // Reject windows hidden by the app itself or inherited cloaking.
                if (cloaked & (DWM_CLOAKED_APP | DWM_CLOAKED_INHERITED)) != 0 {
                    continue;
                }
            }

            occupied.insert(desktop_bytes);
        }

        self.last_scan_complete = complete;
        occupied
    }

    /// Returns the frontmost restored window on the current desktop.
    pub fn topmost_on_current_desktop(&self) -> Option<HWND> {
        let vdm = self.vdm.as_ref()?;
        top_level_windows().into_iter().find(|&hwnd| {
            self.is_candidate_window(hwnd)
                && get_cloaked_flags(hwnd) == 0
                && unsafe {
                    !IsIconic(hwnd).as_bool()
                        && vdm
                            .IsWindowOnCurrentVirtualDesktop(hwnd)
                            .is_ok_and(|on_current| on_current.as_bool())
                }
        })
    }

    pub fn is_candidate_window(&self, hwnd: HWND) -> bool {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return false;
            }

            let mut pid = 0u32;
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == self.self_pid {
                return false;
            }

            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let is_app_window = (ex_style & WS_EX_APPWINDOW.0) != 0;
            if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && !is_app_window {
                return false;
            }

            if !is_app_window {
                if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
                    if !owner.0.is_null() {
                        return false;
                    }
                }
            }

            let mut class_buf = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut class_buf) as usize;
            if len > 0 {
                let class = String::from_utf16_lossy(&class_buf[..len]);
                if matches!(
                    class.as_str(),
                    "Shell_TrayWnd"
                        | "Shell_SecondaryTrayWnd"
                        | "Progman"
                        | "WorkerW"
                        | "Windows.UI.Core.CoreWindow"
                ) {
                    return false;
                }
            }

            true
        }
    }
}

pub fn is_pinned(hwnd: HWND) -> bool {
    winvd::is_pinned_window(hwnd).unwrap_or(false) || winvd::is_pinned_app(hwnd).unwrap_or(false)
}

pub fn is_explorer_unreachable(code: HRESULT) -> bool {
    [
        RPC_E_DISCONNECTED,
        CO_E_OBJNOTCONNECTED,
        RPC_S_SERVER_UNAVAILABLE,
    ]
    .contains(&code)
}

fn top_level_windows() -> Vec<HWND> {
    let mut windows = Vec::<HWND>::with_capacity(64);
    unsafe {
        let _ = EnumWindows(
            Some(collect_top_level_windows),
            LPARAM(&mut windows as *mut Vec<HWND> as isize),
        );
    }
    windows
}

fn get_cloaked_flags(hwnd: HWND) -> u32 {
    unsafe {
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            size_of::<u32>() as u32,
        )
        .is_ok()
        {
            cloaked
        } else {
            0
        }
    }
}

unsafe extern "system" fn collect_top_level_windows(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<HWND>);
    list.push(hwnd);
    BOOL(1)
}

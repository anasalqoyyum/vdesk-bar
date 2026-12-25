use std::mem::size_of;
use vdesk_core::{dip_to_px, Anchor, ResolvedMonitorConfig};
use windows::core::w;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, ScreenToClient, MONITORINFO, MONITORINFOEXW,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetClassNameW, GetClientRect, GetWindowRect,
};

const MONITORINFOF_PRIMARY: u32 = 1;

#[derive(Debug, Clone)]
pub struct TaskbarInfo {
    pub taskbar_hwnd: HWND,
    pub monitor_handle: isize,
    pub monitor_index: usize,
    pub device_name: String,
    pub is_primary: bool,
    pub dpi: u32,
    pub client_width_px: i32,
    pub client_height_px: i32,
    pub monitor_left: i32,
    pub monitor_top: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostPlacement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub fn format_hwnd(hwnd: HWND) -> String {
    format!("0x{:08X}", hwnd.0 as usize)
}

pub fn discover_taskbars() -> Vec<TaskbarInfo> {
    let mut raw_hwnds = Vec::<(HWND, bool)>::new();
    unsafe {
        let _ = EnumWindows(
            Some(enum_taskbars_proc),
            LPARAM(&mut raw_hwnds as *mut Vec<(HWND, bool)> as isize),
        );
    }

    let mut list = Vec::with_capacity(raw_hwnds.len());
    for (hwnd, is_shell_tray) in raw_hwnds {
        if let Some(info) = inspect_taskbar(hwnd, is_shell_tray) {
            list.push(info);
        }
    }

    // Deterministic order: primary monitor first (index 0), then left-to-right, top-to-bottom.
    list.sort_by_key(|t| {
        (
            !t.is_primary,
            t.monitor_left,
            t.monitor_top,
            t.device_name.clone(),
        )
    });
    for (i, item) in list.iter_mut().enumerate() {
        item.monitor_index = i;
    }

    list
}

fn inspect_taskbar(hwnd: HWND, is_shell_tray: bool) -> Option<TaskbarInfo> {
    unsafe {
        let mut client = RECT::default();
        if GetClientRect(hwnd, &mut client).is_err() {
            return None;
        }
        let client_width_px = (client.right - client.left).max(1);
        let client_height_px = (client.bottom - client.top).max(1);

        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mon_info = MONITORINFOEXW::default();
        mon_info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let has_mon = GetMonitorInfoW(
            hmon,
            &mut mon_info as *mut MONITORINFOEXW as *mut MONITORINFO,
        )
        .as_bool();

        let (device_name, is_primary, monitor_left, monitor_top) = if has_mon {
            let end = mon_info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(mon_info.szDevice.len());
            let name = String::from_utf16_lossy(&mon_info.szDevice[..end]);
            let primary =
                is_shell_tray || (mon_info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
            (
                name,
                primary,
                mon_info.monitorInfo.rcMonitor.left,
                mon_info.monitorInfo.rcMonitor.top,
            )
        } else {
            (
                if is_shell_tray {
                    r"\\.\DISPLAY1".to_owned()
                } else {
                    "UNKNOWN".to_owned()
                },
                is_shell_tray,
                0,
                0,
            )
        };

        let dpi_raw = GetDpiForWindow(hwnd);
        let dpi = if dpi_raw == 0 { 96 } else { dpi_raw };

        Some(TaskbarInfo {
            taskbar_hwnd: hwnd,
            monitor_handle: hmon.0 as isize,
            monitor_index: 0,
            device_name,
            is_primary,
            dpi,
            client_width_px,
            client_height_px,
            monitor_left,
            monitor_top,
        })
    }
}

pub fn compute_host_placement(
    taskbar: &TaskbarInfo,
    resolved: ResolvedMonitorConfig,
    strip_width_px: i32,
) -> HostPlacement {
    let width = strip_width_px.max(1).min(taskbar.client_width_px.max(1));
    let height = taskbar.client_height_px.max(1);
    let offset_x_px = dip_to_px(resolved.offset_x as f32, taskbar.dpi);
    let offset_y_px = dip_to_px(resolved.offset_y as f32, taskbar.dpi);

    let x = match resolved.anchor {
        Anchor::TaskbarLeft => offset_x_px,
        Anchor::TaskbarRight => {
            let right_edge = find_right_anchor_edge_px(taskbar);
            right_edge - width - offset_x_px
        }
    };

    let clamped_x = x.clamp(0, (taskbar.client_width_px - width).max(0));
    HostPlacement {
        x: clamped_x,
        y: offset_y_px,
        width,
        height,
    }
}

fn find_right_anchor_edge_px(taskbar: &TaskbarInfo) -> i32 {
    unsafe {
        if taskbar.is_primary {
            if let Ok(tray) = FindWindowExW(
                taskbar.taskbar_hwnd,
                HWND::default(),
                w!("TrayNotifyWnd"),
                None,
            ) {
                if !tray.0.is_null() {
                    let mut tray_rect = RECT::default();
                    if GetWindowRect(tray, &mut tray_rect).is_ok() {
                        let mut pt = POINT {
                            x: tray_rect.left,
                            y: tray_rect.top,
                        };
                        if ScreenToClient(taskbar.taskbar_hwnd, &mut pt).as_bool() && pt.x > 0 {
                            return pt.x;
                        }
                    }
                }
            }
        }
    }
    taskbar.client_width_px
}

unsafe extern "system" fn enum_taskbars_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let mut buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut buf) as usize;
    if len > 0 {
        let class = String::from_utf16_lossy(&buf[..len]);
        if class == "Shell_TrayWnd" {
            let list = &mut *(lparam.0 as *mut Vec<(HWND, bool)>);
            list.push((hwnd, true));
        } else if class == "Shell_SecondaryTrayWnd" {
            let list = &mut *(lparam.0 as *mut Vec<(HWND, bool)>);
            list.push((hwnd, false));
        }
    }
    BOOL(1)
}

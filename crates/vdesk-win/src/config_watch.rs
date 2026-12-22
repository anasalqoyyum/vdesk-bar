use crate::sys::path_to_wide_null;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use vdesk_core::resolve_config_dir;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const DEBOUNCE_MS: u64 = 150;

pub struct ConfigWatcher {
    stop_flag: Arc<AtomicBool>,
    stop_event: usize,
    thread: Option<JoinHandle<()>>,
}

impl ConfigWatcher {
    pub fn start(config_path: PathBuf, notify_hwnd: HWND, notify_msg: u32) -> Result<Self, String> {
        let stop_event = unsafe {
            CreateEventW(None, true, false, None)
                .map_err(|e| format!("CreateEventW failed: {e}"))?
        };
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_flag_bg = Arc::clone(&stop_flag);
        let stop_event_raw = stop_event.0 as usize;
        let hwnd_raw = notify_hwnd.0 as usize;

        let thread = thread::Builder::new()
            .name("vdesk-config-watch".into())
            .spawn(move || {
                watch_loop(
                    &config_path,
                    HWND(hwnd_raw as *mut _),
                    notify_msg,
                    stop_flag_bg,
                    HANDLE(stop_event_raw as *mut _),
                );
            })
            .map_err(|e| format!("failed to spawn config watch thread: {e}"))?;

        Ok(Self {
            stop_flag,
            stop_event: stop_event_raw,
            thread: Some(thread),
        })
    }
}

impl Drop for ConfigWatcher {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        unsafe {
            let _ = SetEvent(HANDLE(self.stop_event as *mut _));
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        unsafe {
            let _ = CloseHandle(HANDLE(self.stop_event as *mut _));
        }
    }
}

fn nearest_existing_dir(target_dir: &Path) -> Option<PathBuf> {
    let mut cur = target_dir;
    loop {
        if cur.is_dir() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

fn watch_loop(
    config_path: &Path,
    notify_hwnd: HWND,
    notify_msg: u32,
    stop_flag: Arc<AtomicBool>,
    stop_event: HANDLE,
) {
    let target_dir = resolve_config_dir(config_path);
    let io_event = match unsafe { CreateEventW(None, true, false, None) } {
        Ok(ev) => ev,
        Err(_) => return,
    };

    let mut buffer = vec![0u8; 8192];

    while !stop_flag.load(Ordering::SeqCst) {
        let Some(watch_dir) = nearest_existing_dir(&target_dir) else {
            thread::sleep(Duration::from_millis(500));
            continue;
        };
        let watching_target = watch_dir == target_dir;
        let wide = path_to_wide_null(&watch_dir);

        let dir_handle = match unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
        } {
            Ok(h) => h,
            Err(_) => {
                thread::sleep(Duration::from_millis(500));
                continue;
            }
        };

        let mut pending_deadline: Option<Instant> = None;

        while !stop_flag.load(Ordering::SeqCst) {
            if !watching_target && target_dir.is_dir() {
                // Target directory was created; reopen directly on target_dir and notify.
                unsafe {
                    let _ = PostMessageW(notify_hwnd, notify_msg, WPARAM(0), LPARAM(0));
                }
                break;
            }

            unsafe {
                let _ = ResetEvent(io_event);
            }
            let mut overlapped = OVERLAPPED {
                hEvent: io_event,
                ..Default::default()
            };

            let filter = FILE_NOTIFY_CHANGE_FILE_NAME
                | FILE_NOTIFY_CHANGE_LAST_WRITE
                | FILE_NOTIFY_CHANGE_SIZE
                | FILE_NOTIFY_CHANGE_CREATION;

            let read_ok = unsafe {
                ReadDirectoryChangesW(
                    dir_handle,
                    buffer.as_mut_ptr() as *mut _,
                    buffer.len() as u32,
                    !watching_target,
                    filter,
                    None,
                    Some(&mut overlapped),
                    None,
                )
            };

            if read_ok.is_err() {
                break;
            }

            // Wait for I/O completion, stop event, or debounce deadline.
            let mut reopen = false;
            loop {
                let timeout_ms = match pending_deadline {
                    Some(deadline) => {
                        let now = Instant::now();
                        if now >= deadline {
                            unsafe {
                                let _ = PostMessageW(notify_hwnd, notify_msg, WPARAM(0), LPARAM(0));
                            }
                            pending_deadline = None;
                            windows::Win32::System::Threading::INFINITE
                        } else {
                            deadline.duration_since(now).as_millis().min(u32::MAX as u128) as u32
                        }
                    }
                    None => windows::Win32::System::Threading::INFINITE,
                };

                let handles = [stop_event, io_event];
                let wait = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
                if wait == WAIT_OBJECT_0 {
                    // Stop requested.
                    unsafe {
                        let _ = CancelIoEx(dir_handle, Some(&overlapped));
                    }
                    reopen = true;
                    break;
                } else if wait.0 == WAIT_OBJECT_0.0 + 1 {
                    let mut transferred = 0u32;
                    let res = unsafe {
                        GetOverlappedResult(dir_handle, &overlapped, &mut transferred, false)
                    };
                    if res.is_err() {
                        reopen = true;
                        break;
                    }
                    pending_deadline = Some(Instant::now() + Duration::from_millis(DEBOUNCE_MS));
                    break;
                } else {
                    // Timeout expired -> fire pending debounce notification and keep waiting on the same ReadDirectoryChangesW.
                    if pending_deadline.take().is_some() {
                        unsafe {
                            let _ = PostMessageW(notify_hwnd, notify_msg, WPARAM(0), LPARAM(0));
                        }
                    }
                    if !watching_target && target_dir.is_dir() {
                        unsafe {
                            let _ = CancelIoEx(dir_handle, Some(&overlapped));
                        }
                        reopen = true;
                        break;
                    }
                }
            }

            if reopen {
                break;
            }
        }

        unsafe {
            let _ = CloseHandle(dir_handle);
        }
    }

    unsafe {
        let _ = CloseHandle(io_event);
    }
}

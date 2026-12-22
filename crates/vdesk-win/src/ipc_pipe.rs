use crate::sys::to_wide_null;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use vdesk_core::{IpcRequest, IpcResponse, PIPE_NAME, decode_line, encode_line};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE,
    GetLastError, HANDLE, HLOCAL, HWND, INVALID_HANDLE_VALUE, LPARAM, LocalFree, WAIT_OBJECT_0,
    WPARAM,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, FlushFileBuffers,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, OpenProcessToken, SetEvent, WaitForMultipleObjects,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub struct PendingIpcRequest {
    pub request: IpcRequest,
    pub reply_tx: mpsc::SyncSender<IpcResponse>,
}

pub struct IpcPipeServer {
    stop_flag: Arc<AtomicBool>,
    stop_event: usize,
    thread: Option<JoinHandle<()>>,
}

impl IpcPipeServer {
    pub fn start(
        notify_hwnd: HWND,
        notify_msg: u32,
        req_tx: mpsc::Sender<PendingIpcRequest>,
    ) -> Result<Self, String> {
        let stop_event = unsafe {
            CreateEventW(None, true, false, None)
                .map_err(|e| format!("CreateEventW(ipc) failed: {e}"))?
        };
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_flag_bg = Arc::clone(&stop_flag);
        let stop_event_raw = stop_event.0 as usize;
        let hwnd_raw = notify_hwnd.0 as usize;

        let thread = thread::Builder::new()
            .name("vdesk-ipc-pipe".into())
            .spawn(move || {
                pipe_server_loop(
                    HWND(hwnd_raw as *mut _),
                    notify_msg,
                    req_tx,
                    stop_flag_bg,
                    HANDLE(stop_event_raw as *mut _),
                );
            })
            .map_err(|e| format!("failed to spawn IPC pipe thread: {e}"))?;

        Ok(Self {
            stop_flag,
            stop_event: stop_event_raw,
            thread: Some(thread),
        })
    }
}

impl Drop for IpcPipeServer {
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

fn current_user_sid_string() -> Result<String, String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|e| format!("OpenProcessToken failed: {e}"))?;

        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if needed == 0 {
            let _ = CloseHandle(token);
            return Err("GetTokenInformation(TokenUser) returned size 0".to_owned());
        }

        let mut buf = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut _),
            needed,
            &mut needed,
        );
        let _ = CloseHandle(token);
        ok.map_err(|e| format!("GetTokenInformation(TokenUser) failed: {e}"))?;

        let token_user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_pwstr = PWSTR::null();
        ConvertSidToStringSidW(token_user.User.Sid, &mut sid_pwstr)
            .map_err(|e| format!("ConvertSidToStringSidW failed: {e}"))?;

        let sid = sid_pwstr
            .to_string()
            .map_err(|e| format!("invalid SID UTF-16: {e}"))?;
        let _ = LocalFree(HLOCAL(sid_pwstr.0 as *mut _));
        Ok(sid)
    }
}

struct SecurityDescriptorGuard {
    sd: PSECURITY_DESCRIPTOR,
}

impl SecurityDescriptorGuard {
    fn for_current_user() -> Result<Self, String> {
        let sid = current_user_sid_string()?;
        // Protected DACL granting GENERIC_ALL strictly to the current user's SID.
        let sddl = format!("D:P(A;;GA;;;{sid})");
        let wide = to_wide_null(&sddl);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| format!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {e}"))?;
        }
        Ok(Self { sd })
    }
}

impl Drop for SecurityDescriptorGuard {
    fn drop(&mut self) {
        if !self.sd.0.is_null() {
            unsafe {
                let _ = LocalFree(HLOCAL(self.sd.0));
            }
        }
    }
}

fn pipe_server_loop(
    notify_hwnd: HWND,
    notify_msg: u32,
    req_tx: mpsc::Sender<PendingIpcRequest>,
    stop_flag: Arc<AtomicBool>,
    stop_event: HANDLE,
) {
    let pipe_wide = to_wide_null(PIPE_NAME);
    let sd_guard = SecurityDescriptorGuard::for_current_user().ok();
    let connect_event = match unsafe { CreateEventW(None, true, false, None) } {
        Ok(ev) => ev,
        Err(_) => return,
    };

    while !stop_flag.load(Ordering::SeqCst) {
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd_guard
                .as_ref()
                .map(|g| g.sd.0)
                .unwrap_or(null_mut()),
            bInheritHandle: false.into(),
        };

        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(pipe_wide.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                4,
                8192,
                8192,
                0,
                if sd_guard.is_some() {
                    Some(&mut sa as *mut SECURITY_ATTRIBUTES as *const _)
                } else {
                    None
                },
            )
        };

        if pipe == INVALID_HANDLE_VALUE {
            thread::sleep(Duration::from_millis(250));
            continue;
        }

        let connected = wait_for_client(pipe, connect_event, stop_event);
        if !connected {
            unsafe {
                let _ = CloseHandle(pipe);
            }
            continue;
        }

        if let Some(line) = read_pipe_line(pipe) {
            let response = match decode_line::<IpcRequest>(&line) {
                Ok(request) => {
                    let (reply_tx, reply_rx) = mpsc::sync_channel::<IpcResponse>(1);
                    if req_tx.send(PendingIpcRequest { request, reply_tx }).is_ok() {
                        unsafe {
                            let _ = PostMessageW(notify_hwnd, notify_msg, WPARAM(0), LPARAM(0));
                        }
                        reply_rx
                            .recv_timeout(Duration::from_secs(3))
                            .unwrap_or_else(|_| IpcResponse::Error {
                                message: "timed out waiting for vdesk-bar response".to_owned(),
                            })
                    } else {
                        IpcResponse::Error {
                            message: "vdesk-bar is shutting down".to_owned(),
                        }
                    }
                }
                Err(err) => IpcResponse::Error {
                    message: format!("invalid request JSON: {err}"),
                },
            };

            if let Ok(wire) = encode_line(&response) {
                let _ = write_all_overlapped(pipe, wire.as_bytes());
                unsafe {
                    let _ = FlushFileBuffers(pipe);
                }
            }
        }

        unsafe {
            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
        }
    }

    unsafe {
        let _ = CloseHandle(connect_event);
    }
}

fn wait_for_client(pipe: HANDLE, connect_event: HANDLE, stop_event: HANDLE) -> bool {
    unsafe {
        let mut overlapped = OVERLAPPED {
            hEvent: connect_event,
            ..Default::default()
        };

        match ConnectNamedPipe(pipe, Some(&mut overlapped)) {
            Ok(()) => true,
            Err(_) => {
                let err = GetLastError();
                if err == ERROR_PIPE_CONNECTED {
                    return true;
                }
                if err != ERROR_IO_PENDING {
                    return false;
                }
                let handles = [stop_event, connect_event];
                let wait = WaitForMultipleObjects(&handles, false, INFINITE);
                if wait == WAIT_OBJECT_0 {
                    let _ = CancelIoEx(pipe, Some(&overlapped));
                    return false;
                }
                let mut transferred = 0u32;
                GetOverlappedResult(pipe, &overlapped, &mut transferred, false).is_ok()
            }
        }
    }
}

fn read_pipe_line(pipe: HANDLE) -> Option<String> {
    let io_event = unsafe { CreateEventW(None, true, false, None).ok()? };
    let mut acc = Vec::with_capacity(256);
    let mut chunk = [0u8; 1024];

    loop {
        unsafe {
            let mut overlapped = OVERLAPPED {
                hEvent: io_event,
                ..Default::default()
            };
            let mut read = 0u32;
            let res = ReadFile(pipe, Some(&mut chunk), Some(&mut read), Some(&mut overlapped));
            let bytes_read = match res {
                Ok(()) => read as usize,
                Err(_) => {
                    if GetLastError() == ERROR_IO_PENDING {
                        let mut transferred = 0u32;
                        if GetOverlappedResult(pipe, &overlapped, &mut transferred, true).is_err() {
                            break;
                        }
                        transferred as usize
                    } else {
                        break;
                    }
                }
            };
            if bytes_read == 0 {
                break;
            }
            acc.extend_from_slice(&chunk[..bytes_read]);
            if acc.contains(&b'\n') || acc.len() > 64 * 1024 {
                break;
            }
        }
    }

    unsafe {
        let _ = CloseHandle(io_event);
    }
    if acc.is_empty() {
        None
    } else {
        Some(String::from_utf8_lossy(&acc).into_owned())
    }
}

fn write_all_overlapped(pipe: HANDLE, mut data: &[u8]) -> Result<(), String> {
    let io_event = unsafe {
        CreateEventW(None, true, false, None).map_err(|e| format!("CreateEventW failed: {e}"))?
    };

    while !data.is_empty() {
        unsafe {
            let mut overlapped = OVERLAPPED {
                hEvent: io_event,
                ..Default::default()
            };
            let mut written = 0u32;
            let res = WriteFile(pipe, Some(data), Some(&mut written), Some(&mut overlapped));
            let n = match res {
                Ok(()) => written as usize,
                Err(e) => {
                    if GetLastError() == ERROR_IO_PENDING {
                        let mut transferred = 0u32;
                        if let Err(oe) =
                            GetOverlappedResult(pipe, &overlapped, &mut transferred, true)
                        {
                            let _ = CloseHandle(io_event);
                            return Err(format!("GetOverlappedResult(write) failed: {oe}"));
                        }
                        transferred as usize
                    } else {
                        let _ = CloseHandle(io_event);
                        return Err(format!("WriteFile failed: {e}"));
                    }
                }
            };
            data = &data[n..];
        }
    }

    unsafe {
        let _ = CloseHandle(io_event);
    }
    Ok(())
}

pub fn send_ipc_request(request: &IpcRequest) -> Result<IpcResponse, String> {
    let pipe_wide = to_wide_null(PIPE_NAME);
    let wire = encode_line(request)?;

    let handle = unsafe {
        let mut last_err = String::new();
        let mut opened = None;
        for _ in 0..3 {
            match CreateFileW(
                PCWSTR(pipe_wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            ) {
                Ok(h) => {
                    opened = Some(h);
                    break;
                }
                Err(e) => {
                    last_err = format!("{e}");
                    let _ = WaitNamedPipeW(PCWSTR(pipe_wide.as_ptr()), 500);
                }
            }
        }
        opened.ok_or_else(|| {
            format!(
                "could not connect to running vdesk-bar on {} ({})",
                PIPE_NAME, last_err
            )
        })?
    };

    let result = (|| -> Result<IpcResponse, String> {
        let bytes = wire.as_bytes();
        let mut written = 0u32;
        unsafe {
            WriteFile(handle, Some(bytes), Some(&mut written), None)
                .map_err(|e| format!("pipe WriteFile failed: {e}"))?;
            let _ = FlushFileBuffers(handle);
        }

        let mut acc = Vec::with_capacity(512);
        let mut buf = [0u8; 1024];
        loop {
            let mut read = 0u32;
            let res = unsafe { ReadFile(handle, Some(&mut buf), Some(&mut read), None) };
            match res {
                Ok(()) if read > 0 => {
                    acc.extend_from_slice(&buf[..read as usize]);
                    if acc.contains(&b'\n') || acc.len() > 256 * 1024 {
                        break;
                    }
                }
                _ => break,
            }
        }

        if acc.is_empty() {
            return Err("vdesk-bar closed pipe without sending a response".to_owned());
        }
        let line = String::from_utf8_lossy(&acc);
        decode_line::<IpcResponse>(&line)
    })();

    unsafe {
        let _ = CloseHandle(handle);
    }
    result
}

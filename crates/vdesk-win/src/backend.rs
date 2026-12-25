use crate::occupancy::{bytes_to_guid, guid_to_bytes, OccupancyScanner};
use crate::registry_vd::{read_registry_desktops, RegistryKeyWatch};
use crate::sys::{send_desktop_step_keys, windows_version_and_build};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use vdesk_core::model::WorkspaceId;
use vdesk_core::{BackendMode, DesktopInfo, DesktopSnapshot};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW, TranslateMessage,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

const OCCUPANCY_DEBOUNCE_MS: u64 = 150;
const FOREGROUND_RECONCILE_MS: u64 = 1000;
const OBJID_WINDOW: i32 = 0;
const CHILDID_SELF: i32 = 0;

static WINVD_WAKE_EVENT: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone)]
struct WakingDesktopEvent;

impl From<winvd::DesktopEvent> for WakingDesktopEvent {
    fn from(_event: winvd::DesktopEvent) -> Self {
        let raw = WINVD_WAKE_EVENT.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(raw as *mut _));
            }
        }
        Self
    }
}

#[derive(Debug, Clone)]
pub enum WorkerCommand {
    SwitchToIndex(usize),
    StepRelative(isize),
    Refresh,
    ReconnectCom,
    UpdateFallbackKeystroke(bool),
    Shutdown,
}

pub struct BackendWorker {
    cmd_tx: mpsc::Sender<WorkerCommand>,
    wake_event: usize,
    snapshot: Arc<Mutex<DesktopSnapshot>>,
    thread: Option<JoinHandle<()>>,
}

impl BackendWorker {
    pub fn start(
        notify_hwnd: HWND,
        notify_msg: u32,
        force_fallback: bool,
        fallback_keystroke_switch: bool,
    ) -> Result<Self, String> {
        let (_, build) = windows_version_and_build();
        let snapshot = Arc::new(Mutex::new(DesktopSnapshot::empty(build.clone())));
        let snapshot_bg = Arc::clone(&snapshot);

        let wake_event = unsafe {
            CreateEventW(None, false, false, None)
                .map_err(|e| format!("CreateEventW(worker) failed: {e}"))?
        };
        let wake_raw = wake_event.0 as usize;
        let hwnd_raw = notify_hwnd.0 as usize;
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCommand>();

        let thread = thread::Builder::new()
            .name("vdesk-backend-sta".into())
            .spawn(move || {
                worker_thread_main(
                    HWND(hwnd_raw as *mut _),
                    notify_msg,
                    HANDLE(wake_raw as *mut _),
                    cmd_rx,
                    snapshot_bg,
                    build,
                    force_fallback,
                    fallback_keystroke_switch,
                );
            })
            .map_err(|e| format!("failed to spawn backend STA thread: {e}"))?;

        Ok(Self {
            cmd_tx,
            wake_event: wake_raw,
            snapshot,
            thread: Some(thread),
        })
    }

    pub fn snapshot(&self) -> DesktopSnapshot {
        self.snapshot
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_else(|_| DesktopSnapshot::empty("unknown"))
    }

    pub fn send(&self, cmd: WorkerCommand) {
        let _ = self.cmd_tx.send(cmd);
        unsafe {
            let _ = SetEvent(HANDLE(self.wake_event as *mut _));
        }
    }
}

impl Drop for BackendWorker {
    fn drop(&mut self) {
        self.send(WorkerCommand::Shutdown);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        unsafe {
            let _ = CloseHandle(HANDLE(self.wake_event as *mut _));
        }
    }
}

#[derive(Default)]
struct HookFlags {
    occupancy_deadline: Option<Instant>,
    foreground_reconcile_deadline: Option<Instant>,
}

thread_local! {
    static HOOK_FLAGS: RefCell<HookFlags> = RefCell::new(HookFlags::default());
}

unsafe extern "system" fn win_event_callback(
    _hook: HWINEVENTHOOK,
    event: u32,
    _hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if id_object != OBJID_WINDOW || id_child != CHILDID_SELF {
        return;
    }
    let now = Instant::now();
    HOOK_FLAGS.with(|cell| {
        let mut flags = cell.borrow_mut();
        flags.occupancy_deadline = Some(now + Duration::from_millis(OCCUPANCY_DEBOUNCE_MS));
        if event == EVENT_SYSTEM_FOREGROUND {
            flags.foreground_reconcile_deadline =
                Some(now + Duration::from_millis(FOREGROUND_RECONCILE_MS));
        }
    });
}

struct WinEventGuard(Vec<HWINEVENTHOOK>);

impl WinEventGuard {
    fn install() -> Self {
        let mut hooks = Vec::new();
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        unsafe {
            let h1 = SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_HIDE,
                None,
                Some(win_event_callback),
                0,
                0,
                flags,
            );
            if !h1.0.is_null() {
                hooks.push(h1);
            }
            let h2 = SetWinEventHook(
                EVENT_OBJECT_DESTROY,
                EVENT_OBJECT_DESTROY,
                None,
                Some(win_event_callback),
                0,
                0,
                flags,
            );
            if !h2.0.is_null() {
                hooks.push(h2);
            }
            let h3 = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_callback),
                0,
                0,
                flags,
            );
            if !h3.0.is_null() {
                hooks.push(h3);
            }
        }
        Self(hooks)
    }
}

impl Drop for WinEventGuard {
    fn drop(&mut self) {
        unsafe {
            for hook in self.0.drain(..) {
                let _ = UnhookWinEvent(hook);
            }
        }
    }
}

struct WorkerState {
    notify_hwnd: HWND,
    notify_msg: u32,
    windows_build: String,
    force_fallback: bool,
    fallback_keystroke_switch: bool,
    mode: BackendMode,
    last_error: Option<String>,
    scanner: OccupancyScanner,
    com_listener: Option<winvd::DesktopEventThread>,
    com_event_rx: Option<mpsc::Receiver<WakingDesktopEvent>>,
    com_reconnect_at: Option<Instant>,
    com_backoff_ms: u64,
    reg_watch: Option<RegistryKeyWatch>,
    reg_event: HANDLE,
    shared_snapshot: Arc<Mutex<DesktopSnapshot>>,
    last_published: DesktopSnapshot,
}

impl WorkerState {
    fn try_connect_com(&mut self) -> bool {
        if self.force_fallback {
            return false;
        }

        // Probe winvd COM calls on this STA thread first.
        match winvd::get_desktops().and_then(|list| {
            let cur = winvd::get_current_desktop()?;
            Ok((list, cur))
        }) {
            Ok(_) => {
                self.com_listener = None;
                let (tx, rx) = mpsc::channel::<WakingDesktopEvent>();
                match winvd::listen_desktop_events(tx) {
                    Ok(listener) => {
                        self.com_listener = Some(listener);
                        self.com_event_rx = Some(rx);
                        self.mode = BackendMode::ComFull;
                        self.last_error = None;
                        self.com_reconnect_at = None;
                        self.com_backoff_ms = 250;
                        true
                    }
                    Err(err) => {
                        self.handle_com_failure(err);
                        false
                    }
                }
            }
            Err(err) => {
                self.handle_com_failure(err);
                false
            }
        }
    }

    fn handle_com_failure(&mut self, err: winvd::Error) {
        let msg = format!("winvd COM error: {:?}", err);
        self.last_error = Some(msg);
        self.com_listener = None;
        self.com_event_rx = None;

        if is_transient_com_error(&err) {
            // Explorer is restarting; schedule exponential backoff retry and use registry in the meantime.
            self.com_reconnect_at =
                Some(Instant::now() + Duration::from_millis(self.com_backoff_ms));
            self.com_backoff_ms = (self.com_backoff_ms * 2).min(5000);
        } else {
            // Unsupported build / E_NOINTERFACE -> stay in Tier 2 registry fallback.
            self.com_reconnect_at = None;
        }
        self.activate_registry_fallback();
    }

    fn activate_registry_fallback(&mut self) {
        self.mode = BackendMode::RegistryFallback;
        if self.reg_watch.is_none() {
            if let Ok(watch) = RegistryKeyWatch::open() {
                let _ = watch.arm(self.reg_event);
                self.reg_watch = Some(watch);
            }
        }
    }

    fn refresh_snapshot(&mut self) {
        let next = match self.mode {
            BackendMode::Astur => unreachable!("native worker"),
            BackendMode::ComFull => match self.read_com_snapshot() {
                Ok(snap) => snap,
                Err(err) => {
                    self.handle_com_failure(err);
                    self.read_registry_snapshot()
                }
            },
            BackendMode::RegistryFallback | BackendMode::Unavailable => {
                self.read_registry_snapshot()
            }
        };

        if self.last_published.diff_changed(&next) {
            self.last_published = next.clone();
            if let Ok(mut guard) = self.shared_snapshot.lock() {
                *guard = next;
            }
            unsafe {
                let _ = PostMessageW(self.notify_hwnd, self.notify_msg, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn read_com_snapshot(&mut self) -> Result<DesktopSnapshot, winvd::Error> {
        let desktops_raw = winvd::get_desktops()?;
        let current_guid = winvd::get_current_desktop()?.get_id()?;
        let active_bytes = guid_to_bytes(&current_guid);
        let occupied: HashSet<[u8; 16]> = self.scanner.scan(Some(active_bytes), true);

        let mut desktops = Vec::with_capacity(desktops_raw.len());
        for (i, d) in desktops_raw.iter().enumerate() {
            let guid = d.get_id()?;
            let id = guid_to_bytes(&guid);
            let name = d
                .get_name()
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            desktops.push(DesktopInfo {
                id: WorkspaceId::Native(id),
                index: i + 1,
                name,
                is_active: id == active_bytes,
                is_occupied: occupied.contains(&id),
            });
        }

        Ok(DesktopSnapshot {
            backend_mode: BackendMode::ComFull,
            windows_build: self.windows_build.clone(),
            can_switch: true,
            desktops,
            last_error: self.last_error.clone(),
        })
    }

    fn read_registry_snapshot(&mut self) -> DesktopSnapshot {
        match read_registry_desktops() {
            Ok(reg) => {
                let active_id = reg.current.or_else(|| reg.desktops.first().map(|d| d.id));
                let occupied = self.scanner.scan(active_id, false);
                let desktops: Vec<DesktopInfo> = reg
                    .desktops
                    .into_iter()
                    .enumerate()
                    .map(|(i, entry)| DesktopInfo {
                        id: WorkspaceId::Native(entry.id),
                        index: i + 1,
                        name: entry.name,
                        is_active: active_id == Some(entry.id),
                        is_occupied: occupied.contains(&entry.id),
                    })
                    .collect();

                DesktopSnapshot {
                    backend_mode: if desktops.is_empty() {
                        BackendMode::Unavailable
                    } else {
                        BackendMode::RegistryFallback
                    },
                    windows_build: self.windows_build.clone(),
                    can_switch: self.fallback_keystroke_switch && !desktops.is_empty(),
                    desktops,
                    last_error: self.last_error.clone(),
                }
            }
            Err(err) => DesktopSnapshot {
                backend_mode: BackendMode::Unavailable,
                windows_build: self.windows_build.clone(),
                can_switch: false,
                desktops: Vec::new(),
                last_error: Some(
                    self.last_error
                        .clone()
                        .map(|e| format!("{e}; {err}"))
                        .unwrap_or(err),
                ),
            },
        }
    }

    fn handle_switch(&mut self, target_index: usize) {
        if target_index == 0 || target_index > self.last_published.desktops.len() {
            return;
        }
        if self
            .last_published
            .active_desktop()
            .map(|d| d.index == target_index)
            .unwrap_or(false)
        {
            return;
        }

        match self.mode {
            BackendMode::Astur => unreachable!("native worker"),
            BackendMode::ComFull => {
                if let Some(desktop) = self.last_published.desktops.get(target_index - 1) {
                    let WorkspaceId::Native(id) = &desktop.id else {
                        return;
                    };
                    let guid = bytes_to_guid(id);
                    if let Err(err) = winvd::switch_desktop(guid) {
                        self.handle_com_failure(err);
                    } else {
                        self.refresh_snapshot();
                    }
                }
            }
            BackendMode::RegistryFallback => {
                if self.fallback_keystroke_switch {
                    if let Some(active) = self.last_published.active_desktop() {
                        let delta = target_index as isize - active.index as isize;
                        send_desktop_step_keys(delta);
                        HOOK_FLAGS.with(|cell| {
                            cell.borrow_mut().foreground_reconcile_deadline =
                                Some(Instant::now() + Duration::from_millis(250));
                        });
                    }
                }
            }
            BackendMode::Unavailable => {}
        }
    }

    fn handle_step(&mut self, delta: isize) {
        if let Some(next_idx) = self.last_published.adjacent_desktop_index(delta) {
            self.handle_switch(next_idx);
        }
    }
}

fn is_transient_com_error(err: &winvd::Error) -> bool {
    match err {
        winvd::Error::RpcServerNotAvailable | winvd::Error::ComObjectNotConnected => true,
        winvd::Error::ComError(hr) => {
            // RPC_E_DISCONNECTED (0x80010108) or RPC_S_SERVER_UNAVAILABLE (0x800706BA)
            hr.0 == -2147417848 || hr.0 == -2147023174
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn worker_thread_main(
    notify_hwnd: HWND,
    notify_msg: u32,
    wake_event: HANDLE,
    cmd_rx: mpsc::Receiver<WorkerCommand>,
    shared_snapshot: Arc<Mutex<DesktopSnapshot>>,
    windows_build: String,
    force_fallback: bool,
    fallback_keystroke_switch: bool,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let reg_event = match unsafe { CreateEventW(None, true, false, None) } {
        Ok(ev) => ev,
        Err(_) => {
            unsafe { CoUninitialize() };
            return;
        }
    };

    WINVD_WAKE_EVENT.store(wake_event.0 as usize, Ordering::Release);

    let _win_hooks = WinEventGuard::install();
    let initial = DesktopSnapshot::empty(windows_build.clone());

    let mut state = WorkerState {
        notify_hwnd,
        notify_msg,
        windows_build,
        force_fallback,
        fallback_keystroke_switch,
        mode: if force_fallback {
            BackendMode::RegistryFallback
        } else {
            BackendMode::Unavailable
        },
        last_error: None,
        scanner: OccupancyScanner::new(),
        com_listener: None,
        com_event_rx: None,
        com_reconnect_at: None,
        com_backoff_ms: 250,
        reg_watch: None,
        reg_event,
        shared_snapshot,
        last_published: initial,
    };

    if force_fallback || !state.try_connect_com() {
        state.activate_registry_fallback();
    }
    state.refresh_snapshot();

    let handles = [wake_event, reg_event];
    let mut running = true;

    while running {
        // Compute nearest timer deadline for debounced occupancy, foreground reconciliation, or COM reconnect.
        let now = Instant::now();
        let (occ_deadline, fg_deadline) = HOOK_FLAGS.with(|cell| {
            let f = cell.borrow();
            (f.occupancy_deadline, f.foreground_reconcile_deadline)
        });

        let mut next_deadline: Option<Instant> = state.com_reconnect_at;
        if let Some(d) = occ_deadline {
            next_deadline = Some(next_deadline.map_or(d, |cur| cur.min(d)));
        }
        if state.mode == BackendMode::RegistryFallback {
            if let Some(d) = fg_deadline {
                next_deadline = Some(next_deadline.map_or(d, |cur| cur.min(d)));
            }
        }

        let timeout_ms = match next_deadline {
            Some(deadline) => {
                if deadline <= now {
                    0
                } else {
                    deadline
                        .duration_since(now)
                        .as_millis()
                        .min(u32::MAX as u128) as u32
                }
            }
            None => windows::Win32::System::Threading::INFINITE,
        };

        let wait = unsafe {
            MsgWaitForMultipleObjectsEx(
                Some(&handles),
                timeout_ms,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };

        // Drain any thread messages (WinEventHook callbacks are delivered via the STA message queue).
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let mut need_refresh = false;

        // 1. Drain worker commands.
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WorkerCommand::SwitchToIndex(idx) => state.handle_switch(idx),
                WorkerCommand::StepRelative(delta) => state.handle_step(delta),
                WorkerCommand::Refresh => {
                    state.scanner.reconnect();
                    need_refresh = true;
                }
                WorkerCommand::ReconnectCom => {
                    state.scanner.reconnect();
                    if !state.force_fallback {
                        state.com_backoff_ms = 250;
                        let _ = state.try_connect_com();
                    }
                    need_refresh = true;
                }
                WorkerCommand::UpdateFallbackKeystroke(enabled) => {
                    if state.fallback_keystroke_switch != enabled {
                        state.fallback_keystroke_switch = enabled;
                        need_refresh = true;
                    }
                }
                WorkerCommand::Shutdown => {
                    running = false;
                }
            }
        }

        if !running {
            break;
        }

        // 2. Drain winvd COM events.
        if let Some(rx) = &state.com_event_rx {
            while rx.try_recv().is_ok() {
                need_refresh = true;
            }
        }

        // 3. Handle registry change event (Tier 2).
        if wait.0 == WAIT_OBJECT_0.0 + 1 {
            unsafe {
                let _ = ResetEvent(reg_event);
            }
            if let Some(watch) = &state.reg_watch {
                let _ = watch.arm(reg_event);
            }
            need_refresh = true;
        }

        // 4. Check due deadlines.
        let now2 = Instant::now();
        HOOK_FLAGS.with(|cell| {
            let mut flags = cell.borrow_mut();
            if let Some(d) = flags.occupancy_deadline {
                if now2 >= d {
                    flags.occupancy_deadline = None;
                    need_refresh = true;
                }
            }
            if let Some(d) = flags.foreground_reconcile_deadline {
                if now2 >= d {
                    flags.foreground_reconcile_deadline = None;
                    if state.mode == BackendMode::RegistryFallback {
                        need_refresh = true;
                    }
                }
            }
        });

        if let Some(reconnect_at) = state.com_reconnect_at {
            if now2 >= reconnect_at {
                state.com_reconnect_at = None;
                if state.try_connect_com() {
                    need_refresh = true;
                }
            }
        }

        if need_refresh {
            state.refresh_snapshot();
        }
    }

    WINVD_WAKE_EVENT.store(0, Ordering::Release);
    state.com_listener = None;
    state.reg_watch = None;
    unsafe {
        let _ = CloseHandle(reg_event);
        CoUninitialize();
    }
}

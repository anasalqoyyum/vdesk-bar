use crate::config_watch::ConfigWatcher;
use crate::hotkeys::{DesktopHotkeys, HotkeyAction, HotkeyBindings};
use crate::ipc_pipe::{IpcPipeServer, PendingIpcRequest};
use crate::provider::{Provider, Views};
use crate::renderer::{GraphicsDevice, HostSurface, RenderOutcome};
use crate::sys::{
    copy_text_to_clipboard, is_reduced_motion, open_file_in_shell, read_taskbar_theme,
    read_windows_accent, sync_launch_at_login, windows_version_and_build,
};
use crate::taskbar::{compute_host_placement, discover_taskbars, format_hwnd, TaskbarInfo};
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::size_of;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use vdesk_core::layout::build_animation_targets;
use vdesk_core::{
    compute_layout, px_to_dip, resolve_config_path, resolve_palette, BarAnimation, BarLayout,
    BackendMode, BarStyle, ConfigStore, DoctorReport, IpcRequest, IpcResponse, LayoutOptions, RgbColor,
    TaskbarHostDiagnostics, TaskbarTheme, PIPE_NAME,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetForegroundWindow, GetMessageW, LoadIconW, PeekMessageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, SetWindowPos,
    TrackPopupMenuEx, TranslateMessage, ASFW_ANY, CS_HREDRAW, CS_VREDRAW, HWND_TOP, IDI_APPLICATION,
    MA_NOACTIVATE, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    PA_NOACTIVATE, PBT_APMRESUMEAUTOMATIC, PM_REMOVE, SWP_NOACTIVATE, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DWMCOLORIZATIONCOLORCHANGED, WM_ERASEBKGND, WM_HOTKEY, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NULL, WM_PAINT, WM_POINTERACTIVATE,
    WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_OVERLAPPED, WS_VISIBLE,
};

const MSG_CLASS_NAME: PCWSTR = w!("VdeskBarMessageWindow");
const HOST_CLASS_NAME: PCWSTR = w!("VdeskBarHostWindow");
const SINGLE_INSTANCE_MUTEX: PCWSTR = w!(r"Local\vdesk-bar-single-instance");

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED_AFTERPARENT: u32 = 0x02E3;
const WM_APP_STATE_UPDATED: u32 = WM_APP + 1;
const WM_APP_CONFIG_CHANGED: u32 = WM_APP + 2;
const WM_APP_IPC_REQUEST: u32 = WM_APP + 3;
const WM_APP_TRAY_ICON: u32 = WM_APP + 4;

const CMD_OPEN_CONFIG: u32 = 1001;
const CMD_RELOAD_CONFIG: u32 = 1002;
const CMD_REFRESH_DESKTOPS: u32 = 1003;
const CMD_TOGGLE_LOGIN: u32 = 1004;
const CMD_COPY_DIAGNOSTICS: u32 = 1005;
const CMD_QUIT: u32 = 1006;

const SCROLL_DEBOUNCE_MS: u64 = 160;
const TRAY_ICON_ID: u32 = 1;

#[derive(Debug, Clone)]
pub struct AppOptions {
    pub force_fallback: bool,
    pub app_version: String,
}

struct HostWindow {
    host_hwnd: HWND,
    taskbar: TaskbarInfo,
    surface: Option<HostSurface>,
    layout: BarLayout,
    rect: [i32; 4],
    hovered_index: Option<usize>,
    tracking_leave: bool,
}

struct AppState {
    options: AppOptions,
    windows_version: String,
    windows_build: String,
    message_hwnd: HWND,
    wm_taskbar_created: u32,
    config_store: ConfigStore,
    views: Views,
    theme: TaskbarTheme,
    accent: Option<RgbColor>,
    reduced_motion: bool,
    animation: BarAnimation,
    start_instant: Instant,
    last_scroll_at: Option<Instant>,
    gfx: Option<GraphicsDevice>,
    hosts: HashMap<isize, HostWindow>,
    worker: Provider,
    hotkeys: DesktopHotkeys,
    _config_watcher: Option<ConfigWatcher>,
    ipc_server: Option<IpcPipeServer>,
    ipc_rx: mpsc::Receiver<PendingIpcRequest>,
    tray_icon_active: bool,
}

thread_local! {
    static APP_STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    APP_STATE.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return None;
        };
        borrow.as_mut().map(f)
    })
}

pub fn run_app(options: AppOptions) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // Single-instance mutex so launching twice exits quietly.
    let mutex = unsafe {
        CreateMutexW(None, false, SINGLE_INSTANCE_MUTEX)
            .map_err(|e| format!("CreateMutexW failed: {e}"))?
    };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = CloseHandle(mutex);
        }
        return Ok(());
    }

    let result = run_app_inner(options);

    unsafe {
        let _ = CloseHandle(mutex);
    }
    result
}

fn run_app_inner(options: AppOptions) -> Result<(), String> {
    let hinstance =
        unsafe { GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))? };

    register_window_classes(hinstance.into())?;

    let wm_taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

    let message_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            MSG_CLASS_NAME,
            w!("vdesk-bar"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| format!("CreateWindowExW(message) failed: {e}"))?
    };

    let config_path = resolve_config_path();
    let config_store = ConfigStore::new(config_path.clone());
    let _ = sync_launch_at_login(config_store.config().launch_at_login);

    let (windows_version, windows_build) = windows_version_and_build();
    let worker = Provider::start(
        message_hwnd,
        WM_APP_STATE_UPDATED,
        options.force_fallback,
        config_store.config(),
        &windows_build,
    )?;

    let config_watcher =
        ConfigWatcher::start(config_path, message_hwnd, WM_APP_CONFIG_CHANGED).ok();
    let (ipc_tx, ipc_rx) = mpsc::channel::<PendingIpcRequest>();
    let ipc_server = IpcPipeServer::start(message_hwnd, WM_APP_IPC_REQUEST, ipc_tx).ok();

    let views = worker.views();
    let gfx = GraphicsDevice::new().ok();
    let start_instant = Instant::now();

    let mut state = AppState {
        options,
        windows_version,
        windows_build,
        message_hwnd,
        wm_taskbar_created,
        config_store,
        views,
        theme: read_taskbar_theme(),
        accent: read_windows_accent(),
        reduced_motion: is_reduced_motion(),
        animation: BarAnimation::new(),
        start_instant,
        last_scroll_at: None,
        gfx,
        hosts: HashMap::new(),
        worker,
        hotkeys: DesktopHotkeys::new(message_hwnd),
        _config_watcher: config_watcher,
        ipc_server,
        ipc_rx,
        tray_icon_active: false,
    };

    state.sync_animation_targets();
    state.reconcile_taskbars();
    state.sync_tray_icon();
    state.sync_hotkeys();
    state.render_all_hosts();

    APP_STATE.with(|cell| {
        *cell.borrow_mut() = Some(state);
    });

    // Event loop: blocks in GetMessageW when idle (0% CPU); switches to DwmFlush frames only while animating.
    let mut msg = MSG::default();
    loop {
        let animating = with_app(|app| app.animation.is_animating()).unwrap_or(false);
        if animating {
            let mut quit = false;
            unsafe {
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_QUIT {
                        quit = true;
                        break;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if quit {
                break;
            }
            unsafe {
                let _ = DwmFlush();
            }
            with_app(|app| {
                let now_ms = app.now_ms();
                app.animation.advance(now_ms);
                app.relayout_and_render_all();
            });
        } else {
            let ret = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) };
            if ret.0 <= 0 {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    // Tear down cleanly before returning.
    APP_STATE.with(|cell| {
        if let Some(mut app) = cell.borrow_mut().take() {
            app.remove_tray_icon();
            app.hotkeys.unregister();
            app.destroy_all_hosts();
            let _ = unsafe { DestroyWindow(app.message_hwnd) };
        }
    });

    Ok(())
}

impl AppState {
    fn now_ms(&self) -> u64 {
        self.start_instant.elapsed().as_millis() as u64
    }

    fn sync_animation_targets(&mut self) {
        let cfg = self.config_store.config();
        let targets = if self.views.monitors.is_empty() {
            build_animation_targets(&self.views.cli, cfg)
        } else {
            self.views
                .monitors
                .values()
                .flat_map(|view| build_animation_targets(view, cfg))
                .collect()
        };
        let now_ms = self.now_ms();
        self.animation
            .sync_targets(&targets, now_ms, self.reduced_motion);
    }

    fn destroy_all_hosts(&mut self) {
        let old: Vec<HostWindow> = self.hosts.drain().map(|(_, v)| v).collect();
        for mut host in old {
            host.surface = None;
            unsafe {
                let _ = DestroyWindow(host.host_hwnd);
            }
        }
    }

    fn reconcile_taskbars(&mut self) {
        let discovered = discover_taskbars();
        let cfg = self.config_store.config().clone();

        let mut keep_taskbars = HashMap::<isize, TaskbarInfo>::new();
        for tb in discovered {
            let resolved = cfg.resolve_for_monitor(tb.monitor_index, Some(&tb.device_name));
            if resolved.enabled {
                keep_taskbars.insert(tb.taskbar_hwnd.0 as isize, tb);
            }
        }

        // Destroy hosts whose taskbar vanished or became disabled.
        let to_remove: Vec<isize> = self
            .hosts
            .iter()
            .filter(|(_, h)| !keep_taskbars.contains_key(&(h.taskbar.taskbar_hwnd.0 as isize)))
            .map(|(k, _)| *k)
            .collect();
        for host_key in to_remove {
            if let Some(mut host) = self.hosts.remove(&host_key) {
                host.surface = None;
                unsafe {
                    let _ = DestroyWindow(host.host_hwnd);
                }
            }
        }

        // Update existing hosts and create missing ones.
        let existing_taskbar_map: HashMap<isize, isize> = self
            .hosts
            .iter()
            .map(|(host_key, h)| (h.taskbar.taskbar_hwnd.0 as isize, *host_key))
            .collect();

        for (tb_key, tb) in keep_taskbars {
            if let Some(&host_key) = existing_taskbar_map.get(&tb_key) {
                if let Some(host) = self.hosts.get_mut(&host_key) {
                    host.taskbar = tb;
                }
            } else {
                self.create_host_for_taskbar(tb);
            }
        }

        self.relayout_and_render_all();
    }

    fn create_host_for_taskbar(&mut self, taskbar: TaskbarInfo) {
        let hinstance = match unsafe { GetModuleHandleW(None) } {
            Ok(h) => h,
            Err(_) => return,
        };

        let layout = self.compute_host_layout(&taskbar);
        let (strip_w_px, _) = layout.pixel_size(taskbar.dpi);
        let resolved = self
            .config_store
            .config()
            .resolve_for_monitor(taskbar.monitor_index, Some(&taskbar.device_name));
        let placement = compute_host_placement(&taskbar, resolved, strip_w_px);

        let host_hwnd = match unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
                HOST_CLASS_NAME,
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                placement.x,
                placement.y,
                placement.width,
                placement.height,
                taskbar.taskbar_hwnd,
                None,
                hinstance,
                None,
            )
        } {
            Ok(h) => h,
            Err(_) => return,
        };

        unsafe {
            let _ = SetWindowPos(
                host_hwnd,
                HWND_TOP,
                placement.x,
                placement.y,
                placement.width,
                placement.height,
                SWP_NOACTIVATE,
            );
        }

        let dpi_raw = unsafe { GetDpiForWindow(host_hwnd) };
        let dpi = if dpi_raw == 0 { taskbar.dpi } else { dpi_raw };
        let surface = self.gfx.as_ref().and_then(|g| {
            g.create_surface(
                host_hwnd,
                placement.width as u32,
                placement.height as u32,
                dpi,
            )
            .ok()
        });

        self.hosts.insert(
            host_hwnd.0 as isize,
            HostWindow {
                host_hwnd,
                taskbar,
                surface,
                layout,
                rect: [placement.x, placement.y, placement.width, placement.height],
                hovered_index: None,
                tracking_leave: false,
            },
        );
    }

    fn compute_host_layout(&mut self, taskbar: &TaskbarInfo) -> BarLayout {
        let height_dip = px_to_dip(taskbar.client_height_px as f32, taskbar.dpi);
        let cfg = self.config_store.config();
        let Some(snapshot) = self.views.monitor(taskbar.monitor_handle) else {
            return BarLayout {
                width_dip: 1.0,
                height_dip,
                items: Vec::new(),
            };
        };
        let font_family = cfg.font.family_name().to_owned();

        if cfg.style == BarStyle::Dots {
            let opts = LayoutOptions {
                bar_height_dip: height_dip,
                animation: Some(&self.animation),
                measure_text_dip: None,
            };
            return compute_layout(snapshot, cfg, &opts);
        }

        let gfx_opt = self.gfx.as_mut();
        let gfx_cell = RefCell::new(gfx_opt);
        let measure = |text: &str| -> f32 {
            if let Some(gfx) = gfx_cell.borrow_mut().as_mut() {
                gfx.measure_text_dip(text, &font_family, false)
            } else {
                vdesk_core::layout::estimate_text_width_dip(text)
            }
        };
        let opts = LayoutOptions {
            bar_height_dip: height_dip,
            animation: Some(&self.animation),
            measure_text_dip: Some(&measure),
        };
        compute_layout(snapshot, cfg, &opts)
    }

    fn relayout_and_render_all(&mut self) {
        let host_keys: Vec<isize> = self.hosts.keys().copied().collect();
        let mut device_lost = false;

        for key in host_keys {
            let Some(taskbar) = self.hosts.get(&key).map(|h| h.taskbar.clone()) else {
                continue;
            };
            let layout = self.compute_host_layout(&taskbar);
            let (strip_w_px, _) = layout.pixel_size(taskbar.dpi);
            let resolved = self
                .config_store
                .config()
                .resolve_for_monitor(taskbar.monitor_index, Some(&taskbar.device_name));
            let placement = compute_host_placement(&taskbar, resolved, strip_w_px);
            let new_rect = [placement.x, placement.y, placement.width, placement.height];

            if let Some(host) = self.hosts.get_mut(&key) {
                host.layout = layout;
                if host.rect != new_rect {
                    host.rect = new_rect;
                    unsafe {
                        let _ = SetWindowPos(
                            host.host_hwnd,
                            HWND_TOP,
                            placement.x,
                            placement.y,
                            placement.width,
                            placement.height,
                            SWP_NOACTIVATE,
                        );
                    }
                    if let Some(surface) = host.surface.as_mut() {
                        if let Ok(RenderOutcome::DeviceLost) = surface.resize(
                            placement.width as u32,
                            placement.height as u32,
                            host.taskbar.dpi,
                        ) {
                            device_lost = true;
                        }
                    }
                }
            }
        }

        if device_lost {
            self.recover_graphics_device();
        }
        self.render_all_hosts();
    }

    fn render_all_hosts(&mut self) {
        let cfg = self.config_store.config();
        let style = cfg.style;
        let palette = resolve_palette(self.theme, cfg.active_color, self.accent);
        let font_family = cfg.font.family_name().to_owned();

        let mut device_lost = false;
        if let Some(gfx) = self.gfx.as_mut() {
            for host in self.hosts.values_mut() {
                if host.surface.is_none() {
                    host.surface = gfx
                        .create_surface(
                            host.host_hwnd,
                            host.rect[2].max(1) as u32,
                            host.rect[3].max(1) as u32,
                            host.taskbar.dpi,
                        )
                        .ok();
                }
                if let Some(surface) = host.surface.as_mut() {
                    if let Ok(RenderOutcome::DeviceLost) = surface.render(
                        gfx,
                        &host.layout,
                        style,
                        palette,
                        host.hovered_index,
                        &font_family,
                    ) {
                        device_lost = true;
                        break;
                    }
                }
            }
        }

        if device_lost {
            self.recover_graphics_device();
            self.render_all_hosts();
        } else if !self.animation.is_animating() {
            if let Some(gfx) = self.gfx.as_ref() {
                gfx.trim();
            }
        }
    }

    fn render_single_host(&mut self, host_key: isize) {
        let cfg = self.config_store.config();
        let style = cfg.style;
        let palette = resolve_palette(self.theme, cfg.active_color, self.accent);
        let font_family = cfg.font.family_name().to_owned();

        let mut device_lost = false;
        if let (Some(gfx), Some(host)) = (self.gfx.as_mut(), self.hosts.get_mut(&host_key)) {
            if let Some(surface) = host.surface.as_mut() {
                if let Ok(RenderOutcome::DeviceLost) = surface.render(
                    gfx,
                    &host.layout,
                    style,
                    palette,
                    host.hovered_index,
                    &font_family,
                ) {
                    device_lost = true;
                }
            }
        }
        if device_lost {
            self.recover_graphics_device();
            self.render_all_hosts();
        } else if !self.animation.is_animating() {
            if let Some(gfx) = self.gfx.as_ref() {
                gfx.trim();
            }
        }
    }

    fn recover_graphics_device(&mut self) {
        for host in self.hosts.values_mut() {
            host.surface = None;
        }
        self.gfx = GraphicsDevice::new().ok();
        if let Some(gfx) = self.gfx.as_ref() {
            for host in self.hosts.values_mut() {
                host.surface = gfx
                    .create_surface(
                        host.host_hwnd,
                        host.rect[2].max(1) as u32,
                        host.rect[3].max(1) as u32,
                        host.taskbar.dpi,
                    )
                    .ok();
            }
        }
    }

    fn reload_config(&mut self) {
        let previous = self.config_store.config().clone();
        let _ = self.config_store.reload();
        let cfg = self.config_store.config();
        if cfg.workspace_provider != previous.workspace_provider
            || (matches!(self.worker, Provider::Astur { .. }) && cfg.astur != previous.astur)
        {
            match Provider::start(
                self.message_hwnd,
                WM_APP_STATE_UPDATED,
                self.options.force_fallback,
                cfg,
                &self.windows_build,
            ) {
                Ok(worker) => {
                    self.worker = worker;
                    self.views = self.worker.views();
                }
                Err(error) => {
                    self.config_store.restore_after_error(previous, error);
                    return;
                }
            }
        } else {
            self.worker.update_config(cfg);
        }
        // Retry keys that another program held during the previous attempt.
        self.hotkeys.unregister();
        self.sync_hotkeys();
        let _ = sync_launch_at_login(self.config_store.config().launch_at_login);
        self.sync_tray_icon();
        self.sync_animation_targets();
        self.reconcile_taskbars();
    }

    fn on_state_updated(&mut self) {
        self.worker.sync_native_fallback(
            self.message_hwnd,
            WM_APP_STATE_UPDATED,
            self.options.force_fallback,
            self.config_store.config(),
        );
        self.views = self.worker.views();
        self.sync_hotkeys();
        self.sync_animation_targets();
        self.relayout_and_render_all();
    }

    /// Registers hotkeys only while they can work, so other programs receive the keys otherwise.
    fn sync_hotkeys(&mut self) {
        let management = &self.config_store.config().desktop_management;
        let bindings = (management.enabled
            && self.views.cli.backend_mode == BackendMode::ComFull)
            .then_some(HotkeyBindings {
                switch: management.switch_modifiers,
                move_window: management.move_modifiers,
            });
        self.hotkeys.sync(bindings);
    }

    fn hotkey_status(&self) -> &'static str {
        if !self.config_store.config().desktop_management.enabled {
            "off"
        } else if self.hotkeys.is_active() {
            "active"
        } else {
            "inactive (requires Windows desktops and the COM backend)"
        }
    }

    fn on_hotkey(&mut self, id: usize) {
        let Some(action) = HotkeyAction::from_id(id) else {
            return;
        };
        unsafe {
            // Lets Explorer activate a window on the target desktop instead of flashing it.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            self.worker.manage(action, GetForegroundWindow());
        }
    }

    fn on_taskbar_created(&mut self) {
        self.destroy_all_hosts();
        self.tray_icon_active = false;
        self.reconcile_taskbars();
        self.sync_tray_icon();
        self.worker.refresh(true);
    }

    fn on_theme_changed(&mut self) {
        self.theme = read_taskbar_theme();
        self.accent = read_windows_accent();
        self.reduced_motion = is_reduced_motion();
        self.render_all_hosts();
    }

    fn build_doctor_report(&self) -> DoctorReport {
        let shows_astur = self.views.cli.backend_mode == BackendMode::Astur;
        let mut taskbars: Vec<TaskbarHostDiagnostics> = self
            .hosts
            .values()
            .map(|h| TaskbarHostDiagnostics {
                hwnd: format_hwnd(h.host_hwnd),
                taskbar_hwnd: format_hwnd(h.taskbar.taskbar_hwnd),
                monitor_index: h.taskbar.monitor_index,
                device_name: h.taskbar.device_name.clone(),
                dpi: h.taskbar.dpi,
                rect: h.rect,
                is_primary: h.taskbar.is_primary,
                astur_workspaces: shows_astur.then(|| {
                    self.views
                        .monitors
                        .get(&h.taskbar.monitor_handle)
                        .map(|view| view.desktops.iter().map(|d| d.index).collect())
                        .unwrap_or_default()
                }),
            })
            .collect();
        taskbars.sort_by_key(|t| t.monitor_index);

        DoctorReport {
            app_version: self.options.app_version.clone(),
            windows_version: self.windows_version.clone(),
            windows_build: self.windows_build.clone(),
            backend_mode: self.views.cli.backend_mode,
            can_switch: self.views.cli.can_switch,
            force_fallback: self.options.force_fallback,
            desktop_count: self.views.cli.desktops.len(),
            active_desktop_index: self.views.cli.active_desktop().map(|d| d.index),
            last_com_error: if shows_astur {
                None
            } else {
                self.views.cli.last_error.clone()
            },
            astur_error: self.worker.astur_error(),
            desktop_hotkeys: self.hotkey_status().to_owned(),
            hotkey_errors: self.hotkeys.errors().to_vec(),
            config_path: self.config_store.path().display().to_string(),
            config_exists: self.config_store.exists(),
            config_error: self.config_store.last_error().map(str::to_owned),
            config_warnings: self.config_store.warnings().to_vec(),
            pipe_name: PIPE_NAME.to_owned(),
            pipe_running: self.ipc_server.is_some(),
            taskbars,
        }
    }

    fn drain_ipc_requests(&mut self) {
        let mut pending = Vec::new();
        while let Ok(req) = self.ipc_rx.try_recv() {
            pending.push(req);
        }

        for item in pending {
            let response = match item.request {
                IpcRequest::Status => IpcResponse::Status {
                    snapshot: self.views.cli.clone(),
                },
                IpcRequest::Switch { index } => {
                    let view = &self.views.cli;
                    match view.desktops.iter().find(|d| d.index == index) {
                        _ if !view.can_switch && view.backend_mode == BackendMode::Astur =>
                            IpcResponse::Error { message: view.status_summary() },
                        None => IpcResponse::Error {
                            message: format!("desktop index {index} out of range (1..={})",view.desktops.len()),
                        },
                        Some(_) if !view.can_switch => IpcResponse::Error {
                            message: "desktop switching is disabled in current fallback mode (set fallbackKeystrokeSwitch: true to enable)".to_owned(),
                        },
                        Some(desktop) => {
                            self.worker.switch(desktop);
                            IpcResponse::Ok { message: Some(format!("switching to desktop {index}")) }
                        }
                    }
                }
                IpcRequest::Refresh => {
                    self.reconcile_taskbars();
                    self.worker.refresh(false);
                    IpcResponse::Ok {
                        message: Some("refreshed".to_owned()),
                    }
                }
                IpcRequest::ReloadConfig => {
                    self.reload_config();
                    if let Some(err) = self.config_store.last_error() {
                        IpcResponse::Error {
                            message: format!("config parse failed (kept previous): {err}"),
                        }
                    } else {
                        IpcResponse::Ok {
                            message: Some("config reloaded".to_owned()),
                        }
                    }
                }
                IpcRequest::Doctor => IpcResponse::Doctor {
                    report: Box::new(self.build_doctor_report()),
                },
            };
            let _ = item.reply_tx.send(response);
        }
    }

    fn context_menu_snapshot(&self) -> (HWND, String, bool) {
        let status_line = match self.config_store.last_error() {
            Some(_) => format!("{} - Config Error", self.views.cli.status_summary()),
            None => self.views.cli.status_summary(),
        };
        (
            self.message_hwnd,
            status_line,
            self.config_store.config().launch_at_login,
        )
    }

    fn execute_menu_command(&mut self, selected: u32) -> Option<std::path::PathBuf> {
        match selected {
            CMD_OPEN_CONFIG => {
                let _ = self.config_store.ensure_default_file();
                return Some(self.config_store.path().to_path_buf());
            }
            CMD_RELOAD_CONFIG => self.reload_config(),
            CMD_REFRESH_DESKTOPS => {
                self.reconcile_taskbars();
                self.worker.refresh(false);
            }
            CMD_TOGGLE_LOGIN => {
                let next = !self.config_store.config().launch_at_login;
                if sync_launch_at_login(next).is_ok() {
                    let _ = self.config_store.set_launch_at_login(next);
                }
            }
            CMD_COPY_DIAGNOSTICS => {
                let report = self.build_doctor_report().format_human();
                let _ = copy_text_to_clipboard(self.message_hwnd, &report);
            }
            CMD_QUIT => unsafe {
                PostQuitMessage(0);
            },
            _ => {}
        }
        None
    }

    fn sync_tray_icon(&mut self) {
        let want = self.config_store.config().show_tray_icon;
        if want && !self.tray_icon_active {
            self.add_tray_icon();
        } else if !want && self.tray_icon_active {
            self.remove_tray_icon();
        }
    }

    fn add_tray_icon(&mut self) {
        unsafe {
            let mut nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.message_hwnd,
                uID: TRAY_ICON_ID,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_APP_TRAY_ICON,
                hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
                ..Default::default()
            };
            let tip: Vec<u16> = "vdesk-bar".encode_utf16().collect();
            let n = tip.len().min(nid.szTip.len() - 1);
            nid.szTip[..n].copy_from_slice(&tip[..n]);
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                self.tray_icon_active = true;
            }
        }
    }

    fn remove_tray_icon(&mut self) {
        if !self.tray_icon_active {
            return;
        }
        unsafe {
            let nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.message_hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        self.tray_icon_active = false;
    }
}

fn show_context_menu_modal() {
    // Release APP_STATE before TrackPopupMenuEx because the modal menu loop dispatches
    // window messages back into message_wnd_proc and host_wnd_proc.
    let Some((message_hwnd, status_line, launch_at_login)) =
        with_app(|app| app.context_menu_snapshot())
    else {
        return;
    };

    let status_wide = crate::sys::to_wide_null(&status_line);
    let launch_checked = if launch_at_login {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };

    let selected = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(status_wide.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_CONFIG as usize, w!("Open Config"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_RELOAD_CONFIG as usize,
            w!("Reload Config"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_REFRESH_DESKTOPS as usize,
            w!("Refresh Desktops"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING | launch_checked,
            CMD_TOGGLE_LOGIN as usize,
            w!("Launch at Login"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_COPY_DIAGNOSTICS as usize,
            w!("Copy Diagnostics"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, w!("Quit"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(message_hwnd);
        let cmd = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_BOTTOMALIGN).0,
            pt.x,
            pt.y,
            message_hwnd,
            None,
        );
        let _ = PostMessageW(message_hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    };

    let open_path = with_app(|app| app.execute_menu_command(selected)).flatten();
    if let Some(path) = open_path {
        let _ = open_file_in_shell(&path);
    }
}

fn register_window_classes(hinstance: windows::Win32::Foundation::HINSTANCE) -> Result<(), String> {
    unsafe {
        let msg_cls = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(message_wnd_proc),
            hInstance: hinstance,
            lpszClassName: MSG_CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassExW(&msg_cls) == 0 {
            return Err("RegisterClassExW(message) failed".to_owned());
        }

        let host_cls = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(host_wnd_proc),
            hInstance: hinstance,
            lpszClassName: HOST_CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassExW(&host_cls) == 0 {
            return Err("RegisterClassExW(host) failed".to_owned());
        }
    }
    Ok(())
}

unsafe extern "system" fn message_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_APP_TRAY_ICON {
        let mouse_msg = (lparam.0 & 0xFFFF) as u32;
        if mouse_msg == WM_RBUTTONUP || mouse_msg == WM_LBUTTONUP {
            show_context_menu_modal();
        }
        return LRESULT(0);
    }

    let handled = with_app(|app| {
        if msg == app.wm_taskbar_created && app.wm_taskbar_created != 0 {
            app.on_taskbar_created();
            return true;
        }
        match msg {
            WM_APP_STATE_UPDATED => {
                app.on_state_updated();
                true
            }
            WM_APP_CONFIG_CHANGED => {
                app.reload_config();
                true
            }
            WM_APP_IPC_REQUEST => {
                app.drain_ipc_requests();
                true
            }
            WM_HOTKEY => {
                app.on_hotkey(wparam.0);
                true
            }
            WM_DISPLAYCHANGE => {
                app.reconcile_taskbars();
                true
            }
            WM_POWERBROADCAST => {
                if wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC {
                    app.reconcile_taskbars();
                    app.worker.refresh(false);
                }
                true
            }
            WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
                app.on_theme_changed();
                true
            }
            _ => false,
        }
    })
    .unwrap_or(false);

    if handled {
        LRESULT(0)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_POINTERACTIVATE => return LRESULT(PA_NOACTIVATE as isize),
        WM_CONTEXTMENU => return LRESULT(0),
        _ => {}
    }

    let host_key = hwnd.0 as isize;
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            with_app(|app| app.render_single_host(host_key));
            let _ = ValidateRect(hwnd, None);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_app(|app| {
                let mut changed = false;
                if let Some(host) = app.hosts.get_mut(&host_key) {
                    if !host.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if TrackMouseEvent(&mut tme).is_ok() {
                            host.tracking_leave = true;
                        }
                    }
                    let next_hover = host.layout.hit_test_px(x, y, host.taskbar.dpi);
                    if host.hovered_index != next_hover {
                        host.hovered_index = next_hover;
                        changed = true;
                    }
                }
                if changed {
                    app.render_single_host(host_key);
                }
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            with_app(|app| {
                let mut changed = false;
                if let Some(host) = app.hosts.get_mut(&host_key) {
                    host.tracking_leave = false;
                    if host.hovered_index.take().is_some() {
                        changed = true;
                    }
                }
                if changed {
                    app.render_single_host(host_key);
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_app(|app| {
                let Some(host) = app.hosts.get(&host_key) else {
                    return;
                };
                let Some(view) = app.views.monitor(host.taskbar.monitor_handle) else {
                    return;
                };
                if let Some(index) = host.layout.hit_test_px(x, y, host.taskbar.dpi) {
                    if let Some(target) = view
                        .desktops
                        .iter()
                        .find(|d| d.index == index && !d.is_active)
                    {
                        app.worker.switch(target);
                    }
                }
            });
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            show_context_menu_modal();
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            with_app(|app| {
                if !app.config_store.config().scroll_to_switch || delta == 0 {
                    return;
                }
                let now = Instant::now();
                if let Some(prev) = app.last_scroll_at {
                    if now.duration_since(prev) < Duration::from_millis(SCROLL_DEBOUNCE_MS) {
                        return;
                    }
                }
                app.last_scroll_at = Some(now);
                let step = if delta > 0 { -1 } else { 1 };
                if let Some(view) = app
                    .hosts
                    .get(&host_key)
                    .and_then(|host| app.views.monitor(host.taskbar.monitor_handle))
                {
                    app.worker.step(view, step);
                }
            });
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            with_app(|app| {
                if let Some(host) = app.hosts.get_mut(&host_key) {
                    if new_dpi >= 96 {
                        host.taskbar.dpi = new_dpi;
                    }
                }
                app.reconcile_taskbars();
            });
            return LRESULT(0);
        }
        WM_DPICHANGED_AFTERPARENT => {
            let new_dpi = GetDpiForWindow(hwnd);
            with_app(|app| {
                if let Some(host) = app.hosts.get_mut(&host_key) {
                    if new_dpi >= 96 {
                        host.taskbar.dpi = new_dpi;
                    }
                }
                app.reconcile_taskbars();
            });
            return LRESULT(0);
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

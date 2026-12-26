# vdesk-bar v1 specification

## Overview

`vdesk-bar` is a native Windows 11 taskbar virtual desktop indicator and mouse switcher modeled on [yabai-bar](https://github.com/anasalqoyyum/yabai-bar). It embeds a lightweight transparent strip directly inside the Windows taskbar, renders active and inactive desktops as minimal pills and dots (or numbers and names), and switches desktops on click without stealing focus.

The project targets Windows 11 (24H2 build 26100.2605 and newer for full COM support, with automatic registry fallback for other builds) and will live in `G:\repo\vdesk-bar`.

### Goals

- Ship a single standalone non-elevated Windows executable in Rust with no Windows App Runtime, no WebView2, and no `explorer.exe` DLL injection.
- Match the minimal pill-and-dot visual motif on dark and light Windows 11 taskbars with per-pixel transparency and smooth active-state transitions.
- Stay event-driven while healthy and degrade cleanly when a Windows feature update changes internal virtual desktop COM interfaces.
- Configure everything through one hot-reloaded JSON file at `%USERPROFILE%\.config\vdesk-bar\config.json` with no Settings GUI.
- Recover from `explorer.exe` restarts, display changes, DPI changes, and sleep/wake without restarting the app.

### Non-goals for v1

- Settings GUI window.
- Window tiling or window snapping.
- Renaming or reordering virtual desktops.
- Creating or deleting virtual desktops, or global hotkeys, outside the opt-in [`desktopManagement`](configuration.md#desktop-management) setting.
- Windhawk integration or `explorer.exe` XAML injection.
- Windows 10 support.

## Product principles

1. **Stay inside the native taskbar.** Use a direct child `HWND` per taskbar so Z-order, auto-hide, and fullscreen hiding follow the taskbar automatically.
2. **Never run elevated.** Running as Administrator breaks COM communication with user-level `explorer.exe` under UIPI.
3. **Never block the taskbar UI thread.** All virtual desktop COM calls, registry reads, window enumeration, and file watching run on background threads.
4. **Never steal focus.** Clicking or scrolling the bar switches desktops without activating the bar or taking focus away from the current window.
5. **Degrade instead of failing.** If undocumented COM interfaces fail after an OS update, fall back to registry tracking and surface the exact Windows build in diagnostics.

## Visual design and interaction

### Styles

- **`dots` (default).** Active desktop draws as a horizontal rounded pill (`18 x 8` dip, corner radius `4` dip). Each inactive desktop draws as a circle (`8 x 8` dip, corner radius `4` dip).
- **`numbers`.** Renders 1-based indices (`1`, `2`, `3`) using Segoe UI Variable Text at `12` dip. Active index sits inside a rounded pill (`6` dip radius). When `showOccupiedIndicators` is true, inactive occupied desktops show a `3` dip circular dot below the number.
- **`names`.** Renders each desktop's custom Windows name (falling back to its 1-based index when unnamed), capped at `96` dip with tail ellipsis.

### Occupancy and empty desktops

- Empty desktops stay visible by default (`showEmptyDesktops: true`).
- In `dots` mode with `showOccupiedIndicators: true`, inactive occupied desktops render at higher opacity (`0.82`) and inactive empty desktops render dimmed (`0.34`). The active pill always renders at full opacity (`1.0`).
- A desktop counts as occupied when at least one visible, non-tool, non-pinned top-level application window belongs to it (accounting for `DWM_CLOAKED_SHELL` on inactive desktops).

### Colors and system theme

- Reads `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize\SystemUsesLightTheme` (`0` for dark taskbar, `1` for light taskbar).
- Dark taskbar defaults: `#D8D8D8` for the active pill and inactive dots (with opacity cues above), hover wash `rgba(255, 255, 255, 0.08)`.
- Light taskbar defaults: `#1F1F1F` for the active pill and inactive dots, hover wash `rgba(0, 0, 0, 0.07)`.
- Optional `activeColor: "accent"` reads the Windows accent color via `DwmGetColorizationColor` or `UISettings`.
- Repaints immediately on `WM_SETTINGCHANGE` (`ImmersiveColorSet`) and `WM_DWMCOLORIZATIONCOLORCHANGED`.
- No shadows, custom gradients, or theme files.

### Motion and hit targets

- Each desktop item has a minimum hit target of `22` dip wide by the full taskbar height (minus `4` dip vertical inset), centered on the visual dot or pill.
- Switching desktops animates pill width and opacity over `180` ms with cubic ease-out, driven by `DwmFlush` only while a transition is active. Zero frames render while idle.
- Respects Windows reduced-motion preference (`SPI_GETCLIENTAREAANIMATION`); when disabled, state changes snap in one frame.

### Mouse interaction and context menu

- **Left-click on a desktop item.** Switches directly to that desktop. Clicking the active desktop is a silent no-op.
- **Mouse wheel over the strip (when `scrollToSwitch: true`).** Steps to the previous or next desktop, debounced at `160` ms so precision touchpads and free-spin scroll wheels do not skip multiple desktops.
- **Right-click anywhere on the strip.** Opens a native Win32 popup menu (`TrackPopupMenuEx`) with these items:
  1. Disabled status line showing active desktop count and backend tier, for example `Desktop 1 of 4 (COM)` or `Desktop 1 of 4 (Fallback)`.
  2. Separator.
  3. `Open Config` (creates a default `config.json` if absent, then opens it via `ShellExecuteW`).
  4. `Reload Config`.
  5. `Refresh Desktops`.
  6. `Launch at Login` (checkmark toggle writing or removing `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run\vdesk-bar`).
  7. `Copy Diagnostics` (copies the `doctor` text report to the clipboard).
  8. Separator.
  9. `Quit`.
- No system tray icon is created by default. Setting `showTrayIcon: true` adds a `Shell_NotifyIconW` icon that opens the same context menu.

## Taskbar embedding and lifecycle

### Child host window (adapted from `komorebi-switcher`)

For each taskbar window discovered by enumerating top-level windows matching `Shell_TrayWnd` (primary monitor) and `Shell_SecondaryTrayWnd` (secondary monitors):

1. Create a host window with `CreateWindowExW`:
   - Class style: `CS_HREDRAW | CS_VREDRAW`
   - Style: `WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS`
   - Extended style: `WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP`
   - Parent: `Some(taskbar_hwnd)`
2. Raise it within the taskbar's child list using `SetWindowPos(host, Some(HWND_TOP), x, y, width, height, SWP_NOACTIVATE)`.
3. Handle host messages in `WndProc`:
   - `WM_MOUSEACTIVATE` returns `MA_NOACTIVATE`.
   - `WM_POINTERACTIVATE` returns `PA_NOACTIVATE`.
   - `WM_CONTEXTMENU` returns `0` to prevent Explorer from opening the taskbar menu over our right-click menu.
   - `WM_LBUTTONUP`, `WM_RBUTTONUP`, `WM_MOUSEMOVE`, `WM_MOUSELEAVE`, and `WM_MOUSEWHEEL` drive hit-testing, hover highlights, desktop switching, and the popup menu.
   - `WM_DPICHANGED` rescales DIP measurements and resizes the swap chain.

Because the host is a child of the taskbar, Windows automatically keeps it in the taskbar's Z-order band, hides it during taskbar auto-hide, and keeps it behind fullscreen apps.

### Placement and sizing

- **Height.** Always matches the taskbar client rect height (`GetClientRect(taskbar_hwnd)`).
- **Width.** Computed from the desktop count, active pill width, spacing (`compact: 6` dip, `regular: 10` dip, `relaxed: 14` dip), and `8` dip outer horizontal padding, then scaled by `GetDpiForWindow(host) / 96.0`.
- **Anchors.**
  - `taskbar-left` (default): places the strip at `x = offsetX` (default `12` dip) inside `Shell_TrayWnd` and `Shell_SecondaryTrayWnd`. Fits Windows 11's default centered taskbar icons without overlap.
  - `taskbar-right`: measures `TrayNotifyWnd` on the primary taskbar (or the right edge of `Shell_SecondaryTrayWnd`) and places the strip immediately to its left, offset by `offsetX`.
- Per-monitor entries in `config.json` can override `anchor`, `offsetX`, `offsetY`, or disable the strip on a specific monitor (`enabled: false`).

### Recovery from shell and display events

A hidden top-level message window (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, `WS_OVERLAPPED`) listens for system lifecycle broadcasts:

- `TaskbarCreated` (registered via `RegisterWindowMessageW("TaskbarCreated")`): destroys stale host windows, re-enumerates taskbars, recreates host windows, and signals the virtual desktop worker to reconnect COM.
- `WM_DISPLAYCHANGE`: reconciles the monitor and taskbar list, creating hosts for newly attached monitors and destroying hosts for disconnected ones.
- `WM_POWERBROADCAST` (`PBT_APMRESUMEAUTOMATIC`): reconciles taskbar geometry and forces a fresh desktop state read after sleep.

## Virtual desktop backend

All virtual desktop logic runs on a dedicated STA background thread (`CoInitializeEx(COINIT_APARTMENTTHREADED)`). The worker never blocks the UI thread. When state changes, it writes a new `DesktopSnapshot` into a shared slot and wakes the UI thread with `PostMessageW(message_hwnd, WM_APP_STATE_UPDATED, ...)`.

### Snapshot model

```rust
pub enum BackendMode {
    ComFull,
    RegistryFallback,
    Unavailable,
}

pub struct DesktopInfo {
    pub id: [u8; 16],
    pub index: usize, // 1-based
    pub name: Option<String>,
    pub is_active: bool,
    pub is_occupied: bool,
}

pub struct DesktopSnapshot {
    pub backend_mode: BackendMode,
    pub windows_build: String,
    pub can_switch: bool,
    pub desktops: Vec<DesktopInfo>,
    pub last_error: Option<String>,
}
```

### Tier 1: Full COM mode (`winvd`)

- Uses `winvd` (wrapping `IVirtualDesktopManagerInternal` and `IVirtualDesktopNotificationService`) for Windows 11 24H2 build `26100.2605+` and 25H2.
- Registers a notification listener for desktop switches, creation, deletion, renaming, and reordering. Zero polling for desktop changes while connected.
- Executes click and scroll switches by sending a switch command over the worker's command channel to `winvd::switch_desktop`.
- If a COM call fails with `RPC_E_DISCONNECTED` or `RPC_S_SERVER_UNAVAILABLE` (for example while `explorer.exe` restarts), the worker enters a short exponential backoff and re-initializes Tier 1 once `TaskbarCreated` fires.

### Tier 2: Registry fallback mode

Activates automatically if Tier 1 fails initialization (such as `E_NOINTERFACE` after an unsupported Windows update) or when launched with `--force-fallback`.

- Watches `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops` via `RegNotifyChangeKeyValue` (`REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME`, subtree enabled), plus a 1000 ms reconciliation pass on foreground changes to catch Explorer registry flush delays.
- Reads `VirtualDesktopIDs` (contiguous 16-byte GUIDs in display order), `CurrentVirtualDesktop` (16-byte binary or string GUID), and `Desktops\{GUID}\Name`.
- Leaves desktop clicks inert by default (`can_switch: false`). If the user opts into `fallbackKeystrokeSwitch: true`, clicks synthesize `Win+Ctrl+Left` or `Win+Ctrl+Right` via `SendInput` for the required number of steps.

### Window occupancy detection

Shared across both Tier 1 and Tier 2:

- Uses the public, documented `IVirtualDesktopManager::GetWindowDesktopId` COM interface (`CLSID_VirtualDesktopManager`).
- Listens to `SetWinEventHook` for `EVENT_OBJECT_SHOW`, `EVENT_OBJECT_HIDE`, `EVENT_OBJECT_DESTROY`, and `EVENT_SYSTEM_FOREGROUND`, debounced by `150` ms.
- Enumerates top-level windows (`EnumWindows`), filtering to visible windows (`IsWindowVisible`) without `WS_EX_TOOLWINDOW` and without an owner window (unless `WS_EX_APPWINDOW` is set), and excluding windows pinned to all desktops.
- Handles DWM cloaking per desktop: Windows cloaks windows on inactive desktops with `DWM_CLOAKED_SHELL`, so windows mapped to an inactive desktop allow `DWM_CLOAKED_SHELL` and reject `DWM_CLOAKED_APP` or `DWM_CLOAKED_INHERITED`, while windows mapped to the active desktop require `DWMWA_CLOAKED == 0` to filter out suspended UWP frames.
- Marks a desktop occupied if any qualifying window maps to its GUID.

## Rendering pipeline

- One process-wide `ID3D11Device` (with `D3D11_CREATE_DEVICE_BGRA_SUPPORT`), `ID2D1Device`, and `IDCompositionDevice`.
- Per host `HWND`: one `IDXGISwapChain1` created via `CreateSwapChainForComposition` (`DXGI_FORMAT_B8G8R8A8_UNORM`, `DXGI_ALPHA_MODE_PREMULTIPLIED`, `BufferCount = 2`), bound to an `IDCompositionTarget` and `IDCompositionVisual`.
- Direct2D draws crisp anti-aliased rounded rectangles (`FillRoundedRectangle`) and DirectWrite text (`numbers` and `names` modes) directly onto the swap chain's back buffer bitmap.
- Handles `DXGI_ERROR_DEVICE_REMOVED` and `DXGI_ERROR_DEVICE_RESET` by rebuilding the D3D11, Direct2D, and DirectComposition devices and repainting all hosts.

## Configuration

### File location and reload behavior

- Default path: `%USERPROFILE%\.config\vdesk-bar\config.json` (resolving to `C:\Users\doubl\.config\vdesk-bar\config.json` on your machine).
- Optional override: `VDESK_BAR_CONFIG` environment variable.
- Missing file runs cleanly with defaults without creating files until the user clicks `Open Config` or runs `vdesk-barctl init-config`.
- Missing keys fall back to defaults. Unknown keys are ignored with a warning in `doctor`.
- Invalid JSON keeps the last valid configuration active and reports the parse error in `vdesk-barctl doctor` and the context menu status line.
- Watches `%USERPROFILE%\.config\vdesk-bar` via `ReadDirectoryChangesW`, debounced by `150` ms so editors that perform atomic temp-file renames reload reliably.

### Schema and defaults

```json
{
  "style": "dots",
  "activeColor": "neutral",
  "anchor": "taskbar-left",
  "offsetX": 12,
  "offsetY": 0,
  "spacing": "regular",
  "showEmptyDesktops": true,
  "showOccupiedIndicators": true,
  "scrollToSwitch": true,
  "launchAtLogin": false,
  "showTrayIcon": false,
  "fallbackKeystrokeSwitch": false,
  "font": "system",
  "monitors": {}
}
```

Field definitions:

- `style`: `"dots"` | `"numbers"` | `"names"`.
- `activeColor`: `"neutral"` | `"accent"` | hex string such as `"#E6E6E6"`.
- `anchor`: `"taskbar-left"` | `"taskbar-right"`.
- `offsetX`, `offsetY`: integer dip offsets from the chosen anchor.
- `spacing`: `"compact"` (`6` dip) | `"regular"` (`10` dip) | `"relaxed"` (`14` dip).
- `showEmptyDesktops`: boolean. When `false`, hides empty inactive desktops while keeping the active desktop visible.
- `showOccupiedIndicators`: boolean.
- `scrollToSwitch`: boolean.
- `launchAtLogin`: boolean. Reconciles `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run\vdesk-bar` at startup and on reload.
- `showTrayIcon`: boolean.
- `fallbackKeystrokeSwitch`: boolean. Only active in Tier 2 fallback mode.
- `font`: `"system"` | `"mono"` | custom font family name (used in `numbers` and `names` modes).
- `monitors`: map keyed by monitor index (`"0"`, `"1"`) or device name (`"\\\\.\\DISPLAY1"`), supporting per-monitor `enabled`, `anchor`, `offsetX`, and `offsetY`.

## CLI helper and IPC

`vdesk-barctl` talks to the running `vdesk-bar` instance over a user-scoped Windows named pipe (`\\.\pipe\vdesk-bar`, DACL restricted to the current user SID) using newline-delimited JSON messages.

Commands:

- `vdesk-barctl status` and `vdesk-barctl status --json`: prints current desktop list, active index, occupied flags, and backend tier.
- `vdesk-barctl switch <index>`: switches to the 1-based desktop index through the running instance.
- `vdesk-barctl refresh`: forces a taskbar and virtual desktop reconciliation.
- `vdesk-barctl reload-config`: reloads `config.json` immediately.
- `vdesk-barctl init-config`: creates `%USERPROFILE%\.config\vdesk-bar\config.json` with defaults if it does not exist.
- `vdesk-barctl doctor`: prints Windows version and build number, active backend tier, last COM error if any, config path and parse status, discovered taskbars (`HWND`, monitor, DPI, host rect), and named pipe status.

## Workspace layout

Repository path on the Windows machine: `G:\repo\vdesk-bar`.

```text
vdesk-bar/
├── Cargo.toml
├── README.md
├── LICENSE
├── crates/
│   ├── vdesk-core/          # Platform-agnostic models, config, layout math, IPC types, tests
│   ├── vdesk-win/           # Win32 taskbar host, Direct2D/DirectComposition, winvd + registry worker
│   ├── vdesk-bar/           # GUI binary (#![windows_subsystem = "windows"]), singleton mutex, pipe server
│   └── vdesk-barctl/        # CLI client for status, switch, refresh, reload-config, doctor
└── .github/
    └── workflows/
        └── ci.yml           # Unit tests on Linux/Windows + Windows MSVC build
```

Keeping `vdesk-core` platform-agnostic allows running layout, hit-testing, config parsing, state diffing, and IPC tests anywhere while isolating Win32 and COM code in `vdesk-win`.

## Verification and acceptance criteria

### Automated tests (`vdesk-core`)

- Default config loading, partial override merging, unknown-key tolerance, per-monitor overrides, and invalid JSON fallback.
- `dots`, `numbers`, and `names` geometry calculation, truncation, and hit-test mapping across DPI scales (`100%`, `125%`, `150%`, `200%`).
- Desktop state diffing, empty-desktop filtering, and animation target interpolation.
- Named pipe request/response JSON serialization and error cases.

### Windows 11 verification checklist

1. Launch `vdesk-bar.exe` non-elevated; confirm a single pill and dots appear on the primary and secondary taskbars with clean alpha blending.
2. Switch Windows between dark and light taskbar themes; confirm colors update immediately without restarting.
3. Click each dot while focused inside Terminal or Notepad; confirm the desktop switches and the previously focused app on the destination desktop keeps focus.
4. Switch desktops via `Win+Ctrl+Left`, `Win+Ctrl+Right`, and Task View; confirm the pill animates smoothly within one frame.
5. Create (`Win+Ctrl+D`) and close (`Win+Ctrl+F4`) desktops; confirm the strip resizes without clipping.
6. Edit `C:\Users\doubl\.config\vdesk-bar\config.json` (for example switch `style` from `"dots"` to `"numbers"` and back); confirm hot reload within 200 ms.
7. Restart `explorer.exe` in Task Manager; confirm `vdesk-bar` automatically re-attaches to the recreated taskbar.
8. Open a fullscreen video or game; confirm the strip hides with the taskbar.
9. Run `vdesk-bar.exe --force-fallback` and verify Tier 2 registry tracking and `vdesk-barctl doctor` output.
10. Measure idle footprint in Task Manager: under 10 MB working set and near-zero CPU when no desktop transition is running.

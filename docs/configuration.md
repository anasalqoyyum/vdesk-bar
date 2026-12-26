# Configuration reference

`vdesk-bar` reads one JSON file and has no Settings GUI.

## File location

- Default path: `%USERPROFILE%\.config\vdesk-bar\config.json`
- Environment override: `VDESK_BAR_CONFIG`

If the file does not exist, `vdesk-bar` runs with defaults and does not create any files until you run `vdesk-barctl init-config` or click **Open Config** in the taskbar right-click menu.

## Reload and error behavior

- `vdesk-bar` watches the config directory with `ReadDirectoryChangesW` (150 ms debounce), so edits and atomic saves apply automatically.
- Run `vdesk-barctl reload-config` or click **Reload Config** to force an immediate reload.
- Missing keys use their default values.
- Unknown keys are ignored and listed as warnings in `vdesk-barctl doctor`.
- Invalid JSON or invalid field values keep the last valid configuration active and report the parse error in `vdesk-barctl doctor` and the right-click menu status line.

## Top-level options

| Key | Type | Default | Accepted values | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `workspaceProvider` | string | `"native"` | `"native"`, `"astur"` | Select Windows virtual desktops or Astur workspaces. `"astur"` uses Windows desktops while Astur is unavailable. |
| `astur` | object | `{"endpoint":"ws://127.0.0.1:6123"}` | A loopback IP address and port using `ws://` | The port must match Astur's `yasb_port`. |
| `desktopManagement` | object | Disabled | See [Desktop management](#desktop-management) | Hotkeys that switch, create, and remove Windows virtual desktops. |
| `style` | string | `"dots"` | `"dots"`, `"numbers"`, `"names"` | Visual indicator style on the taskbar. |
| `activeColor` | string | `"neutral"` | `"neutral"`, `"accent"`, `"#RRGGBB"`, `"#RGB"` | Color of the active pill. `"neutral"` tracks dark (`#D8D8D8`) and light (`#1F1F1F`) taskbar themes. `"accent"` reads the Windows accent color. |
| `anchor` | string | `"taskbar-left"` | `"taskbar-left"`, `"taskbar-right"` | `"taskbar-left"` offsets from the left edge of the taskbar. `"taskbar-right"` aligns immediately left of `TrayNotifyWnd` on the primary taskbar or the right edge on secondary taskbars. |
| `offsetX` | integer | `12` | Any integer (dip) | Horizontal offset in DIPs from the chosen `anchor`. |
| `offsetY` | integer | `0` | Any integer (dip) | Vertical offset in DIPs inside the taskbar. |
| `spacing` | string | `"regular"` | `"compact"`, `"regular"`, `"relaxed"` | Horizontal gap between desktop items: `6` dip (`compact`), `10` dip (`regular`), or `14` dip (`relaxed`). |
| `showEmptyDesktops` | boolean | `true` | `true`, `false` | When `false`, hides inactive desktops with no qualifying open windows. The active desktop always remains visible. |
| `showOccupiedIndicators` | boolean | `true` | `true`, `false` | In `dots` mode, renders occupied inactive dots at `0.82` opacity and empty dots at `0.34`. In `numbers` and `names` modes, draws a `3` dip dot beneath inactive occupied items. |
| `scrollToSwitch` | boolean | `true` | `true`, `false` | Enables mouse-wheel switching over the strip (160 ms debounce). |
| `launchAtLogin` | boolean | `false` | `true`, `false` | Reconciles `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run\vdesk-bar` to the running `vdesk-bar.exe` path on startup and config reload. |
| `showTrayIcon` | boolean | `false` | `true`, `false` | Adds a notification area icon that opens the same context menu as right-clicking the bar. |
| `fallbackKeystrokeSwitch` | boolean | `false` | `true`, `false` | Only applies in Tier 2 registry fallback mode. When `true`, clicks and scroll steps synthesize `Win+Ctrl+Left` or `Win+Ctrl+Right` via `SendInput`. |
| `font` | string | `"system"` | `"system"`, `"mono"`, or a font family name | Font used in `numbers` and `names` modes. `"system"` resolves to `Segoe UI Variable Text`; `"mono"` resolves to `Cascadia Mono`. |
| `monitors` | object | `{}` | Map of monitor key to override object | Optional per-monitor placement and visibility overrides. See [Per-monitor overrides](#per-monitor-overrides). |

## Astur workspaces

Run [Astur v3.0.2](https://github.com/Page011/Astur/releases/tag/v3.0.2) separately. Only `astur-windows-x64.exe` is required. In [Astur's configuration](https://github.com/Page011/Astur/blob/v3.0.2/crates/astur-config/src/lib.rs#L1565), edit these settings in `%APPDATA%\Astur\astur.conf`.

```ini
status_bar = none
yasb_enabled = true
yasb_port = 6123
```

This enables Astur's [local WebSocket server](https://github.com/Page011/Astur/blob/v3.0.2/integrations/yasb/README.md) and disables its own bar. You can leave RSB and YASB uninstalled. Astur controls tiling and layout independently.

Merge these fields into `vdesk-bar`'s `config.json`. Omit `astur` to use the default endpoint.

```json
{
  "workspaceProvider": "astur",
  "astur": { "endpoint": "ws://127.0.0.1:6123" }
}
```

Each taskbar shows the workspaces Astur assigns to that monitor. The bar matches Windows monitor handles, highlights the displayed workspace and uses Astur's window count for occupancy. The `names` style shows `displayName`. Click a workspace to select it or scroll to its neighbor on that monitor. Scrolling stops at either end.

- With `workspace_mode = shared`, Astur distributes global workspace numbers across monitors. A taskbar can show 1, 3 and 5 while another shows 2, 4 and 6. `vdesk-barctl status` lists all numbers and marks the focused workspace. `vdesk-barctl switch 3` targets global workspace 3.
- With `workspace_mode = per_monitor`, each monitor starts at 1. Both CLI commands use Astur's focused monitor. Moving the pointer alone does not select a CLI target.

The bar subscribes to changes and queries Astur after each event. A switch request queues a command. The indicator changes when Astur reports the new state. `vdesk-barctl doctor` lists workspace numbers per taskbar.

If Astur is not running or disconnects, the bar tracks Windows virtual desktops instead, as it does with `workspaceProvider` set to `"native"`. Clicks, scrolling, CLI commands and [desktop management](#desktop-management) then act on Windows desktops. The bar retries Astur every two seconds and returns to its workspaces when it connects. Run `vdesk-barctl doctor` to see the Astur error.

Set `workspaceProvider` back to `"native"` to resume Windows desktop tracking. Both settings hot-reload. The providers never synchronize workspaces or switch each other's desktops.

## Desktop management

While the bar shows Windows virtual desktops, `vdesk-bar` can register global hotkeys for desktops 1 to 5. This is off by default.

```json
{
  "desktopManagement": {
    "enabled": true,
    "switchModifiers": "alt",
    "moveModifiers": "alt+shift",
    "removeEmpty": true
  }
}
```

| Key | Type | Default | Accepted values | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `enabled` | boolean | `false` | `true`, `false` | Registers the hotkeys. |
| `switchModifiers` | string | `"alt"` | `ctrl`, `alt`, `shift`, `win` joined with `+` | Hold these and press 1 to 5 to switch to that desktop. |
| `moveModifiers` | string | `"alt+shift"` | Same as `switchModifiers` | Hold these and press 1 to 5 to move the active window to that desktop. You stay on the current desktop. |
| `removeEmpty` | boolean | `true` | `true`, `false` | Removes empty desktops from the end of the list when you switch desktops. |

`shift` cannot be the only modifier, and the two modifier settings must differ. An unknown key or invalid value inside `desktopManagement` is a config error.

- **Creation.** If the desktop does not exist, `vdesk-bar` creates every desktop up to that number. Windows numbers desktops by position, so pressing Alt+5 with two desktops creates 3, 4, and 5.
- **Removal.** Switching desktops by any method removes empty desktops after the last one that is active, has windows, or has a custom name. Empty desktops before that point stay, so the other desktops keep their numbers. This includes empty desktops you created yourself. If Astur is running but the bar cannot reach it, windows on hidden Astur workspaces do not count, so their desktop can be removed.
- **Windows that do not move.** Windows pinned to all desktops and windows the occupancy indicator ignores, such as tool windows, stay in place. Moving a dialog moves the window that owns it.
- **Conflicts.** A registered hotkey no longer reaches other programs. If another program already registered a key, `vdesk-barctl doctor` lists it. Close that program or change the modifiers, then reload the config to retry.
- **Fallback mode.** The hotkeys need the COM backend. `vdesk-bar` releases them in registry fallback mode and while Astur is connected.

## Per-monitor overrides

Leave `"monitors": {}` empty if you use one monitor or want every taskbar to share the top-level placement.

### Monitor keys

Each key under `monitors` matches a taskbar monitor by either:

- **0-based monitor index** as a string: `"0"` (primary monitor), `"1"`, `"2"`, and so on.
- **Windows display device name**: `"\\\\.\\DISPLAY1"`, `"\\\\.\\DISPLAY2"`, with backslashes escaped for JSON.

Run `vdesk-barctl doctor` to print the exact index and device name for every discovered monitor:

```text
Taskbars (2):
  [0] \\.\DISPLAY1 (primary) taskbar=0x000100F2 host=0x00130B8C dpi=96 rect=(12, 0, 52x48)
  [1] \\.\DISPLAY2 (secondary) taskbar=0x000201A4 host=0x00190C10 dpi=144 rect=(18, 0, 78x72)
```

When both an index key and a device name key match the same monitor, fields set in the device name entry take precedence over the index entry.

### Monitor override fields

All fields are optional. Omitted fields inherit the top-level value.

| Key | Type | Default | Accepted values | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `enabled` | boolean | `true` | `true`, `false` | Set to `false` to hide the strip on that monitor. |
| `anchor` | string | Top-level `anchor` | `"taskbar-left"`, `"taskbar-right"` | Overrides placement side for this monitor. |
| `offsetX` | integer | Top-level `offsetX` | Any integer (dip) | Overrides horizontal offset for this monitor. |
| `offsetY` | integer | Top-level `offsetY` | Any integer (dip) | Overrides vertical offset for this monitor. |

## Examples

### Default configuration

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

### Multi-monitor setup with accent numbers

```json
{
  "style": "numbers",
  "activeColor": "accent",
  "anchor": "taskbar-left",
  "offsetX": 12,
  "launchAtLogin": true,
  "monitors": {
    "1": {
      "anchor": "taskbar-right",
      "offsetX": 16
    },
    "\\\\.\\DISPLAY3": {
      "enabled": false
    }
  }
}
```

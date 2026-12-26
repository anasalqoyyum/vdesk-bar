# vdesk-bar

A Windows 11 taskbar indicator and mouse switcher for native virtual desktops or [Astur workspaces](docs/configuration.md#astur-workspaces). Native desktops are the default.

`vdesk-bar` embeds a transparent child window inside `Shell_TrayWnd` and `Shell_SecondaryTrayWnd`, draws active and inactive desktops with Direct2D and DirectComposition, and switches desktops on click or scroll without stealing focus.

## Screenshots

| Style | Preview |
| :--- | :--- |
| `dots` (default) | ![vdesk-bar dots style](docs/assets/style-dots.png) |
| `numbers` (`activeColor: "accent"`) | ![vdesk-bar numbers style with Windows accent color](docs/assets/style-numbers-accent.png) |
| `numbers` (`activeColor: "neutral"`) | ![vdesk-bar numbers style with neutral pill](docs/assets/style-numbers-neutral.png) |

## Features

- Standalone Windows executable with no Windows App Runtime, no WebView2, and no `explorer.exe` injection.
- Direct taskbar child host so Z-order, auto-hide, and fullscreen hiding follow the native taskbar.
- Three visual styles: `dots` (pill and circles), `numbers`, and `names`.
- Automatic Windows light/dark taskbar theme tracking and optional Windows accent color.
- Two-tier virtual desktop backend: `winvd` COM notifications on Windows 11 24H2+ (build 26100.2605+) with automatic registry fallback (`HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops`).
- Optional [desktop management](docs/configuration.md#desktop-management): Alt+1 to Alt+5 switches to or creates a native desktop, and Alt+Shift+1 to Alt+Shift+5 moves the active window there.
- Hot-reloaded JSON configuration at `%USERPROFILE%\.config\vdesk-bar\config.json` with no Settings GUI.
- Companion CLI (`vdesk-barctl`) communicating over a user-scoped named pipe (`\\.\pipe\vdesk-bar`).

## Install

### Prebuilt binaries

Download `vdesk-bar-v0.1.0-x86_64-pc-windows-msvc.zip` from the [GitHub Releases](https://github.com/anasalqoyyum/vdesk-bar/releases) page and extract `vdesk-bar.exe` and `vdesk-barctl.exe` to a directory on your `PATH`.

If you use [cargo-binstall](https://github.com/cargo-bins/cargo-binstall), install both prebuilt binaries with one command:

```powershell
cargo binstall --git https://github.com/anasalqoyyum/vdesk-bar vdesk-bar
```

### Build from source with Cargo

Requires Rust 1.85+ and the `x86_64-pc-windows-msvc` toolchain on Windows 11.

Install both `vdesk-bar` and `vdesk-barctl` onto your `PATH` (`%USERPROFILE%\.cargo\bin`) from the `v0.1.0` release tag:

```powershell
cargo install --git https://github.com/anasalqoyyum/vdesk-bar --tag v0.1.0 --locked
```

Or install directly from the latest commit on `master`:

```powershell
cargo install --git https://github.com/anasalqoyyum/vdesk-bar --locked
```

From a local checkout:

```powershell
cargo install --path crates/vdesk-bar --locked
```

Or build without installing:

```powershell
cargo build --release --locked
```

Binaries are written to `target\release\vdesk-bar.exe` and `target\release\vdesk-barctl.exe`.

## Usage

Run `vdesk-bar` non-elevated. Right-click the indicator strip on the taskbar to open config, reload config, refresh desktops, toggle launch at login, copy diagnostics, or quit.

To start `vdesk-bar` automatically at login, either run `vdesk-barctl init-config` and set `"launchAtLogin": true` in `%USERPROFILE%\.config\vdesk-bar\config.json`, or toggle **Launch at Login** in the right-click menu. Both write `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run\vdesk-bar`.

Pass `--force-fallback` to test Tier 2 registry tracking directly:

```powershell
vdesk-bar --force-fallback
```

### CLI commands

```powershell
vdesk-barctl status
vdesk-barctl status --json
vdesk-barctl switch 2
vdesk-barctl refresh
vdesk-barctl reload-config
vdesk-barctl init-config
vdesk-barctl doctor
```

## Configuration

Default path: `%USERPROFILE%\.config\vdesk-bar\config.json` (override with `VDESK_BAR_CONFIG`). Changes hot-reload automatically. See [docs/configuration.md](docs/configuration.md) for the full configuration reference.

| Key | Default | Values |
| :--- | :--- | :--- |
| `workspaceProvider` | `"native"` | Choose Windows desktops or `"astur"` workspaces. `"astur"` uses Windows desktops while Astur is unavailable |
| `desktopManagement` | Disabled | Hotkeys to switch, create, and remove native desktops. See [Desktop management](docs/configuration.md#desktop-management) |
| `style` | `"dots"` | `"dots"`, `"numbers"`, `"names"` |
| `activeColor` | `"neutral"` | `"neutral"`, `"accent"`, or hex (`"#E6E6E6"`) |
| `anchor` | `"taskbar-left"` | `"taskbar-left"`, `"taskbar-right"` |
| `offsetX`, `offsetY` | `12`, `0` | Integer dip offsets from `anchor` |
| `spacing` | `"regular"` | `"compact"` (6 dip), `"regular"` (10 dip), `"relaxed"` (14 dip) |
| `showEmptyDesktops` | `true` | Hide empty inactive desktops when `false` |
| `showOccupiedIndicators` | `true` | Opacity cue in `dots`, sub-dot in `numbers` and `names` |
| `scrollToSwitch` | `true` | Mouse-wheel desktop switching |
| `launchAtLogin` | `false` | Syncs `HKCU\...\Run\vdesk-bar` |
| `showTrayIcon` | `false` | Optional notification area icon |
| `fallbackKeystrokeSwitch` | `false` | Synthesize `Win+Ctrl+Left/Right` in Tier 2 fallback |
| `font` | `"system"` | `"system"`, `"mono"`, or custom font family name |
| `monitors` | `{}` | Per-monitor overrides keyed by index (`"0"`, `"1"`) or device name (`"\\\\.\\DISPLAY1"`), supporting `enabled`, `anchor`, `offsetX`, and `offsetY` |

Example with per-monitor overrides (run `vdesk-barctl doctor` to list your monitor keys):

```json
{
  "style": "dots",
  "activeColor": "neutral",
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

## Workspace layout

- `crates/vdesk-core`: Platform-agnostic state models, config loading, layout math, animation, and IPC protocol.
- `crates/vdesk-win`: Win32 taskbar host, Direct2D/DirectComposition renderer, virtual desktop worker, config watcher, and named pipe transport.
- `crates/vdesk-bar`: GUI binary (`vdesk-bar`, `windows` subsystem) and companion CLI binary (`vdesk-barctl`).
- `docs/configuration.md`: Full configuration reference.
- `docs/vdesk-bar-v1-spec.md`: Full v1 specification.

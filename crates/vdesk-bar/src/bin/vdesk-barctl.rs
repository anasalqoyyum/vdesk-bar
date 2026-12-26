use std::env;
use std::process::ExitCode;
use vdesk_core::{
    resolve_config_path, BackendMode, ConfigStore, DoctorReport, IpcRequest, IpcResponse, PIPE_NAME,
};

fn print_help() {
    println!(
        "vdesk-barctl {}\n\n\
Usage: vdesk-barctl <COMMAND>\n\n\
Commands:\n  \
  status [--json]   Print workspaces, active state and provider\n  \
  switch <index>    Switch by 1-based index (Astur per-monitor uses the focused monitor)\n  \
  refresh           Force taskbar and virtual desktop reconciliation\n  \
  reload-config     Reload config.json immediately\n  \
  init-config       Create default config.json if it does not exist\n  \
  doctor [--json]   Print diagnostics (Windows build, backend, config, taskbars, pipe)\n  \
  -V, --version     Print version\n  \
  -h, --help        Print help",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(windows)]
fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print_help();
        return ExitCode::FAILURE;
    }

    match args[0].as_str() {
        "-h" | "--help" => {
            print_help();
            ExitCode::SUCCESS
        }
        "-V" | "--version" => {
            println!("vdesk-barctl {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "init-config" => cmd_init_config(),
        "status" => {
            let as_json = args.get(1).map(|s| s == "--json").unwrap_or(false);
            cmd_status(as_json)
        }
        "switch" => {
            let Some(raw) = args.get(1) else {
                eprintln!("usage: vdesk-barctl switch <1-based-index>");
                return ExitCode::FAILURE;
            };
            let Ok(index) = raw.parse::<usize>() else {
                eprintln!("invalid desktop index: {raw}");
                return ExitCode::FAILURE;
            };
            cmd_simple(IpcRequest::Switch { index })
        }
        "refresh" => cmd_simple(IpcRequest::Refresh),
        "reload-config" => cmd_simple(IpcRequest::ReloadConfig),
        "doctor" => {
            let as_json = args.get(1).map(|s| s == "--json").unwrap_or(false);
            cmd_doctor(as_json)
        }
        other => {
            eprintln!("unknown command: {other}");
            print_help();
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn cmd_init_config() -> ExitCode {
    let path = resolve_config_path();
    let mut store = ConfigStore::new(path.clone());
    match store.ensure_default_file() {
        Ok(true) => {
            println!("Created default config at {}", path.display());
            ExitCode::SUCCESS
        }
        Ok(false) => {
            println!("Config already exists at {}", path.display());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn cmd_status(as_json: bool) -> ExitCode {
    match vdesk_win::send_ipc_request(&IpcRequest::Status) {
        Ok(IpcResponse::Status { snapshot }) => {
            if as_json {
                match serde_json::to_string_pretty(&snapshot) {
                    Ok(text) => println!("{text}"),
                    Err(e) => {
                        eprintln!("error: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            } else {
                println!("{}", snapshot.status_summary());
                for d in &snapshot.desktops {
                    let marker = if d.is_active { "*" } else { " " };
                    let occ = if d.is_occupied { "occupied" } else { "empty" };
                    let label = d.name.as_deref().unwrap_or("");
                    if label.is_empty() {
                        println!("  {marker} {}  [{occ}]", d.index);
                    } else {
                        println!("  {marker} {}  {label}  [{occ}]", d.index);
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Ok(IpcResponse::Error { message }) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
        Ok(other) => {
            eprintln!("unexpected response: {other:?}");
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn cmd_simple(req: IpcRequest) -> ExitCode {
    match vdesk_win::send_ipc_request(&req) {
        Ok(IpcResponse::Ok { message }) => {
            if let Some(msg) = message {
                println!("{msg}");
            }
            ExitCode::SUCCESS
        }
        Ok(IpcResponse::Error { message }) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
        Ok(other) => {
            eprintln!("unexpected response: {other:?}");
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn cmd_doctor(as_json: bool) -> ExitCode {
    match vdesk_win::send_ipc_request(&IpcRequest::Doctor) {
        Ok(IpcResponse::Doctor { report }) => {
            if as_json {
                match serde_json::to_string_pretty(&report) {
                    Ok(text) => println!("{text}"),
                    Err(e) => {
                        eprintln!("error: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            } else {
                print!("{}", report.format_human());
            }
            ExitCode::SUCCESS
        }
        Ok(IpcResponse::Error { message }) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
        Ok(other) => {
            eprintln!("unexpected response: {other:?}");
            ExitCode::FAILURE
        }
        Err(err) => {
            let offline = build_offline_doctor(err);
            if as_json {
                if let Ok(text) = serde_json::to_string_pretty(&offline) {
                    println!("{text}");
                }
            } else {
                print!("{}", offline.format_human());
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn build_offline_doctor(pipe_err: String) -> DoctorReport {
    let (windows_version, windows_build) = vdesk_win::sys::windows_version_and_build();
    let config_store = ConfigStore::new(resolve_config_path());
    let taskbars = vdesk_win::taskbar::discover_taskbars()
        .into_iter()
        .map(|t| vdesk_core::TaskbarHostDiagnostics {
            hwnd: "none".to_owned(),
            taskbar_hwnd: vdesk_win::taskbar::format_hwnd(t.taskbar_hwnd),
            monitor_index: t.monitor_index,
            device_name: t.device_name,
            dpi: t.dpi,
            rect: [0, 0, t.client_width_px, t.client_height_px],
            is_primary: t.is_primary,
            astur_workspaces: None,
        })
        .collect();

    DoctorReport {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        windows_version,
        windows_build,
        backend_mode: BackendMode::Unavailable,
        can_switch: false,
        force_fallback: false,
        desktop_count: 0,
        active_desktop_index: None,
        astur_error: None,
        last_com_error: Some(pipe_err),
        desktop_hotkeys: String::new(),
        hotkey_errors: Vec::new(),
        config_path: config_store.path().display().to_string(),
        config_exists: config_store.exists(),
        config_error: config_store.last_error().map(str::to_owned),
        config_warnings: config_store.warnings().to_vec(),
        pipe_name: PIPE_NAME.to_owned(),
        pipe_running: false,
        taskbars,
    }
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("vdesk-barctl only runs on Windows 11");
    ExitCode::FAILURE
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    let mut force_fallback = false;
    for arg in env::args().skip(1) {
        match arg.as_str() {
            "--force-fallback" => force_fallback = true,
            "-V" | "--version" => {
                println!("vdesk-bar {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "-h" | "--help" => {
                println!(
                    "vdesk-bar {}\n\nUsage: vdesk-bar [OPTIONS]\n\nOptions:\n  --force-fallback  Use Tier 2 registry backend instead of COM\n  -V, --version     Print version\n  -h, --help        Print help",
                    env!("CARGO_PKG_VERSION")
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown option: {other}");
                return ExitCode::FAILURE;
            }
        }
    }

    let options = vdesk_win::AppOptions {
        force_fallback,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
    };

    if let Err(err) = vdesk_win::run_app(options) {
        eprintln!("vdesk-bar failed: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("vdesk-bar only runs on Windows 11");
    ExitCode::FAILURE
}

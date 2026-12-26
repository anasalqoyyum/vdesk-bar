//! Windows 11 taskbar host, Direct2D/DirectComposition renderer, and virtual desktop backend.

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
mod astur;
#[cfg(windows)]
pub mod backend;
#[cfg(windows)]
pub mod config_watch;
#[cfg(windows)]
mod hotkeys;
#[cfg(windows)]
pub mod ipc_pipe;
#[cfg(windows)]
pub mod occupancy;
#[cfg(windows)]
mod provider;
#[cfg(windows)]
pub mod registry_vd;
#[cfg(windows)]
pub mod renderer;
#[cfg(windows)]
pub mod sys;
#[cfg(windows)]
pub mod taskbar;

#[cfg(windows)]
pub use app::{run_app, AppOptions};
#[cfg(windows)]
pub use ipc_pipe::send_ipc_request;

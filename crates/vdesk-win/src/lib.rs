//! Windows 11 taskbar host, Direct2D/DirectComposition renderer, and virtual desktop backend.

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod backend;
#[cfg(windows)]
pub mod config_watch;
#[cfg(windows)]
pub mod ipc_pipe;
#[cfg(windows)]
pub mod occupancy;
#[cfg(windows)]
pub mod registry_vd;
#[cfg(windows)]
pub mod renderer;
#[cfg(windows)]
pub mod sys;
#[cfg(windows)]
pub mod taskbar;

#[cfg(windows)]
pub use app::{AppOptions, run_app};
#[cfg(windows)]
pub use ipc_pipe::send_ipc_request;

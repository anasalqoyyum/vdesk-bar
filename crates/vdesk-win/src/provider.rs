use crate::astur::AsturWorker;
use crate::backend::{BackendWorker, WorkerCommand};
use crate::hotkeys::HotkeyAction;
use std::collections::HashMap;
use vdesk_core::{
    config::WorkspaceProvider, model::WorkspaceId, BackendMode, Config, DesktopInfo,
    DesktopSnapshot,
};
use windows::Win32::Foundation::HWND;

#[derive(Clone, PartialEq, Eq)]
pub struct Views {
    pub cli: DesktopSnapshot,
    pub monitors: HashMap<isize, DesktopSnapshot>,
}

impl Views {
    pub fn monitor(&self, handle: isize) -> Option<&DesktopSnapshot> {
        if self.cli.backend_mode == BackendMode::Astur {
            self.monitors.get(&handle)
        } else {
            Some(&self.cli)
        }
    }
}

fn removes_empty_desktops(cfg: &Config) -> bool {
    cfg.desktop_management.enabled && cfg.desktop_management.remove_empty
}

fn start_native(
    hwnd: HWND,
    msg: u32,
    force_fallback: bool,
    cfg: &Config,
) -> Result<BackendWorker, String> {
    BackendWorker::start(
        hwnd,
        msg,
        force_fallback,
        cfg.fallback_keystroke_switch,
        removes_empty_desktops(cfg),
    )
}

pub enum Provider {
    Native(BackendWorker),
    Astur {
        worker: AsturWorker,
        /// Tracks Windows desktops while Astur is unavailable.
        native: Option<BackendWorker>,
    },
}

impl Provider {
    pub fn start(
        hwnd: HWND,
        msg: u32,
        fallback: bool,
        cfg: &Config,
        build: &str,
    ) -> Result<Self, String> {
        match cfg.workspace_provider {
            WorkspaceProvider::Native => start_native(hwnd, msg, fallback, cfg).map(Self::Native),
            WorkspaceProvider::Astur => {
                AsturWorker::start(hwnd, msg, cfg.astur.endpoint.clone(), build.to_owned()).map(
                    |worker| Self::Astur {
                        worker,
                        native: None,
                    },
                )
            }
        }
    }

    /// Starts native tracking when Astur becomes unavailable and stops it when Astur returns.
    pub fn sync_native_fallback(
        &mut self,
        hwnd: HWND,
        msg: u32,
        force_fallback: bool,
        cfg: &Config,
    ) {
        if let Self::Astur { worker, native } = self {
            if worker.views().cli.can_switch {
                *native = None;
            } else if native.is_none() {
                *native = start_native(hwnd, msg, force_fallback, cfg).ok();
            }
        }
    }

    fn native(&self) -> Option<&BackendWorker> {
        match self {
            Self::Native(worker) => Some(worker),
            Self::Astur { native, .. } => native.as_ref(),
        }
    }

    pub fn astur_error(&self) -> Option<String> {
        match self {
            Self::Native(_) => None,
            Self::Astur { worker, .. } => worker.views().cli.last_error,
        }
    }

    pub fn update_config(&self, cfg: &Config) {
        if let Some(worker) = self.native() {
            worker.send(WorkerCommand::UpdateFallbackKeystroke(
                cfg.fallback_keystroke_switch,
            ));
            worker.send(WorkerCommand::UpdateRemoveEmpty(removes_empty_desktops(cfg)));
        }
    }

    pub fn manage(&self, action: HotkeyAction, foreground: HWND) {
        if let Some(worker) = self.native() {
            worker.send(match action {
                HotkeyAction::SwitchTo(index) => WorkerCommand::SwitchOrCreate(index),
                HotkeyAction::MoveWindowTo(index) => WorkerCommand::MoveWindow {
                    hwnd: foreground.0 as isize,
                    index,
                },
            });
        }
    }

    pub fn views(&self) -> Views {
        match self {
            Self::Astur {
                worker,
                native: None,
            } => worker.views(),
            Self::Native(worker)
            | Self::Astur {
                native: Some(worker),
                ..
            } => Views {
                cli: worker.snapshot(),
                monitors: HashMap::new(),
            },
        }
    }

    pub fn refresh(&self, reconnect: bool) {
        if let Some(worker) = self.native() {
            worker.send(if reconnect {
                WorkerCommand::ReconnectCom
            } else {
                WorkerCommand::Refresh
            });
        } else if let Self::Astur { worker, .. } = self {
            worker.query();
        }
    }

    pub fn switch(&self, desktop: &DesktopInfo) {
        match &desktop.id {
            WorkspaceId::Native(_) => {
                if let Some(worker) = self.native() {
                    worker.send(WorkerCommand::SwitchToIndex(desktop.index));
                }
            }
            WorkspaceId::Astur { name } => {
                if let Self::Astur { worker, .. } = self {
                    worker.focus(name);
                }
            }
        }
    }

    pub fn step(&self, snapshot: &DesktopSnapshot, delta: isize) {
        if let Some(worker) = self.native() {
            worker.send(WorkerCommand::StepRelative(delta));
        } else if let Some(index) = snapshot.adjacent_desktop_index(delta) {
            if let Some(target) = snapshot.desktops.iter().find(|d| d.index == index) {
                self.switch(target);
            }
        }
    }
}

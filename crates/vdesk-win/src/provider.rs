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

pub enum Provider {
    Native(BackendWorker),
    Astur(AsturWorker),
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
            WorkspaceProvider::Native => {
                BackendWorker::start(
                    hwnd,
                    msg,
                    fallback,
                    cfg.fallback_keystroke_switch,
                    removes_empty_desktops(cfg),
                )
                .map(Self::Native)
            }
            WorkspaceProvider::Astur => {
                AsturWorker::start(hwnd, msg, cfg.astur.endpoint.clone(), build.to_owned())
                    .map(Self::Astur)
            }
        }
    }

    pub fn update_config(&self, cfg: &Config) {
        if let Self::Native(worker) = self {
            worker.send(WorkerCommand::UpdateFallbackKeystroke(
                cfg.fallback_keystroke_switch,
            ));
            worker.send(WorkerCommand::UpdateRemoveEmpty(removes_empty_desktops(cfg)));
        }
    }

    pub fn manage(&self, action: HotkeyAction, foreground: HWND) {
        if let Self::Native(worker) = self {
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
            Self::Native(worker) => Views {
                cli: worker.snapshot(),
                monitors: HashMap::new(),
            },
            Self::Astur(worker) => worker.views(),
        }
    }

    pub fn refresh(&self, reconnect: bool) {
        match self {
            Self::Native(worker) => worker.send(if reconnect {
                WorkerCommand::ReconnectCom
            } else {
                WorkerCommand::Refresh
            }),
            Self::Astur(worker) => worker.query(),
        }
    }

    pub fn switch(&self, desktop: &DesktopInfo) {
        match (self, &desktop.id) {
            (Self::Native(worker), WorkspaceId::Native(_)) => {
                worker.send(WorkerCommand::SwitchToIndex(desktop.index))
            }
            (Self::Astur(worker), WorkspaceId::Astur { name }) => worker.focus(name),
            _ => {}
        }
    }

    pub fn step(&self, snapshot: &DesktopSnapshot, delta: isize) {
        match self {
            Self::Native(worker) => worker.send(WorkerCommand::StepRelative(delta)),
            Self::Astur(_) => {
                if let Some(index) = snapshot.adjacent_desktop_index(delta) {
                    if let Some(target) = snapshot.desktops.iter().find(|d| d.index == index) {
                        self.switch(target);
                    }
                }
            }
        }
    }
}

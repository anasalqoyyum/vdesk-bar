use crate::model::{BackendMode, DesktopSnapshot};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

pub const PIPE_NAME: &str = r"\\.\pipe\vdesk-bar";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum IpcRequest {
    Status,
    Switch { index: usize },
    Refresh,
    ReloadConfig,
    Doctor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarHostDiagnostics {
    pub hwnd: String,
    pub taskbar_hwnd: String,
    pub monitor_index: usize,
    pub device_name: String,
    pub dpi: u32,
    pub rect: [i32; 4],
    pub is_primary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub astur_workspaces: Option<Vec<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub app_version: String,
    pub windows_version: String,
    pub windows_build: String,
    pub backend_mode: BackendMode,
    pub can_switch: bool,
    pub force_fallback: bool,
    pub desktop_count: usize,
    pub active_desktop_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub astur_error: Option<String>,
    pub last_com_error: Option<String>,
    #[serde(default)]
    pub desktop_hotkeys: String,
    #[serde(default)]
    pub hotkey_errors: Vec<String>,
    pub config_path: String,
    pub config_exists: bool,
    pub config_error: Option<String>,
    pub config_warnings: Vec<String>,
    pub pipe_name: String,
    pub pipe_running: bool,
    pub taskbars: Vec<TaskbarHostDiagnostics>,
}

impl DoctorReport {
    pub fn format_human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "vdesk-bar {}", self.app_version);
        let _ = writeln!(
            out,
            "Windows: {} (build {})",
            self.windows_version, self.windows_build
        );
        let _ = writeln!(
            out,
            "Backend: {} (can_switch={}, force_fallback={})",
            self.backend_mode.short_label(),
            self.can_switch,
            self.force_fallback
        );
        let _ = writeln!(
            out,
            "Desktops: {} (active={})",
            self.desktop_count,
            self.active_desktop_index
                .map(|i| i.to_string())
                .unwrap_or_else(|| "none".to_owned())
        );
        if self.backend_mode == BackendMode::Astur {
            if let Some(err) = &self.astur_error {
                let _ = writeln!(out, "Astur unavailable: {err}");
            }
        } else if let Some(err) = &self.last_com_error {
            let _ = writeln!(out, "Last COM error: {err}");
        } else {
            let _ = writeln!(out, "Last COM error: none");
        }
        if !self.desktop_hotkeys.is_empty() {
            let _ = writeln!(out, "Desktop hotkeys: {}", self.desktop_hotkeys);
        }
        for err in &self.hotkey_errors {
            let _ = writeln!(out, "Hotkey unavailable: {err}");
        }
        let _ = writeln!(
            out,
            "Config: {} (exists={})",
            self.config_path, self.config_exists
        );
        match &self.config_error {
            Some(err) => {
                let _ = writeln!(out, "Config parse status: ERROR ({err})");
            }
            None => {
                let _ = writeln!(out, "Config parse status: ok");
            }
        }
        for warn in &self.config_warnings {
            let _ = writeln!(out, "Config warning: {warn}");
        }
        let _ = writeln!(
            out,
            "Named pipe: {} (running={})",
            self.pipe_name, self.pipe_running
        );
        let _ = writeln!(out, "Taskbars ({}):", self.taskbars.len());
        for tb in &self.taskbars {
            let role = if tb.is_primary {
                "primary"
            } else {
                "secondary"
            };
            let _ = writeln!(
                out,
                "  [{}] {} ({}) taskbar={} host={} dpi={} rect=({}, {}, {}x{})",
                tb.monitor_index,
                tb.device_name,
                role,
                tb.taskbar_hwnd,
                tb.hwnd,
                tb.dpi,
                tb.rect[0],
                tb.rect[1],
                tb.rect[2],
                tb.rect[3],
            );
            if let Some(indices) = &tb.astur_workspaces {
                let _ = writeln!(out, "    Astur workspaces: {indices:?}");
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum IpcResponse {
    Ok { message: Option<String> },
    Status { snapshot: DesktopSnapshot },
    Doctor { report: Box<DoctorReport> },
    Error { message: String },
}

pub fn encode_line<T: Serialize>(value: &T) -> Result<String, String> {
    let mut json = serde_json::to_string(value).map_err(|e| e.to_string())?;
    json.push('\n');
    Ok(json)
}

pub fn decode_line<T: for<'de> Deserialize<'de>>(line: &str) -> Result<T, String> {
    serde_json::from_str(line.trim()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DesktopInfo;

    #[test]
    fn ipc_request_and_response_roundtrip() {
        let reqs = [
            IpcRequest::Status,
            IpcRequest::Switch { index: 3 },
            IpcRequest::Refresh,
            IpcRequest::ReloadConfig,
            IpcRequest::Doctor,
        ];
        for req in reqs {
            let wire = encode_line(&req).unwrap();
            assert!(wire.ends_with('\n'));
            let parsed: IpcRequest = decode_line(&wire).unwrap();
            assert_eq!(parsed, req);
        }

        let resp = IpcResponse::Status {
            snapshot: DesktopSnapshot {
                backend_mode: BackendMode::ComFull,
                windows_build: "26300.10251".into(),
                can_switch: true,
                desktops: vec![DesktopInfo {
                    id: crate::model::WorkspaceId::Native([0xAB; 16]),
                    index: 1,
                    name: Some("Main".into()),
                    is_active: true,
                    is_occupied: true,
                }],
                last_error: None,
            },
        };
        let wire = encode_line(&resp).unwrap();
        let parsed: IpcResponse = decode_line(&wire).unwrap();
        assert_eq!(parsed, resp);

        let err: Result<IpcRequest, _> = decode_line(r#"{"cmd":"nonexistent"}"#);
        assert!(err.is_err());
    }

    #[test]
    fn doctor_report_formats_key_fields() {
        let report = DoctorReport {
            app_version: "0.1.0".into(),
            windows_version: "26H2".into(),
            windows_build: "26300.10251".into(),
            backend_mode: BackendMode::ComFull,
            can_switch: true,
            force_fallback: false,
            desktop_count: 2,
            active_desktop_index: Some(1),
            astur_error: None,
            last_com_error: None,
            desktop_hotkeys: "active".into(),
            hotkey_errors: vec!["alt+1: Hot key is already registered.".into()],
            config_path: r"C:\Users\doubl\.config\vdesk-bar\config.json".into(),
            config_exists: false,
            config_error: None,
            config_warnings: vec![],
            pipe_name: PIPE_NAME.into(),
            pipe_running: true,
            taskbars: vec![TaskbarHostDiagnostics {
                hwnd: "0x00010203".into(),
                taskbar_hwnd: "0x00010010".into(),
                monitor_index: 0,
                device_name: r"\\.\DISPLAY1".into(),
                dpi: 144,
                rect: [18, 0, 120, 72],
                is_primary: true,
                astur_workspaces: None,
            }],
        };
        let text = report.format_human();
        assert!(text.contains("26300.10251"));
        assert!(text.contains("Backend: COM"));
        assert!(text.contains(r"\\.\DISPLAY1"));
        assert!(text.contains("dpi=144"));
        assert!(text.contains("Hotkey unavailable: alt+1"));
    }
}

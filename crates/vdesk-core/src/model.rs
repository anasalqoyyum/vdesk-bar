use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendMode {
    Astur,
    ComFull,
    RegistryFallback,
    Unavailable,
}

impl BackendMode {
    pub fn short_label(self) -> &'static str {
        match self {
            BackendMode::Astur => "Astur",
            BackendMode::ComFull => "COM",
            BackendMode::RegistryFallback => "Fallback",
            BackendMode::Unavailable => "Unavailable",
        }
    }
}

impl fmt::Display for BackendMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.short_label())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WorkspaceId {
    Native(
        #[serde(
            serialize_with = "serialize_guid",
            deserialize_with = "deserialize_guid"
        )]
        [u8; 16],
    ),
    Astur {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopInfo {
    pub id: WorkspaceId,
    pub index: usize,
    pub name: Option<String>,
    pub is_active: bool,
    pub is_occupied: bool,
}

impl DesktopInfo {
    pub fn display_name(&self) -> String {
        match self.name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => self.index.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopSnapshot {
    pub backend_mode: BackendMode,
    pub windows_build: String,
    pub can_switch: bool,
    pub desktops: Vec<DesktopInfo>,
    pub last_error: Option<String>,
}

impl DesktopSnapshot {
    pub fn empty(windows_build: impl Into<String>) -> Self {
        Self {
            backend_mode: BackendMode::Unavailable,
            windows_build: windows_build.into(),
            can_switch: false,
            desktops: Vec::new(),
            last_error: None,
        }
    }

    pub fn visible_desktops(&self, show_empty: bool) -> Vec<&DesktopInfo> {
        self.desktops
            .iter()
            .filter(|d| show_empty || d.is_active || d.is_occupied)
            .collect()
    }

    pub fn active_desktop(&self) -> Option<&DesktopInfo> {
        self.desktops.iter().find(|d| d.is_active)
    }

    /// Desktops that can be removed without renumbering any other desktop or losing a custom name.
    pub fn removable_desktops(&self) -> &[DesktopInfo] {
        if self.active_desktop().is_none() {
            return &[];
        }
        let kept = self
            .desktops
            .iter()
            .rposition(|d| d.is_active || d.is_occupied || d.name.is_some())
            .map_or(0, |last| last + 1);
        &self.desktops[kept..]
    }

    pub fn adjacent_desktop_index(&self, delta: isize) -> Option<usize> {
        if self.desktops.is_empty() || delta == 0 {
            return None;
        }
        let active_pos = self.desktops.iter().position(|d| d.is_active)?;
        let target_pos = active_pos as isize + delta;
        if target_pos < 0 || target_pos >= self.desktops.len() as isize {
            return None;
        }
        Some(self.desktops[target_pos as usize].index)
    }

    pub fn status_summary(&self) -> String {
        let count = self.desktops.len();
        if self.backend_mode == BackendMode::Astur && !self.can_switch {
            return format!(
                "Astur unavailable: {}",
                self.last_error.as_deref().unwrap_or("connecting")
            );
        }
        if count == 0 {
            return format!("No desktops ({})", self.backend_mode.short_label());
        }
        let active = self.active_desktop().map(|d| d.index).unwrap_or(1);
        format!(
            "Desktop {} of {} ({})",
            active,
            count,
            self.backend_mode.short_label()
        )
    }

    pub fn diff_changed(&self, other: &Self) -> bool {
        self != other
    }
}

/// Formats raw Windows GUID bytes (mixed-endian: LE data1/data2/data3, BE data4)
/// into canonical uppercase `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX` format.
pub fn format_guid(bytes: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        d1,
        d2,
        d3,
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

/// Parses a GUID string with or without surrounding braces into raw Windows GUID bytes.
pub fn parse_guid(input: &str) -> Option<[u8; 16]> {
    if !input.is_ascii() {
        return None;
    }
    let trimmed = input.trim().trim_start_matches('{').trim_end_matches('}');
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() != 5 {
        return None;
    }
    if parts[0].len() != 8
        || parts[1].len() != 4
        || parts[2].len() != 4
        || parts[3].len() != 4
        || parts[4].len() != 12
    {
        return None;
    }
    let d1 = u32::from_str_radix(parts[0], 16).ok()?;
    let d2 = u16::from_str_radix(parts[1], 16).ok()?;
    let d3 = u16::from_str_radix(parts[2], 16).ok()?;
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&d1.to_le_bytes());
    out[4..6].copy_from_slice(&d2.to_le_bytes());
    out[6..8].copy_from_slice(&d3.to_le_bytes());
    out[8] = u8::from_str_radix(&parts[3][0..2], 16).ok()?;
    out[9] = u8::from_str_radix(&parts[3][2..4], 16).ok()?;
    for i in 0..6 {
        out[10 + i] = u8::from_str_radix(&parts[4][i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn serialize_guid<S>(bytes: &[u8; 16], serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_str(&format_guid(bytes))
}

fn deserialize_guid<'de, D>(deserializer: D) -> Result<[u8; 16], D::Error>
where
    D: Deserializer<'de>,
{
    let s = String::deserialize(deserializer)?;
    parse_guid(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid GUID: {s}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_roundtrip_matches_windows_mixed_endian_bytes() {
        // Real bytes from Windows VirtualDesktops registry: {82A1DDC2-0E33-42A1-B296-7AEEC5D365D7}
        let raw = [
            0xC2, 0xDD, 0xA1, 0x82, 0x33, 0x0E, 0xA1, 0x42, 0xB2, 0x96, 0x7A, 0xEE, 0xC5, 0xD3,
            0x65, 0xD7,
        ];
        let formatted = format_guid(&raw);
        assert_eq!(formatted, "82A1DDC2-0E33-42A1-B296-7AEEC5D365D7");
        assert_eq!(parse_guid(&formatted), Some(raw));
        assert_eq!(parse_guid(&format!("{{{formatted}}}")), Some(raw));
        assert_eq!(parse_guid(&formatted.to_lowercase()), Some(raw));
        assert_eq!(parse_guid("not-a-guid"), None);
    }

    #[test]
    fn visible_desktops_keeps_active_even_when_empty() {
        let snap = DesktopSnapshot {
            backend_mode: BackendMode::ComFull,
            windows_build: "26300.10251".into(),
            can_switch: true,
            desktops: vec![
                DesktopInfo {
                    id: crate::model::WorkspaceId::Native([1; 16]),
                    index: 1,
                    name: None,
                    is_active: true,
                    is_occupied: false,
                },
                DesktopInfo {
                    id: crate::model::WorkspaceId::Native([2; 16]),
                    index: 2,
                    name: Some("Code".into()),
                    is_active: false,
                    is_occupied: true,
                },
                DesktopInfo {
                    id: crate::model::WorkspaceId::Native([3; 16]),
                    index: 3,
                    name: None,
                    is_active: false,
                    is_occupied: false,
                },
            ],
            last_error: None,
        };

        assert_eq!(snap.visible_desktops(true).len(), 3);
        let filtered = snap.visible_desktops(false);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].index, 1);
        assert_eq!(filtered[1].index, 2);
        assert_eq!(snap.status_summary(), "Desktop 1 of 3 (COM)");
        assert_eq!(snap.adjacent_desktop_index(1), Some(2));
        assert_eq!(snap.adjacent_desktop_index(-1), None);
    }

    #[test]
    fn snapshot_diff_detects_state_changes() {
        let a = DesktopSnapshot {
            backend_mode: BackendMode::ComFull,
            windows_build: "26300.10251".into(),
            can_switch: true,
            desktops: vec![DesktopInfo {
                id: crate::model::WorkspaceId::Native([1; 16]),
                index: 1,
                name: None,
                is_active: true,
                is_occupied: true,
            }],
            last_error: None,
        };
        let mut b = a.clone();
        assert!(!a.diff_changed(&b));
        b.desktops[0].is_occupied = false;
        assert!(a.diff_changed(&b));
    }

    #[test]
    fn removable_desktops_are_only_the_trailing_empty_unnamed_ones() {
        let snapshot = |flags: &[(bool, bool, Option<&str>)]| DesktopSnapshot {
            desktops: flags
                .iter()
                .enumerate()
                .map(|(i, &(is_active, is_occupied, name))| DesktopInfo {
                    id: WorkspaceId::Native([i as u8 + 1; 16]),
                    index: i + 1,
                    name: name.map(str::to_owned),
                    is_active,
                    is_occupied,
                })
                .collect(),
            ..DesktopSnapshot::empty("test")
        };
        let removable = |flags: &[(bool, bool, Option<&str>)]| -> Vec<usize> {
            snapshot(flags)
                .removable_desktops()
                .iter()
                .map(|d| d.index)
                .collect()
        };
        let active = (true, false, None);
        let occupied = (false, true, None);
        let empty = (false, false, None);
        let named = (false, false, Some("Mail"));

        assert_eq!(removable(&[active, empty, empty]), [2, 3]);
        assert_eq!(removable(&[active, empty, occupied, empty]), [4]);
        assert!(removable(&[occupied, empty, active]).is_empty());
        assert_eq!(removable(&[active, empty, named, empty]), [4]);
        assert!(removable(&[occupied, empty]).is_empty());
    }
}

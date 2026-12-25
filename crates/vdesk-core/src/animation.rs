use crate::model::WorkspaceId;
use std::collections::HashMap;

pub const ANIMATION_DURATION_MS: u64 = 180;

pub fn ease_out_cubic(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    let inv = 1.0 - clamped;
    1.0 - inv * inv * inv
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnimationTarget {
    pub desktop_id: WorkspaceId,
    pub width_dip: f32,
    pub opacity: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ItemTrack {
    from_width: f32,
    to_width: f32,
    current_width: f32,
    from_opacity: f32,
    to_opacity: f32,
    current_opacity: f32,
    start_ms: u64,
    active: bool,
}

impl ItemTrack {
    fn settled(width: f32, opacity: f32, now_ms: u64) -> Self {
        Self {
            from_width: width,
            to_width: width,
            current_width: width,
            from_opacity: opacity,
            to_opacity: opacity,
            current_opacity: opacity,
            start_ms: now_ms,
            active: false,
        }
    }

    fn set_target(
        &mut self,
        target_width: f32,
        target_opacity: f32,
        now_ms: u64,
        reduced_motion: bool,
    ) {
        let width_same = (self.to_width - target_width).abs() < 0.01;
        let opacity_same = (self.to_opacity - target_opacity).abs() < 0.005;
        if width_same && opacity_same {
            return;
        }

        if reduced_motion {
            self.from_width = target_width;
            self.to_width = target_width;
            self.current_width = target_width;
            self.from_opacity = target_opacity;
            self.to_opacity = target_opacity;
            self.current_opacity = target_opacity;
            self.start_ms = now_ms;
            self.active = false;
            return;
        }

        self.from_width = self.current_width;
        self.to_width = target_width;
        self.from_opacity = self.current_opacity;
        self.to_opacity = target_opacity;
        self.start_ms = now_ms;
        self.active = true;
    }

    fn advance(&mut self, now_ms: u64) -> bool {
        if !self.active {
            return false;
        }
        let elapsed = now_ms.saturating_sub(self.start_ms);
        if elapsed >= ANIMATION_DURATION_MS {
            self.current_width = self.to_width;
            self.current_opacity = self.to_opacity;
            self.active = false;
            return false;
        }
        let t = ease_out_cubic(elapsed as f32 / ANIMATION_DURATION_MS as f32);
        self.current_width = self.from_width + (self.to_width - self.from_width) * t;
        self.current_opacity = self.from_opacity + (self.to_opacity - self.from_opacity) * t;
        true
    }
}

#[derive(Debug, Default, Clone)]
pub struct BarAnimation {
    tracks: HashMap<WorkspaceId, ItemTrack>,
}

impl BarAnimation {
    pub fn new() -> Self {
        Self {
            tracks: HashMap::new(),
        }
    }

    pub fn sync_targets(&mut self, targets: &[AnimationTarget], now_ms: u64, reduced_motion: bool) {
        let mut next = HashMap::with_capacity(targets.len());
        for target in targets {
            let mut track = self
                .tracks
                .get(&target.desktop_id)
                .copied()
                .unwrap_or_else(|| ItemTrack::settled(target.width_dip, target.opacity, now_ms));
            track.set_target(target.width_dip, target.opacity, now_ms, reduced_motion);
            next.insert(target.desktop_id.clone(), track);
        }
        self.tracks = next;
    }

    pub fn advance(&mut self, now_ms: u64) -> bool {
        let mut any_active = false;
        for track in self.tracks.values_mut() {
            if track.advance(now_ms) {
                any_active = true;
            }
        }
        any_active
    }

    pub fn is_animating(&self) -> bool {
        self.tracks.values().any(|t| t.active)
    }

    pub fn current(&self, desktop_id: &WorkspaceId) -> Option<(f32, f32)> {
        self.tracks
            .get(desktop_id)
            .map(|t| (t.current_width, t.current_opacity))
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_ease_out_bounds_and_monotonicity() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        let mid = ease_out_cubic(0.5);
        assert!((mid - 0.875).abs() < 1e-6);
        assert!(ease_out_cubic(0.25) < mid);
        assert!(mid < ease_out_cubic(0.75));
    }

    #[test]
    fn animation_interpolates_and_settles_at_180ms() {
        let id1 = WorkspaceId::Native([1u8; 16]);
        let id2 = WorkspaceId::Native([2u8; 16]);
        let mut anim = BarAnimation::new();

        // Initial sync settles immediately without animating.
        anim.sync_targets(
            &[
                AnimationTarget {
                    desktop_id: id1.clone(),
                    width_dip: 18.0,
                    opacity: 1.0,
                },
                AnimationTarget {
                    desktop_id: id2.clone(),
                    width_dip: 8.0,
                    opacity: 0.34,
                },
            ],
            1000,
            false,
        );
        assert!(!anim.is_animating());

        // Switch active from id1 to id2.
        anim.sync_targets(
            &[
                AnimationTarget {
                    desktop_id: id1.clone(),
                    width_dip: 8.0,
                    opacity: 0.82,
                },
                AnimationTarget {
                    desktop_id: id2.clone(),
                    width_dip: 18.0,
                    opacity: 1.0,
                },
            ],
            1000,
            false,
        );
        assert!(anim.is_animating());

        // Halfway (90 ms): cubic ease-out is 0.875 of the way.
        assert!(anim.advance(1090));
        let (w1, o1) = anim.current(&id1).unwrap();
        let (w2, o2) = anim.current(&id2).unwrap();
        assert!((w1 - (18.0 - 10.0 * 0.875)).abs() < 0.01);
        assert!((w2 - (8.0 + 10.0 * 0.875)).abs() < 0.01);
        assert!((o1 - (1.0 - 0.18 * 0.875)).abs() < 0.01);
        assert!((o2 - (0.34 + 0.66 * 0.875)).abs() < 0.01);

        // At 180 ms: settles completely.
        assert!(!anim.advance(1180));
        assert!(!anim.is_animating());
        assert_eq!(anim.current(&id1), Some((8.0, 0.82)));
        assert_eq!(anim.current(&id2), Some((18.0, 1.0)));
    }

    #[test]
    fn reduced_motion_snaps_in_one_frame() {
        let id1 = WorkspaceId::Native([1u8; 16]);
        let mut anim = BarAnimation::new();
        anim.sync_targets(
            &[AnimationTarget {
                desktop_id: id1.clone(),
                width_dip: 8.0,
                opacity: 0.34,
            }],
            0,
            true,
        );
        anim.sync_targets(
            &[AnimationTarget {
                desktop_id: id1.clone(),
                width_dip: 18.0,
                opacity: 1.0,
            }],
            10,
            true,
        );
        assert!(!anim.is_animating());
        assert_eq!(anim.current(&id1), Some((18.0, 1.0)));
    }
}

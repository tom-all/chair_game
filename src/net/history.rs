//! A short, time-stamped history of one player's pose. The client keeps one per remote
//! player to draw them a little in the past, between two poses it already has
//! (interpolation); the server keeps one per player to put them back where a shooter saw
//! them when it checks a shot (lag compensation). Both sample it the same way, so the
//! server rewinds a player to exactly the spot the shooter's screen showed.

use std::collections::VecDeque;

use bevy::prelude::*;

/// How much history is kept, in seconds. Covers the interpolation delay plus the longest
/// rewind the server allows, with room to spare.
pub const HISTORY_SECONDS: f64 = 1.0;
/// Two poses further apart than this were a teleport (a respawn), not movement: the
/// player is drawn at one or the other, never sliding across the map between them. Far
/// beyond anything the controller reaches in one tick (~0.5 m at top speed).
pub const TELEPORT_DISTANCE: f32 = 5.0;

/// Where a player was and which way they faced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub yaw: f32,
}

/// Poses stamped with server time, oldest first.
#[derive(Component, Default, Debug)]
pub struct PoseHistory {
    samples: VecDeque<(f64, Pose)>,
}

impl PoseHistory {
    /// Record the pose at `time`. Out-of-order or repeated times are dropped: the newest
    /// is what the history is built from.
    pub fn push(&mut self, time: f64, pose: Pose) {
        if let Some(&(last, _)) = self.samples.back()
            && time <= last
        {
            return;
        }
        self.samples.push_back((time, pose));
        while let Some(&(oldest, _)) = self.samples.front() {
            if time - oldest > HISTORY_SECONDS {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    /// The newest pose and its time.
    pub fn latest(&self) -> Option<(f64, Pose)> {
        self.samples.back().copied()
    }

    /// Forget everything: after a teleport nothing before it should be drawn or hit.
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// The pose at `time`, blended between the two poses either side of it. Before the
    /// oldest pose it is the oldest, after the newest the newest: no guessing past
    /// what was received. Across a teleport it is whichever side is nearer in time.
    pub fn sample(&self, time: f64) -> Option<Pose> {
        let (first_time, first) = *self.samples.front()?;
        if time <= first_time {
            return Some(first);
        }
        let (last_time, last) = *self.samples.back()?;
        if time >= last_time {
            return Some(last);
        }
        //the first pose after `time`; the one before it brackets `time` from below
        let after = self.samples.partition_point(|&(t, _)| t <= time);
        let (t0, p0) = self.samples[after - 1];
        let (t1, p1) = self.samples[after];
        let s = ((time - t0) / (t1 - t0)) as f32;
        if p0.position.distance(p1.position) > TELEPORT_DISTANCE {
            return Some(if s < 0.5 { p0 } else { p1 });
        }
        Some(Pose {
            position: p0.position.lerp(p1.position, s),
            yaw: lerp_angle(p0.yaw, p1.yaw, s),
        })
    }
}

/// Blend two angles the short way round, so a turn across ±π doesn't spin the long way.
fn lerp_angle(a: f32, b: f32, s: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let delta = (b - a + PI).rem_euclid(TAU) - PI;
    a + delta * s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(x: f32, yaw: f32) -> Pose {
        Pose {
            position: Vec3::new(x, 0.0, 0.0),
            yaw,
        }
    }

    #[test]
    fn samples_between_two_poses_are_blended() {
        let mut history = PoseHistory::default();
        history.push(1.0, pose(0.0, 0.0));
        history.push(2.0, pose(2.0, 1.0));
        let p = history.sample(1.25).unwrap();
        assert!((p.position.x - 0.5).abs() < 1e-5, "{p:?}");
        assert!((p.yaw - 0.25).abs() < 1e-5, "{p:?}");
    }

    #[test]
    fn samples_outside_the_history_clamp_to_its_ends() {
        let mut history = PoseHistory::default();
        history.push(1.0, pose(0.0, 0.0));
        history.push(2.0, pose(2.0, 0.0));
        assert_eq!(history.sample(0.0).unwrap().position.x, 0.0);
        assert_eq!(history.sample(9.0).unwrap().position.x, 2.0);
    }

    #[test]
    fn an_empty_history_has_no_pose() {
        assert!(PoseHistory::default().sample(1.0).is_none());
    }

    #[test]
    fn a_teleport_is_never_blended_across() {
        let mut history = PoseHistory::default();
        history.push(1.0, pose(0.0, 0.0));
        history.push(2.0, pose(100.0, 0.0));
        assert_eq!(history.sample(1.4).unwrap().position.x, 0.0);
        assert_eq!(history.sample(1.6).unwrap().position.x, 100.0);
    }

    #[test]
    fn old_and_out_of_order_poses_are_dropped() {
        let mut history = PoseHistory::default();
        history.push(1.0, pose(1.0, 0.0));
        history.push(0.5, pose(9.0, 0.0)); //older than the newest: ignored
        assert_eq!(history.latest().unwrap().1.position.x, 1.0);
        history.push(1.0 + HISTORY_SECONDS + 0.5, pose(2.0, 0.0));
        //the first pose fell out of the window
        assert_eq!(history.samples.len(), 1);
    }

    #[test]
    fn yaw_turns_the_short_way_across_pi() {
        use std::f32::consts::PI;
        let mut history = PoseHistory::default();
        history.push(0.0, pose(0.0, PI - 0.1));
        history.push(1.0, pose(0.0, -PI + 0.1));
        let yaw = history.sample(0.5).unwrap().yaw;
        //halfway the short way round is ±π, not 0
        assert!((yaw.abs() - PI).abs() < 1e-4, "{yaw}");
    }
}

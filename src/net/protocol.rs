//! The shared network protocol: the types that cross the wire and the plugin that
//! registers them. Must be added after the Client/Server plugins and before any link
//! entity is spawned.
//!
//! The model, in short (see mod.rs for the why):
//! - each client moves its own player and reports where it is every physics tick
//!   ([`PlayerInput`]);
//! - the server stamps that with its own clock and replicates it to everyone else
//!   ([`NetPose`]), who draw it a little in the past, interpolated;
//! - shots go to the server ([`ShotFired`]), which rewinds the other players to what the
//!   shooter saw, decides the hit and owns everyone's health ([`HealthChanged`],
//!   [`PlayerKilled`], [`HitConfirmed`]).

use bevy::prelude::*;
use lightyear::prelude::*;
use serde::{Deserialize, Serialize};

use crate::sound::SoundCue;

/// Identity of a player. The server gives each connected client a `PlayerId` equal to
/// its `PeerId`, so a client can recognise its own replicated player.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Reflect)]
pub struct PlayerId(pub PeerId);

/// A player's pose as the server last heard it, stamped with the server's clock. The
/// time is what lets every client draw the same moment of every player, and lets the
/// server rewind to it (see history.rs).
#[derive(Component, Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize, Reflect)]
pub struct NetPose {
    /// Server time, in seconds, when the server received this pose.
    pub time: f64,
    /// The player's collider centre.
    pub position: Vec3,
    /// Facing, in radians (the body's rotation is physics-locked).
    pub yaw: f32,
}

/// The client's per-tick state, sent to the server. The client is authoritative for its
/// own movement (the server has no map to simulate it against).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerInput {
    pub position: Vec3,
    pub yaw: f32,
}

/// A shot, as the client that fired it saw it. The server decides what it hit: only
/// the ray, the weapon and the moment travel, never a target or a damage number.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShotFired {
    /// Where the aim ray starts: the shooter's camera.
    pub origin: Vec3,
    /// Unit direction of the shot, spread already applied.
    pub direction: Vec3,
    /// How far the ray got before the map stopped it, on the shooter's side: the server
    /// has no map, so walls are the shooter's word.
    pub max_distance: f32,
    /// Index into `weapon::WEAPONS`: the server looks up the damage itself.
    pub weapon: u8,
    /// The server time the shooter's screen was showing other players at (their
    /// interpolated view, see client.rs): the server rewinds everyone to it.
    pub view_time: f64,
}

/// Sent to the shooter when one of their shots landed: drives the hit marker.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HitConfirmed {
    pub headshot: bool,
    pub killed: bool,
}

/// Sent to a player whose health the server changed without killing them: their HUD
/// follows the server's number.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HealthChanged {
    pub current: f32,
}

/// Sent to a client whose player was killed: their local player drops to zero health
/// and the usual respawn system (health.rs) puts them back at the spawn point — the
/// same path a local death takes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerKilled;

/// Sent to a client as it joins: where its player starts, chosen by the server away from
/// everyone already playing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpawnAt {
    pub position: Vec3,
}

/// A sound someone else made, relayed by the server so everyone else can hear it from
/// where the source stood. The player who made it is not sent their own: they already
/// play the clip locally the frame they act (see sound.rs).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundEvent {
    /// Which clip, from the shared table in `crate::sound`.
    pub cue: SoundCue,
    /// Who made it, or None for something with no owner: an explosion, the map.
    pub source: Option<PlayerId>,
    /// Where the *server* last saw the source. The sound comes from here, never from
    /// a position a client claimed for itself.
    pub position: Vec3,
}

/// Channel for [`PlayerInput`]: only the newest state matters, so older packets are
/// dropped in favour of the latest.
pub struct PlayerStateChannel;

/// Channel for shots, hits, health and deaths: every one matters and their order does
/// too (a health update must not land after the death that followed it), so it is
/// ordered and reliable.
pub struct PlayerEventChannel;

/// Registers the protocol types for replication and messaging.
pub struct ProtocolPlugin;

impl Plugin for ProtocolPlugin {
    fn build(&self, app: &mut App) {
        // Replicated components: the player's identity and its time-stamped pose.
        app.component::<PlayerId>().replicate();
        app.component::<NetPose>().replicate();

        // Client -> server: movement and shots.
        app.register_message::<PlayerInput>()
            .add_direction(NetworkDirection::ClientToServer);
        app.register_message::<ShotFired>()
            .add_direction(NetworkDirection::ClientToServer);

        // Server -> client: the outcome of shots.
        app.register_message::<HitConfirmed>()
            .add_direction(NetworkDirection::ServerToClient);
        app.register_message::<HealthChanged>()
            .add_direction(NetworkDirection::ServerToClient);
        app.register_message::<PlayerKilled>()
            .add_direction(NetworkDirection::ServerToClient);
        app.register_message::<SpawnAt>()
            .add_direction(NetworkDirection::ServerToClient);
        // The sounds other players made. Same channel as the shot outcomes: a cue is
        // worth hearing in order, and one per shot is not worth an unreliable channel.
        app.register_message::<SoundEvent>()
            .add_direction(NetworkDirection::ServerToClient);

        // The channel a message travels on needs a direction matching the message's: it
        // is what gives each side a sender for it.
        app.add_channel::<PlayerStateChannel>(ChannelSettings {
            mode: ChannelMode::SequencedUnreliable,
            ..Default::default()
        })
        .add_direction(NetworkDirection::ClientToServer);

        // Bidirectional: shots go up it, their outcomes come back down.
        app.add_channel::<PlayerEventChannel>(ChannelSettings {
            mode: ChannelMode::OrderedReliable(ReliableSettings::default()),
            ..Default::default()
        })
        .add_direction(NetworkDirection::Bidirectional);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_input_serde_round_trip() {
        let input = PlayerInput {
            position: Vec3::new(1.0, 2.0, 3.0),
            yaw: -0.5,
        };
        let json = serde_json::to_string(&input).unwrap();
        let decoded: PlayerInput = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, input);
    }

    #[test]
    fn shot_fired_serde_round_trip() {
        let shot = ShotFired {
            origin: Vec3::new(1.0, 2.0, 3.0),
            direction: Vec3::X,
            max_distance: 42.0,
            weapon: 1,
            view_time: 12.5,
        };
        let json = serde_json::to_string(&shot).unwrap();
        let decoded: ShotFired = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, shot);
    }

    #[test]
    fn sound_event_serde_round_trip() {
        let event = SoundEvent {
            cue: SoundCue::SniperFire,
            source: Some(PlayerId(PeerId::Entity(7))),
            position: Vec3::new(1.0, 2.0, 3.0),
        };
        let json = serde_json::to_string(&event).unwrap();
        let decoded: SoundEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, event);
        // and one with nobody behind it
        let decoded: SoundEvent = serde_json::from_str(&serde_json::to_string(&SoundEvent {
            source: None,
            ..event
        })
        .unwrap())
        .unwrap();
        assert_eq!(decoded.source, None);
    }
}

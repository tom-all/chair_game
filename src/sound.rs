//! Sound: every sound in the game lives in one table and is played through one
//! resource, so adding a sound is a row in [`SOUNDS`] rather than a new system.
//!
//! Two rules keep multiplayer honest (the wire side is net/protocol.rs):
//! - you hear your own actions the frame you take them, never after a round trip
//!   ([`Sound::play_here`]); everyone else hears them when the server relays them
//!   ([`Sound::play_at`], called from net/client.rs);
//! - a position that crosses the wire is the *server's* word about where the source
//!   stood, never a position the sender claimed for itself.
//!
//! [`SoundNet`] says which of those a cue follows, so a new sound only has to
//! declare itself.

use std::collections::HashMap;

use bevy::{
    asset::UntypedHandle,
    audio::{SpatialScale, Volume},
    prelude::*,
};
use serde::{Deserialize, Serialize};

/// Every sound in the game. The variant *is* the identity — it is what crosses the
/// wire, so a cue can never arrive as a string somebody misspelt. Adding a cue means
/// adding it here **and** a row in [`SOUNDS`], in the same order; the tests at the
/// bottom of this file are what catch a table left behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SoundCue {
    /// The SMG's shot.
    SmgFire,
    /// The sniper rifle's shot.
    SniperFire,
}

/// How a cue reaches the ears of everyone but the player who made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SoundNet {
    /// Only one machine cares: your own gun, your own reload. Never sent and never
    /// received, because waiting on a server round trip to hear yourself act is the
    /// one thing that makes a shooter feel wrong.
    #[default]
    Local,
    /// Discrete and worth everyone's attention: gunfire, explosions, deaths. The
    /// server relays it to everyone but the player who made it.
    Relay,
    /// Every client can work it out from poses it already has: footsteps. No traffic
    /// at all, so eight players cost nothing per stride.
    // Not used until a cue is derived rather than sent; kept so the classification is
    // already there when one is.
    #[allow(dead_code)]
    Derived,
    /// The same on every machine by construction: map ambience, wind, hums. Nothing
    /// is sent because nothing can differ.
    #[allow(dead_code)]
    Ambient,
}

/// What one cue is: a row of [`SOUNDS`] per [`SoundCue`] variant, in the same order.
pub struct SoundDef {
    /// The clip, relative to `assets/`.
    pub path: &'static str,
    /// True: the clip comes from where it happened and falls off with distance —
    /// which needs a [`SpatialListener`] on the camera to be placed at all. False:
    /// it plays at your ear, equally in both ears, however far away it was.
    pub spatial: bool,
    /// The cue's own volume, before the player's [`SoundSettings`].
    pub volume: f32,
    /// The shortest gap, in seconds, between two plays of this cue from one source.
    /// It bounds how many of the same clip can be live at once, which is what keeps a
    /// bunched batch of packets (or a stuck trigger) from turning into mud.
    pub min_interval: f32,
    /// Who relays it; see [`SoundNet`].
    pub net: SoundNet,
}

/// The sound table, indexed by [`SoundCue`]'s discriminant.
pub const SOUNDS: &[SoundDef] = &[
    SoundDef {
        path: "sounds/wp1.wav",
        spatial: true,
        volume: 0.8,
        // Short enough never to swallow a shot — the SMG fires every 100 ms — and
        // long enough that a burst of packets arriving together cannot stack a
        // dozen of the same clip in one frame.
        min_interval: 0.02,
        net: SoundNet::Relay,
    },
    SoundDef {
        path: "sounds/wp2s.wav",
        spatial: true,
        volume: 1.0,
        min_interval: 0.02,
        net: SoundNet::Relay,
    },
];

impl SoundCue {
    /// Every cue, in table order. A cue with no row in [`SOUNDS`] would panic on the
    /// first shot of a match instead of failing to compile, so the test below is
    /// what keeps the two lists in step.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL: &[SoundCue] = &[SoundCue::SmgFire, SoundCue::SniperFire];

    /// What this cue is.
    pub fn def(self) -> &'static SoundDef {
        &SOUNDS[self as usize]
    }
}

/// What made a sound, so the rate limit can tell two players apart. Players are told
/// apart by the entity this machine draws them on; everything without an entity of
/// its own shares one tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SoundSource(pub u64);

impl SoundSource {
    /// Your own sounds: there is only ever one of you.
    pub const LOCAL: Self = Self(u64::MAX);
    /// Everything with no entity behind it: an explosion, the map.
    pub const WORLD: Self = Self(u64::MAX - 1);

    /// A player's sounds, told apart by their entity.
    pub fn entity(entity: Entity) -> Self {
        Self(entity.to_bits())
    }
}

/// The player's own volume setting, carried by [`Sound`]. Nothing writes it yet; a
/// slider would, and the menu music keeps its own (menu_music::MusicSettings) so the
/// two stay separate.
pub struct SoundSettings {
    /// Multiplies every cue's own volume, 0.0 to 1.0.
    pub sfx_volume: f32,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self { sfx_volume: 1.0 }
    }
}

/// Everything the sound path needs, in one resource: the clips, the player's volume
/// and the rate limit's memory. They travel together because every cue needs all
/// three, and a system takes a fixed number of parameters — `weapon::fire_tracer` is
/// already at Bevy's limit of sixteen.
#[derive(Resource)]
pub struct Sound {
    /// The clips, indexed by [`SoundCue`] as usize, like [`SOUNDS`].
    handles: Vec<Handle<AudioSource>>,
    /// The player's own volume setting.
    pub settings: SoundSettings,
    /// When each cue last played from each source: the rate limit's memory.
    last_played: HashMap<(SoundCue, SoundSource), f64>,
}

impl FromWorld for Sound {
    fn from_world(world: &mut World) -> Self {
        let asset_server = world.resource::<AssetServer>();
        Self {
            handles: SOUNDS
                .iter()
                .map(|def| asset_server.load::<AudioSource>(def.path))
                .collect(),
            settings: SoundSettings::default(),
            last_played: HashMap::new(),
        }
    }
}

impl Sound {
    /// The clip for a cue.
    pub fn handle(&self, cue: SoundCue) -> Handle<AudioSource> {
        self.handles[cue as usize].clone()
    }

    /// The clips as untyped handles, for the loading screen to wait on.
    pub fn untyped_handles(&self) -> Vec<UntypedHandle> {
        self.handles
            .iter()
            .map(|handle| handle.clone().untyped())
            .collect()
    }

    /// True when this cue may play from this source now, and books the moment.
    fn allows(&mut self, cue: SoundCue, source: SoundSource, now: f64) -> bool {
        let key = (cue, source);
        let gap = cue.def().min_interval as f64;
        if now - self.last_played.get(&key).copied().unwrap_or(f64::NEG_INFINITY) < gap {
            return false;
        }
        self.last_played.insert(key, now);
        true
    }

    /// Play a cue at a point in the world: something that happened out there, heard
    /// from out there. `at` is where the sound comes from — for a player, the position
    /// the server holds for them, never one a client claimed.
    pub fn play_at(
        &mut self,
        commands: &mut Commands,
        now: f64,
        cue: SoundCue,
        source: SoundSource,
        at: Vec3,
    ) {
        let def = cue.def();
        if !self.allows(cue, source, now) {
            return;
        }
        commands.spawn((
            // Bevy reads the emitter's position off the entity's transform when the
            // clip starts, so the sound comes from here and nowhere else
            Transform::from_translation(at),
            AudioPlayer::new(self.handle(cue)),
            PlaybackSettings {
                volume: Volume::Linear(def.volume * self.settings.sfx_volume),
                spatial: def.spatial,
                spatial_scale: Some(SpatialScale::new(HEARING_SCALE)),
                ..PlaybackSettings::DESPAWN
            },
        ));
    }

    /// Play a cue at your ear: something *you* did. Never spatial, and never late —
    /// other players hear this same cue through [`play_at`](Self::play_at), relayed
    /// by the server, which leaves your own link out of the round (net/server.rs).
    pub fn play_here(
        &mut self,
        commands: &mut Commands,
        now: f64,
        cue: SoundCue,
        source: SoundSource,
    ) {
        let def = cue.def();
        if !self.allows(cue, source, now) {
            return;
        }
        commands.spawn((
            AudioPlayer::new(self.handle(cue)),
            PlaybackSettings {
                volume: Volume::Linear(def.volume * self.settings.sfx_volume),
                ..PlaybackSettings::DESPAWN
            },
        ));
    }
}

/// The distance between the listener's ears, in metres. Wider pans harder, so a gun
/// to your left reads as further left; Bevy's spatial audio is stereo panning and
/// inverse-square falloff (see [`HEARING_SCALE`]), nothing more.
const EAR_GAP: f32 = 0.3;

/// World metres per unit of hearing distance. Bevy (rodio) scales a spatial clip's
/// gain by 1 / distance², capped at full volume, so unscaled a shot 10 m away plays
/// at 1% and one 30 m away at 0.1%: silent across any real map. At 0.1 a shot is at
/// full volume within 10 m, -19 dB at 30 m and -28 dB at 50 m. A first guess, not
/// tuned by ear; raise it for faster falloff.
const HEARING_SCALE: f32 = 0.1;

/// Put the listener on the player's camera: that is where the ears are, so every
/// spatial sound is placed and attenuated relative to the player. With no entity
/// carrying a [`SpatialListener`], Bevy falls back to ears at the world origin, and
/// every gunshot in the map would sound like it came from the same corner of it.
fn place_listener(
    mut commands: Commands,
    cameras: Query<Entity, (With<Camera3d>, Without<SpatialListener>)>,
) {
    // One listener at a time; the player's camera is the only 3D camera the game has.
    let Some(camera) = cameras.iter().next() else {
        return;
    };
    commands.entity(camera).insert(SpatialListener::new(EAR_GAP));
}

/// What sound needs: the clips, the player's volume, the rate limit, and a pair of
/// ears on the camera. The headless server never adds it — it relays cues, it does
/// not hear them.
pub struct SoundPlugin;

impl Plugin for SoundPlugin {
    fn build(&self, app: &mut App) {
        // built from the world's AssetServer, so the clips start loading at once
        app.init_resource::<Sound>().add_systems(Update, place_listener);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Sound {
        /// A sound with no clips loaded: the rate limit and nothing else, which is all
        /// these tests need and none of them has an AssetServer.
        fn bare() -> Self {
            Self {
                handles: Vec::new(),
                settings: SoundSettings::default(),
                last_played: HashMap::new(),
            }
        }
    }

    /// The table is indexed by the cue's discriminant, so a cue with no row would
    /// panic on the first shot of a match rather than fail here.
    #[test]
    fn every_cue_has_a_row_in_the_table() {
        assert_eq!(SoundCue::ALL.len(), SOUNDS.len());
        for cue in SoundCue::ALL {
            let _ = cue.def();
        }
    }

    /// A cue whose file is not there is silent in game and loud in the log, which is
    /// a poor way to find out. Tests run from the crate root, so `assets/` is here.
    #[test]
    fn every_cue_names_a_file_that_is_there() {
        for cue in SoundCue::ALL {
            let path = std::path::Path::new("assets").join(cue.def().path);
            assert!(
                path.exists(),
                "the cue for {:?} names {path:?}, which is not there",
                cue.def().path
            );
        }
    }

    /// The rate limit holds one cue to its interval, per source: a second shot from
    /// the same gun inside the gap is dropped, another player's gun is not.
    #[test]
    fn the_rate_limit_holds_a_cue_to_its_interval() {
        let mut sound = Sound::bare();
        let gap = SoundCue::SmgFire.def().min_interval as f64;
        assert!(sound.allows(SoundCue::SmgFire, SoundSource::LOCAL, 1.0));
        assert!(!sound.allows(SoundCue::SmgFire, SoundSource::LOCAL, 1.0 + gap / 2.0));
        assert!(sound.allows(SoundCue::SmgFire, SoundSource::LOCAL, 1.0 + gap));
        // someone else's gun is a different source, and not held back by yours
        assert!(sound.allows(
            SoundCue::SmgFire,
            SoundSource::entity(Entity::PLACEHOLDER),
            1.0
        ));
    }
}
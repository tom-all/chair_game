//! The client plugin: connects to the server, reports the local player's pose every
//! physics tick, draws the other players a little in the past (interpolated between
//! poses the server stamped with its clock), and follows the server's word on health.
//!
//! The plugin is dormant until the [`NetModeChoice`] resource says `Client(addr)`: the
//! startup menu sets that at runtime, so the link entity is spawned from an `Update`
//! system rather than at startup.

use bevy::prelude::*;
use bevy_fps_controller::controller::{FpsController, LogicalPlayer};
use bevy_rapier3d::prelude::Velocity;
use lightyear::prelude::*;
use lightyear::prelude::client::*;

use crate::health::Health;
use crate::net::history::{Pose, PoseHistory};
use crate::net::protocol::{
    HealthChanged, HitConfirmed, NetPose, PlayerId, PlayerInput, PlayerKilled,
    PlayerStateChannel, SoundEvent, SpawnAt,
};
use crate::net::{NetClock, NetModeChoice, TICK_HZ};
use crate::sound;

/// How far in the past other players are drawn, in seconds. They are drawn between two
/// poses already received, never guessed ahead, so this has to cover the gap between
/// two poses (1/64 s) plus network jitter and a lost packet. 50 ms is about three pose
/// gaps: one lost pose still leaves a pair to blend between. Lower feels more current
/// (~35 ms suits a LAN); higher (~100 ms) rides out a jittery connection without hitches.
pub const INTERPOLATION_DELAY: f64 = 0.05;
/// How quickly the estimate of the server's clock follows new poses: a small step each
/// time, so one late packet doesn't jerk every player on screen.
const CLOCK_SMOOTHING: f64 = 0.05;
/// An estimate off by more than this is thrown away and restarted (first connection, a
/// stall): easing back from that far would take seconds.
const CLOCK_RESYNC: f64 = 0.25;

/// The character model shown for a remote player, following the replicated state.
const PLAYER_MODEL: &str = "models/character1.glb";
/// The model's origin is at its feet, but the replicated position is the player's
/// collider center, so drop it by the collider's half-height (1.5, see player.rs)
/// to put its feet on the ground.
const MODEL_Y_OFFSET: f32 = -1.5;

/// The gun model shown in a remote player's outstretched hand. It is the same file
/// as the first-person viewmodel, but that one is a child of the camera and is left
/// untouched; this copy is only what other players see.
const GUN_MODEL: &str = "models/weapon1.glb";
/// Where the outstretched hand is, in the character model's local space: the far
/// end of the outstretched arm (the Cube.005 node in models/character1.glb).
const HAND_POSITION: Vec3 = Vec3::new(0.45, 2.3, -0.7);
/// The gun model's centre in its own file space (models/weapon1.glb), so the gun
/// can be lined up with the hand.
const GUN_FILE_CENTER: Vec3 = Vec3::new(0.273, -0.12, -0.159);
/// The gun model is tiny in its file (it is made for the first-person view, where
/// it sits close to the camera); scale it up so it reads at a distance.
const GUN_SCALE: f32 = 6.0;

/// How long the hit marker shows after a confirmed hit, in seconds.
const HIT_MARKER_SECONDS: f32 = 0.15;

/// The client's view of the server's clock, and the moment of it the other players are
/// being drawn at.
#[derive(Resource, Default, Debug)]
pub struct NetView {
    /// Server time minus local time, as best estimated from the poses received.
    pub clock_offset: Option<f64>,
    /// The server time the other players are drawn at this frame: a shot fired now is
    /// checked against them as they were then (see server.rs).
    pub view_time: Option<f64>,
}

/// Remote players the server has just replicated to this client.
type NewRemotePlayers<'w, 's> =
    Query<'w, 's, (Entity, &'static NetPose), (Added<PlayerId>, With<Remote>)>;
/// Remote players whose pose the server has just updated.
type UpdatedRemotePoses<'w, 's> = Query<
    'w,
    's,
    (&'static NetPose, &'static mut PoseHistory),
    (Changed<NetPose>, With<Remote>),
>;
/// The client link's connection state: connected, connecting, disconnected.
type LinkState<'w, 's> =
    Query<'w, 's, (Has<Connected>, Has<Connecting>, Has<Disconnected>), With<Client>>;

/// Adds the networking client to the app. Dormant until `NetModeChoice` is `Client`.
pub struct NetClientPlugin;

impl Plugin for NetClientPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ClientPlugins {
            tick_duration: core::time::Duration::from_secs_f64(1.0 / TICK_HZ),
        })
        .add_plugins(crate::net::protocol::ProtocolPlugin)
        // The sounds the server relays are played through the sound table, so the
        // plugin brings its own copy (init_resource is a no-op if SoundPlugin added
        // it first). It needs AudioSource registered already: AudioPlugin does that
        // in the game, the test apps by hand. Never init_asset it here: a second
        // init_asset swaps out Assets<AudioSource> under clips already loading, and
        // the game panics in bevy_asset the moment they land.
        .init_resource::<sound::Sound>()
        .init_resource::<NetView>()
        .insert_resource(NetClock::wall())
        .add_systems(Startup, (spawn_status_text, spawn_hit_marker))
        .add_systems(Update, (spawn_client, update_status_text))
        // Once per physics tick, after the physics moved the player: the server sees
        // every position the body takes, at the rate it takes them.
        .add_systems(FixedPostUpdate, send_player_input)
        // Before the shot is fired: a shot this frame is aimed at the players as drawn
        // this frame.
        .add_systems(
            Update,
            (spawn_remote_players, record_remote_poses, interpolate_remote_players)
                .chain()
                .before(crate::weapon::fire_tracer),
        )
        // Before the respawn system, so a death heard of here is respawned this frame.
        .add_systems(
            Update,
            (apply_health_changed, apply_player_killed)
                .chain()
                .before(crate::health::respawn_dead_players),
        )
        .add_systems(Update, (update_hit_marker, apply_spawn_at, play_relayed_sounds));
    }
}

/// Spawn the client link entity and connect, once the menu has chosen `Client`.
fn spawn_client(
    mut commands: Commands,
    choice: Res<NetModeChoice>,
    existing: Query<Entity, With<Client>>,
) {
    let NetModeChoice::Client(addr) = *choice else {
        return;
    };
    if !existing.is_empty() {
        return;
    }
    let client = commands
        .spawn((
            Client,
            RawClient,
            Link::default(),
            UdpIo::default(),
            ReplicationReceiver,
            LocalAddr("0.0.0.0:0".parse().unwrap()),
            PeerAddr(addr),
        ))
        .id();
    commands.trigger(Connect { entity: client });
}

/// Report the local player's pose to the server, once connected.
fn send_player_input(
    mut links: Query<&mut MessageSender<PlayerInput>, (With<Client>, With<Connected>)>,
    player: Single<(&Transform, &FpsController), With<LogicalPlayer>>,
) {
    let input = PlayerInput {
        position: player.0.translation,
        yaw: player.1.yaw,
    };
    for mut sender in &mut links {
        sender.send::<PlayerStateChannel>(input);
    }
}

/// Give each newly-replicated remote player what it needs to be drawn: a transform the
/// interpolation drives, a pose history to interpolate through, and the character model
/// (with the gun in its outstretched hand) as a child, so it goes when they go.
fn spawn_remote_players(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    players: NewRemotePlayers,
) {
    // The gun sits in the outstretched hand, pointing forward: the gun points -Z in
    // its file and the arm points -Z in the model, so no rotation is needed.
    let gun_transform = Transform {
        translation: HAND_POSITION - GUN_FILE_CENTER * GUN_SCALE,
        rotation: Quat::IDENTITY,
        scale: Vec3::splat(GUN_SCALE),
    };
    for (entity, pose) in &players {
        // try_: the server may already have removed them again this frame.
        commands.entity(entity).try_insert((
            //named, so a debug dump of named entities shows where each client draws the others
            Name::new("remote player"),
            Transform {
                translation: pose.position,
                rotation: Quat::from_rotation_y(pose.yaw),
                ..default()
            },
            Visibility::default(),
            PoseHistory::default(),
            children![(
                RemoteModel,
                WorldAssetRoot(
                    asset_server.load(GltfAssetLabel::Scene(0).from_asset(PLAYER_MODEL))
                ),
                Transform::from_translation(Vec3::Y * MODEL_Y_OFFSET),
                children![(
                    WorldAssetRoot(
                        asset_server.load(GltfAssetLabel::Scene(0).from_asset(GUN_MODEL))
                    ),
                    gun_transform,
                )],
            )],
        ));
    }
}

/// Marks a remote player's character model (the child of the player entity).
#[derive(Component)]
pub struct RemoteModel;

/// File each pose the server sends into that player's history, and keep the estimate of
/// the server's clock up to date from it.
fn record_remote_poses(
    time: Res<Time>,
    clock: Res<NetClock>,
    mut view: ResMut<NetView>,
    mut players: UpdatedRemotePoses,
) {
    let now = clock.now(&time);
    for (pose, mut history) in &mut players {
        history.push(
            pose.time,
            Pose {
                position: pose.position,
                yaw: pose.yaw,
            },
        );
        // The pose left the server a moment ago: server time minus local time, give or
        // take the trip. Smoothed, so the trip's jitter averages out.
        let sample = pose.time - now;
        view.clock_offset = Some(match view.clock_offset {
            Some(offset) if (sample - offset).abs() < CLOCK_RESYNC => {
                offset + (sample - offset) * CLOCK_SMOOTHING
            }
            _ => sample,
        });
    }
}

/// Draw every remote player where they were [`INTERPOLATION_DELAY`] ago on the server's
/// clock, blended between the two poses either side of that moment.
fn interpolate_remote_players(
    time: Res<Time>,
    clock: Res<NetClock>,
    mut view: ResMut<NetView>,
    mut players: Query<(&PoseHistory, &mut Transform), With<Remote>>,
) {
    let Some(offset) = view.clock_offset else {
        return;
    };
    let view_time = clock.now(&time) + offset - INTERPOLATION_DELAY;
    view.view_time = Some(view_time);
    for (history, mut transform) in &mut players {
        if let Some(pose) = history.sample(view_time) {
            transform.translation = pose.position;
            transform.rotation = Quat::from_rotation_y(pose.yaw);
        }
    }
}

/// The server says where this player starts: move there, as a respawn would.
fn apply_spawn_at(
    mut links: Query<&mut MessageReceiver<SpawnAt>, With<Client>>,
    mut players: Query<(&mut Transform, &mut Velocity, &mut FpsController), With<LogicalPlayer>>,
) {
    for mut link in &mut links {
        for spawn in link.receive() {
            for (mut transform, mut velocity, mut controller) in &mut players {
                crate::health::teleport(
                    &mut transform,
                    &mut velocity,
                    &mut controller,
                    spawn.position,
                );
            }
        }
    }
}

/// The server changed this player's health without killing them: show its number.
fn apply_health_changed(
    mut links: Query<&mut MessageReceiver<HealthChanged>, With<Client>>,
    mut healths: Query<&mut Health, With<LogicalPlayer>>,
) {
    for mut link in &mut links {
        for changed in link.receive() {
            for mut health in &mut healths {
                health.current = changed.current.clamp(0.0, health.max);
            }
        }
    }
}

/// A client whose player was killed by another: drop the local player to zero
/// health and let the usual respawn system (health.rs, which runs after this)
/// put them back at the spawn point — the same path a local death takes.
fn apply_player_killed(
    mut links: Query<&mut MessageReceiver<PlayerKilled>, With<Client>>,
    mut healths: Query<&mut Health, With<LogicalPlayer>>,
) {
    for mut link in &mut links {
        for _ in link.receive() {
            for mut health in &mut healths {
                health.current = 0.0;
            }
        }
    }
}

/// A sound another player made, relayed by the server: play it from where they were.
/// The server never sends a client the sounds that client itself made — it played
/// them at its ear the frame it acted (see sound.rs) — so nothing here has to check
/// whether it was you.
fn play_relayed_sounds(
    mut commands: Commands,
    time: Res<Time>,
    clock: Res<NetClock>,
    mut sounds: ResMut<sound::Sound>,
    mut links: Query<&mut MessageReceiver<SoundEvent>, With<Client>>,
    players: Query<(Entity, &PlayerId)>,
) {
    let now = clock.now(&time);
    for mut link in &mut links {
        for event in link.receive() {
            // The rate limit is per source, so a player's sounds are told apart by the
            // entity this machine draws them on. One that has not arrived yet shares
            // the tag for ownerless sounds.
            let source = event
                .source
                .and_then(|id| players.iter().find(|(_, player_id)| **player_id == id))
                .map(|(entity, _)| sound::SoundSource::entity(entity))
                .unwrap_or(sound::SoundSource::WORLD);
            sounds.play_at(&mut commands, now, event.cue, source, event.position);
        }
    }
}

/// The hit marker around the crosshair: four short ticks, shown for a moment when the
/// server confirms a hit.
#[derive(Component, Default)]
struct HitMarker {
    seconds_left: f32,
}

/// Spawn the (hidden) hit marker: four small squares at the corners of the crosshair.
fn spawn_hit_marker(mut commands: Commands) {
    let tick = |left: f32, top: f32| {
        (
            Node {
                position_type: PositionType::Absolute,
                left: px(left),
                top: px(top),
                width: px(4),
                height: px(4),
                ..default()
            },
            BackgroundColor(Color::WHITE),
        )
    };
    commands.spawn((
        Node {
            width: percent(100),
            height: percent(100),
            position_type: PositionType::Absolute,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        children![(
            HitMarker::default(),
            Visibility::Hidden,
            Node {
                width: px(28),
                height: px(28),
                ..default()
            },
            children![tick(0.0, 0.0), tick(24.0, 0.0), tick(0.0, 24.0), tick(24.0, 24.0)],
        )],
    ));
}

/// Show the hit marker when the server confirms a hit: white on the body, yellow on the
/// head, red for the kill.
fn update_hit_marker(
    time: Res<Time>,
    mut links: Query<&mut MessageReceiver<HitConfirmed>, With<Client>>,
    mut markers: Query<(&mut HitMarker, &mut Visibility, &Children)>,
    mut colors: Query<&mut BackgroundColor>,
) {
    let mut confirmed: Option<HitConfirmed> = None;
    for mut link in &mut links {
        for hit in link.receive() {
            // The strongest of the frame's hits wins the colour.
            if confirmed.is_none_or(|c| (hit.killed, hit.headshot) > (c.killed, c.headshot)) {
                confirmed = Some(hit);
            }
        }
    }
    for (mut marker, mut visibility, children) in &mut markers {
        if let Some(hit) = confirmed {
            marker.seconds_left = HIT_MARKER_SECONDS;
            let color = if hit.killed {
                Color::srgb(1.0, 0.2, 0.2)
            } else if hit.headshot {
                Color::srgb(1.0, 0.85, 0.0)
            } else {
                Color::WHITE
            };
            for child in children {
                if let Ok(mut background) = colors.get_mut(*child) {
                    background.0 = color;
                }
            }
        } else {
            marker.seconds_left = (marker.seconds_left - time.delta_secs()).max(0.0);
        }
        *visibility = if marker.seconds_left > 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
}

/// The status text shown top-left, below the debug HUD.
#[derive(Component)]
struct StatusText;

/// Spawn the status text entity (empty until a client link exists).
fn spawn_status_text(mut commands: Commands) {
    commands.spawn((
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(20.0),
            ..default()
        },
        TextColor(Color::srgb(1.0, 1.0, 1.0)),
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(110.0),
            left: Val::Px(10.0),
            ..default()
        },
        StatusText,
    ));
}

/// Show the link's connection state: Connecting / Connected / Disconnected.
fn update_status_text(
    links: LinkState,
    mut text: Single<&mut Text, With<StatusText>>,
) {
    let Some((connected, connecting, disconnected)) = links.iter().next() else {
        text.0 = String::new();
        return;
    };
    text.0 = if connected {
        "Connected".to_string()
    } else if connecting {
        "Connecting...".to_string()
    } else if disconnected {
        "Disconnected".to_string()
    } else {
        String::new()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::NetModeChoice;
    use bevy::time::TimeUpdateStrategy;
    use std::time::Duration;

    fn client_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(bevy::state::app::StatesPlugin)
            .add_plugins(bevy::asset::AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            //the real game gets this from AudioPlugin
            .init_asset::<AudioSource>()
            .add_plugins(NetClientPlugin)
            .insert_resource(NetModeChoice::Idle);
        app
    }

    /// Count the link entities (those carrying a `Client` component).
    fn link_count(world: &mut World) -> usize {
        world
            .query::<Entity>()
            .iter(world)
            .filter(|&e| world.get::<Client>(e).is_some())
            .count()
    }

    #[test]
    fn does_not_spawn_client_while_idle() {
        let mut app = client_app();
        app.finish();
        app.update();
        assert_eq!(link_count(app.world_mut()), 0);
    }

    #[test]
    fn spawns_client_when_choice_is_client() {
        let mut app = client_app();
        app.insert_resource(NetModeChoice::Client("127.0.0.1:5000".parse().unwrap()));
        app.finish();
        app.update();
        assert_eq!(link_count(app.world_mut()), 1);
    }

    #[test]
    fn does_not_spawn_client_when_standalone() {
        let mut app = client_app();
        app.insert_resource(NetModeChoice::Standalone);
        app.finish();
        app.update();
        assert_eq!(link_count(app.world_mut()), 0);
    }

    #[test]
    fn does_not_double_spawn() {
        let mut app = client_app();
        app.insert_resource(NetModeChoice::Client("127.0.0.1:5000".parse().unwrap()));
        app.finish();
        app.update();
        app.update();
        assert_eq!(link_count(app.world_mut()), 1);
    }

    /// An app with just the remote-player systems, time advancing 1/64 s a frame.
    fn remote_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(bevy::transform::TransformPlugin)
            .add_plugins(bevy::asset::AssetPlugin::default())
            .init_asset::<WorldAsset>()
            .init_resource::<NetView>()
            .insert_resource(NetClock::Game)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
                1.0 / 64.0,
            )))
            .add_systems(
                Update,
                (spawn_remote_players, record_remote_poses, interpolate_remote_players)
                    .chain(),
            );
        app
    }

    #[test]
    fn a_remote_player_gets_its_model_with_the_gun_in_hand() {
        let mut app = remote_app();
        // A remote player, as the server would replicate it.
        let player = app
            .world_mut()
            .spawn((
                PlayerId(PeerId::Entity(1)),
                Remote,
                NetPose {
                    time: 0.0,
                    position: Vec3::new(1.0, 1.625, 6.0),
                    yaw: 0.0,
                },
            ))
            .id();
        app.update();

        let world = app.world_mut();
        let children = world
            .entity(player)
            .get::<Children>()
            .expect("the remote player should have its model as a child");
        assert_eq!(children.len(), 1);
        let model = children[0];
        assert!(world.entity(model).contains::<RemoteModel>());
        // The model's feet go on the ground: the collider centre is 1.5 above them.
        let model_transform = world.entity(model).get::<Transform>().unwrap();
        assert_eq!(model_transform.translation, Vec3::Y * MODEL_Y_OFFSET);
        // The model has exactly one child: the gun, scaled up from its file size.
        let gun = world.entity(model).get::<Children>().expect("the gun")[0];
        assert!(world.entity(gun).contains::<WorldAssetRoot>());
        let gun_transform = world.entity(gun).get::<Transform>().unwrap();
        assert!((gun_transform.scale - Vec3::splat(GUN_SCALE)).length() < f32::EPSILON);
    }

    #[test]
    fn remote_players_move_smoothly_between_poses_in_the_past() {
        let mut app = remote_app();
        let player = app
            .world_mut()
            .spawn((
                PlayerId(PeerId::Entity(1)),
                Remote,
                NetPose {
                    time: 0.0,
                    position: Vec3::ZERO,
                    yaw: 0.0,
                },
            ))
            .id();
        // The server reports the player walking along +x at 1 m per 1/64 s tick, one
        // pose a frame, its clock exactly matching ours.
        let mut xs = Vec::new();
        for tick in 1..=40 {
            app.update();
            let server_time = app.world().resource::<Time>().elapsed_secs_f64();
            app.world_mut().entity_mut(player).insert(NetPose {
                time: server_time,
                position: Vec3::new(tick as f32, 0.0, 0.0),
                yaw: 0.0,
            });
            xs.push(app.world().get::<Transform>(player).unwrap().translation.x);
        }
        // Drawn INTERPOLATION_DELAY (3.2 ticks) behind the newest pose, give or take
        // the frame the pose takes to be filed.
        let newest = 40.0;
        let drawn = *xs.last().unwrap();
        let behind = newest - drawn;
        assert!(
            (2.8..=5.3).contains(&behind),
            "drawn at x {drawn}, {behind} m behind the newest pose"
        );
        // And it only ever moves forward, never jumping back.
        assert!(xs.windows(2).all(|w| w[1] >= w[0]), "{xs:?}");
    }
}

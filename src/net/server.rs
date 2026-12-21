//! The headless server: listens for clients, gives each one a replicated player entity,
//! stamps each client's reported pose with the server clock and replicates it to the
//! others, and decides every shot: it rewinds the other players to the moment the
//! shooter saw (lag compensation), tests the ray against them, and owns everyone's
//! health.

use std::net::SocketAddr;

use bevy::app::ScheduleRunnerPlugin;
use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use lightyear::prelude::*;
use lightyear::prelude::server::*;

use crate::health::Health;
use crate::hitbox::ray_hit_player;
use crate::net::history::{Pose, PoseHistory, TELEPORT_DISTANCE};
use crate::net::protocol::{
    HealthChanged, HitConfirmed, NetPose, PlayerEventChannel, PlayerId, PlayerInput,
    PlayerKilled, ShotFired, SoundEvent, SpawnAt,
};
use crate::net::{NetClock, SERVER_LISTEN_ADDR, TICK_HZ};
use crate::sound::SoundNet;
use crate::weapon::{HEADSHOT_MULTIPLIER, MAX_TOI, WEAPONS};

/// The furthest back a shot may rewind the other players, in seconds. Covers the
/// interpolation delay plus a ~250 ms round trip; a shooter lagging worse than that
/// has to lead their targets, rather than everyone else being shot behind cover.
pub const MAX_REWIND: f64 = 0.3;
/// How far a shot's origin may sit from where the server last saw the shooter. The
/// camera is a little above the collider centre, and the shooter keeps moving while
/// the shot travels; anything further is not a shot from that player.
const MAX_ORIGIN_OFFSET: f32 = 3.0;
/// After a kill, hits on the victim are ignored for this long: their client has to hear
/// about the death and respawn before the server sees them move, and shots at the
/// corpse in the meantime must not count.
const RESPAWN_PROTECTION: f64 = 0.5;
/// A client the server hasn't heard from for this long is gone. Clients report their
/// pose 64 times a second, so this is hundreds of missed packets: a crash, a closed
/// window, a pulled cable. The raw UDP link has no handshake to say so itself, and
/// without this everyone else would keep seeing (and shooting) a statue.
pub const CLIENT_TIMEOUT: f64 = 5.0;
/// How early a shot may arrive on the weapon's schedule, in seconds: the network
/// bunches packets up, so two shots fired 100 ms apart can arrive 20 ms apart. Over any
/// longer stretch the weapon's rate still holds exactly.
const FIRE_RATE_SLACK: f64 = 0.15;

/// The player entity for a connected client, stored on the client's link entity.
#[derive(Component)]
struct PlayerEntity(Entity);

/// The link entity of the client a player belongs to: how the server reaches them.
#[derive(Component)]
struct PlayerLink(Entity);

/// When each weapon is next due to fire, on the server's clock: a client firing faster
/// than the weapon allows is ignored. Paced by the server's own clock, never the
/// client's, so a client can't fake its way past it.
#[derive(Component)]
struct ShotPacing([f64; WEAPONS.len()]);

/// Hits on this player are ignored until server time `0`: they were just killed.
#[derive(Component)]
struct RespawnProtection(f64);

/// A spawn the server has chosen for a newly connected client and has yet to tell it.
#[derive(Component)]
struct PendingSpawn(Vec3);

/// Server time the player's client was last heard from.
#[derive(Component)]
struct LastHeard(f64);

/// The address the server listens on.
#[derive(Resource)]
struct ListenAddr(SocketAddr);

/// Build the headless server app, listening on `listen_addr`.
pub fn build_server_app(listen_addr: SocketAddr) -> App {
    let mut app = App::new();
    app.insert_resource(ListenAddr(listen_addr))
        .insert_resource(NetClock::wall())
        // Default MinimalPlugins runs with no wait, spinning a core at 100%.
        .add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(
            core::time::Duration::from_secs_f64(1.0 / TICK_HZ),
        )))
        .add_plugins(StatesPlugin)
        .add_plugins(ServerPlugins {
            tick_duration: core::time::Duration::from_secs_f64(1.0 / TICK_HZ),
        })
        .add_plugins(crate::net::protocol::ProtocolPlugin)
        .add_systems(Startup, spawn_server)
        .add_observer(on_client_connected)
        .add_observer(on_client_disconnected)
        //movement first: a shot that arrives with the shooter's newest pose is checked
        //against it
        .add_systems(
            Update,
            (send_pending_spawns, apply_client_input, apply_shots, drop_silent_clients).chain(),
        );
    app
}

/// Build and run the headless server app on the default listen address.
pub fn run_server() {
    build_server_app(SERVER_LISTEN_ADDR.parse().unwrap()).run();
}

/// Spawn the server link entity and start listening.
fn spawn_server(mut commands: Commands, listen_addr: Res<ListenAddr>) {
    let server = commands
        .spawn((RawServer, ServerUdpIo, LocalAddr(listen_addr.0)))
        .id();
    commands.trigger(Start { entity: server });
}

/// When a client connects, enable replication on its link and spawn its player entity.
fn on_client_connected(
    trigger: On<Add<Connected>>,
    time: Res<Time>,
    clock: Res<NetClock>,
    mut commands: Commands,
    link: Query<&RemoteId, With<ClientOf>>,
    players: Query<&NetPose>,
) {
    let Ok(remote_id) = link.get(trigger.entity) else {
        return;
    };
    let client_id = remote_id.0;
    let now = clock.now(&time);
    // Start away from everyone already playing; the client is told where in
    // send_pending_spawns.
    let spawn = crate::player::pick_spawn(players.iter().map(|pose| pose.position));
    // This link can now send replication data to the client.
    commands.entity(trigger.entity).insert(ReplicationSender);
    // The client's player, replicated to everyone except the client itself (it renders
    // its own local player instead). Health, history and the rest stay server-side.
    let mut history = PoseHistory::default();
    history.push(
        now,
        Pose {
            position: spawn,
            yaw: 0.0,
        },
    );
    let player = commands
        .spawn((
            NetPose {
                time: now,
                position: spawn,
                yaw: 0.0,
            },
            PlayerId(client_id),
            Health::full(),
            history,
            PlayerLink(trigger.entity),
            LastHeard(now),
            ShotPacing([f64::NEG_INFINITY; WEAPONS.len()]),
            Replicate::to_clients(NetworkTarget::AllExceptSingle(client_id)),
        ))
        .id();
    commands
        .entity(trigger.entity)
        .try_insert((PlayerEntity(player), PendingSpawn(spawn)));
}

/// Tell each newly connected client where its player starts.
fn send_pending_spawns(
    mut commands: Commands,
    mut links: Query<(Entity, &PendingSpawn, &mut MessageSender<SpawnAt>)>,
) {
    for (link, spawn, mut sender) in &mut links {
        sender.send::<PlayerEventChannel>(SpawnAt { position: spawn.0 });
        commands.entity(link).try_remove::<PendingSpawn>();
    }
}

/// When a client goes away, so does its player: otherwise everyone else keeps seeing
/// (and shooting) a statue where they last stood. Despawning a replicated entity
/// despawns it on every client too.
fn on_client_disconnected(
    trigger: On<Remove<Connected>>,
    mut commands: Commands,
    links: Query<&PlayerEntity>,
) {
    if let Ok(player) = links.get(trigger.entity) {
        commands.entity(player.0).try_despawn();
        commands.entity(trigger.entity).try_remove::<PlayerEntity>();
    }
}

/// Drop every client that has gone silent for [`CLIENT_TIMEOUT`]: its player leaves
/// everyone's screen, and its link goes too, so if it was only stalled it comes back
/// as a fresh connection with a fresh player.
fn drop_silent_clients(
    time: Res<Time>,
    clock: Res<NetClock>,
    mut commands: Commands,
    players: Query<(Entity, &LastHeard, &PlayerLink)>,
) {
    let now = clock.now(&time);
    for (player, last_heard, link) in &players {
        if now - last_heard.0 > CLIENT_TIMEOUT {
            commands.entity(player).try_despawn();
            commands.entity(link.0).try_despawn();
        }
    }
}

/// Stamp each client's newest reported pose with the server clock: that is what the
/// other clients interpolate between, and what a shot rewinds through.
fn apply_client_input(
    time: Res<Time>,
    clock: Res<NetClock>,
    mut links: Query<(&PlayerEntity, &mut MessageReceiver<PlayerInput>)>,
    mut players: Query<(&mut NetPose, &mut PoseHistory, &mut LastHeard)>,
) {
    let now = clock.now(&time);
    for (player_entity, mut receiver) in &mut links {
        // Several may arrive in one server tick: only the newest matters.
        let Some(input) = receiver.receive().last() else {
            continue;
        };
        let Ok((mut pose, mut history, mut last_heard)) = players.get_mut(player_entity.0)
        else {
            continue;
        };
        last_heard.0 = now;
        // A jump no movement makes is a respawn: forget the old life, so no rewound shot
        // can land on where the corpse stood.
        if history
            .latest()
            .is_some_and(|(_, last)| last.position.distance(input.position) > TELEPORT_DISTANCE)
        {
            history.clear();
        }
        *pose = NetPose {
            time: now,
            position: input.position,
            yaw: input.yaw,
        };
        history.push(
            now,
            Pose {
                position: input.position,
                yaw: input.yaw,
            },
        );
    }
}

/// Decide every shot the clients reported. Each one is checked (a real weapon, fired no
/// faster than it allows, from where the shooter stands), then every other player is
/// put back where they were at the moment the shooter saw — lag compensation — and the
/// nearest one the ray crosses before the shooter's wall takes the damage.
//a Bevy system takes one parameter per resource and query it reads
#[allow(clippy::too_many_arguments)]
fn apply_shots(
    time: Res<Time>,
    clock: Res<NetClock>,
    mut commands: Commands,
    mut links: Query<(Entity, &PlayerEntity, &mut MessageReceiver<ShotFired>)>,
    mut shooters: Query<(&NetPose, &PlayerId, &mut ShotPacing)>,
    // every player's link, so a sound can reach everyone but the one who made it
    mut listeners: Query<(&PlayerEntity, &mut MessageSender<SoundEvent>)>,
    targets: Query<(Entity, &PoseHistory, Option<&RespawnProtection>), With<PlayerId>>,
    mut healths: Query<(&mut Health, &PlayerLink)>,
    mut senders: Query<(
        &mut MessageSender<HitConfirmed>,
        &mut MessageSender<HealthChanged>,
        &mut MessageSender<PlayerKilled>,
    )>,
) {
    let now = clock.now(&time);
    for (link, player, mut receiver) in &mut links {
        for shot in receiver.receive() {
            let Ok((shooter_pose, shooter_id, mut pacing)) = shooters.get_mut(player.0) else {
                continue;
            };
            if !shot_is_plausible(&shot, shooter_pose, &mut pacing, now) {
                continue;
            }
            // Everyone but the shooter hears the shot, from where the server saw them
            // stand: shot.origin is the client's own word, and a liar could put a
            // gunshot anywhere on the map. The shooter's own clip already played at
            // their ear the frame they fired (see weapon.rs), so it is not sent back.
            if let Some(cue) = WEAPONS.get(shot.weapon as usize).and_then(|def| def.fire_cue)
                && cue.def().net == SoundNet::Relay
            {
                for (other, mut sender) in &mut listeners {
                    if other.0 == player.0 {
                        continue;
                    }
                    sender.send::<PlayerEventChannel>(SoundEvent {
                        cue,
                        source: Some(*shooter_id),
                        position: shooter_pose.position,
                    });
                }
            }
            // Rewind to what the shooter saw, but no further back than MAX_REWIND.
            let rewind_to = shot.view_time.clamp(now - MAX_REWIND, now);
            let reach = shot.max_distance.clamp(0.0, MAX_TOI);
            let direction = shot.direction.normalize();
            let hit = targets
                .iter()
                .filter(|(entity, _, _)| *entity != player.0)
                .filter(|(_, _, protection)| protection.is_none_or(|p| now >= p.0))
                .filter_map(|(entity, history, _)| {
                    let pose = history.sample(rewind_to)?;
                    let (toi, headshot) =
                        ray_hit_player(shot.origin, direction, reach, pose.position)?;
                    Some((toi, entity, headshot))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, victim, headshot)) = hit {
                let def = &WEAPONS[shot.weapon as usize];
                let damage = def.damage * if headshot { HEADSHOT_MULTIPLIER } else { 1.0 };
                // Damage now, so a second shot in the same batch sees the first.
                let Ok((mut health, victim_link)) = healths.get_mut(victim) else {
                    continue;
                };
                let killed = health.damage(damage);
                let victim_link = victim_link.0;
                if killed {
                    // On their feet at once with full health; their own client puts
                    // them back at the spawn point when it hears.
                    health.current = health.max;
                    commands
                        .entity(victim)
                        .try_insert(RespawnProtection(now + RESPAWN_PROTECTION));
                    if let Ok((_, _, mut killed_sender)) = senders.get_mut(victim_link) {
                        killed_sender.send::<PlayerEventChannel>(PlayerKilled);
                    }
                } else if let Ok((_, mut health_sender, _)) = senders.get_mut(victim_link) {
                    health_sender.send::<PlayerEventChannel>(HealthChanged {
                        current: health.current,
                    });
                }
                if let Ok((mut confirm, _, _)) = senders.get_mut(link) {
                    confirm.send::<PlayerEventChannel>(HitConfirmed { headshot, killed });
                }
            }
        }
    }
}

/// A shot the server will consider: a real weapon, a sane ray, from near where the
/// shooter stands, and no faster than the weapon fires. Books its slot in the weapon's
/// schedule when it passes.
fn shot_is_plausible(shot: &ShotFired, shooter: &NetPose, pacing: &mut ShotPacing, now: f64) -> bool {
    let Some(def) = WEAPONS.get(shot.weapon as usize) else {
        return false;
    };
    if !shot.direction.is_finite()
        || shot.direction.length_squared() < 0.5
        || !shot.origin.is_finite()
        || !shot.view_time.is_finite()
    {
        return false;
    }
    if shot.origin.distance(shooter.position) > MAX_ORIGIN_OFFSET {
        return false;
    }
    // The weapon's schedule: each shot books the next slot one interval on. A shot may
    // come up to FIRE_RATE_SLACK early for its slot (packets bunch up), never more, so
    // the slack can't be saved up into a burst.
    let due = &mut pacing.0[shot.weapon as usize];
    if now < *due - FIRE_RATE_SLACK {
        return false;
    }
    *due = due.max(now) + 1.0 / def.fire_rate as f64;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use lightyear::prelude::PeerId;

    fn shot(weapon: u8, view_time: f64) -> ShotFired {
        ShotFired {
            origin: Vec3::ZERO,
            direction: Vec3::X,
            max_distance: 50.0,
            weapon,
            view_time,
        }
    }

    fn standing_at_origin() -> NetPose {
        NetPose::default()
    }

    fn fresh() -> ShotPacing {
        ShotPacing([f64::NEG_INFINITY; WEAPONS.len()])
    }

    #[test]
    fn shots_faster_than_the_weapon_fires_are_ignored() {
        let mut pacing = fresh();
        let pose = standing_at_origin();
        //the sniper fires every 4 s
        assert!(shot_is_plausible(&shot(1, 0.0), &pose, &mut pacing, 10.0));
        assert!(!shot_is_plausible(&shot(1, 0.0), &pose, &mut pacing, 11.0));
        assert!(shot_is_plausible(&shot(1, 0.0), &pose, &mut pacing, 14.0));
        //the SMG keeps its own schedule
        assert!(shot_is_plausible(&shot(0, 0.0), &pose, &mut pacing, 14.0));
    }

    #[test]
    fn shots_bunched_up_by_the_network_still_count() {
        let mut pacing = fresh();
        let pose = standing_at_origin();
        //SMG shots fired 100 ms apart, the second arriving only 20 ms after the first
        assert!(shot_is_plausible(&shot(0, 0.0), &pose, &mut pacing, 1.0));
        assert!(shot_is_plausible(&shot(0, 0.0), &pose, &mut pacing, 1.02));
        //the sniper's second shot arriving a little early on its 4 s schedule
        assert!(shot_is_plausible(&shot(1, 0.0), &pose, &mut pacing, 1.0));
        assert!(shot_is_plausible(&shot(1, 0.0), &pose, &mut pacing, 4.9));
    }

    #[test]
    fn the_slack_never_adds_up_to_a_faster_weapon() {
        let mut pacing = fresh();
        let pose = standing_at_origin();
        //a client hammering SMG shots every frame for a second gets the SMG's 10, plus
        //the one shot the slack lets in early
        let accepted = (0..64)
            .filter(|&frame| {
                shot_is_plausible(&shot(0, 0.0), &pose, &mut pacing, frame as f64 / 64.0)
            })
            .count();
        assert!((10..=12).contains(&accepted), "{accepted} shots in a second");
    }

    #[test]
    fn a_shot_from_far_away_or_an_unknown_weapon_is_ignored() {
        let mut pacing = fresh();
        let far = NetPose {
            position: Vec3::new(10.0, 0.0, 0.0),
            ..default()
        };
        assert!(!shot_is_plausible(&shot(0, 1.0), &far, &mut pacing, 1.0));
        assert!(!shot_is_plausible(&shot(99, 1.0), &standing_at_origin(), &mut pacing, 1.0));
        let mut bad = shot(0, 1.0);
        bad.direction = Vec3::NAN;
        assert!(!shot_is_plausible(&bad, &standing_at_origin(), &mut pacing, 1.0));
    }

    #[test]
    fn player_ids_compare_by_peer() {
        assert_eq!(PlayerId(PeerId::Entity(1)), PlayerId(PeerId::Entity(1)));
    }
}

//! Networking: the game can run standalone (default), as a headless server (`--server`),
//! or as a client (`--client [addr]`). The protocol is shared between the two.
//!
//! How it is built for a fast shooter, and why:
//! - **Movement is the client's.** Each client moves its own player with no delay and
//!   reports the pose every physics tick (64 Hz). The server has no map to simulate
//!   bodies against, so it trusts the pose; that keeps your own movement instant.
//! - **Other players are drawn in the past.** The server stamps each pose with its clock
//!   and replicates it; clients draw everyone [`client::INTERPOLATION_DELAY`] behind,
//!   blended between two poses they already have (history.rs). Smooth whatever the
//!   packets do, at the cost of seeing others ~50 ms late.
//! - **Hits are the server's, lag-compensated.** A client sends each shot with the
//!   moment its screen was showing; the server rewinds every other player to that moment
//!   (up to [`server::MAX_REWIND`]), tests the ray, and deals the damage from its own
//!   weapon table. What you hit on your screen is what counts, and a client can't claim
//!   damage it didn't do. The map is still the shooter's word (the server has none).
//! - **Health is the server's.** The victim's HUD follows `HealthChanged`, a kill sends
//!   `PlayerKilled`, the shooter gets `HitConfirmed` for the hit marker.

pub mod client;
pub mod history;
pub mod protocol;
pub mod server;

use std::net::SocketAddr;

use bevy::prelude::{Res, Resource, Time};

/// How the game runs: standalone (default), a headless server, or a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetMode {
    Standalone,
    Server,
    Client(SocketAddr),
}

/// What the player chose at the startup menu (or passed on the command line).
///
/// The menu sets this at runtime and the client plugin reads it each frame, so a client
/// can be spawned after the app has started. `Idle` means the menu is still open.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NetModeChoice {
    /// The menu is still open; nothing has been chosen yet.
    #[default]
    Idle,
    /// Play solo.
    Standalone,
    /// Join a friend's server.
    Client(SocketAddr),
}

/// The clock the netcode stamps and reads poses with, in seconds.
///
/// It is the wall clock, not the game's: a network clock must keep real time whatever
/// the game's own clock does (slow motion, a pause, the engine capping a long hitch, or
/// a scripted test run stepping 1/60 s a frame however fast frames really come). The
/// headless tests switch it to the game clock, which they step by hand.
#[derive(Resource, Clone, Copy, Debug)]
pub enum NetClock {
    /// Real seconds since this instant.
    Wall(std::time::Instant),
    /// The game's own elapsed time. Only the hand-stepped tests use it.
    #[cfg_attr(not(test), allow(dead_code))]
    Game,
}

impl NetClock {
    pub fn wall() -> Self {
        NetClock::Wall(std::time::Instant::now())
    }

    /// The current time on this clock.
    pub fn now(&self, time: &Res<Time>) -> f64 {
        match self {
            NetClock::Wall(start) => start.elapsed().as_secs_f64(),
            NetClock::Game => time.elapsed_secs_f64(),
        }
    }
}

/// Default server address for `--client` with no explicit address.
pub const DEFAULT_SERVER_ADDR: &str = "127.0.0.1:5000";

/// Address the server binds to.
pub const SERVER_LISTEN_ADDR: &str = "0.0.0.0:5000";

/// Network tick rate: the physics' fixed 64 Hz (see main.rs), so every step the body
/// takes is reported and the server runs at the same pace.
pub const TICK_HZ: f64 = 64.0;

impl NetMode {
    /// Parse the network mode from the command-line args.
    ///
    /// Scans all args (not just positional ones), so it coexists with other args at
    /// arg 1, such as a file path: the flag may come after it.
    pub fn from_args<I>(args: I) -> Self
    where
        I: IntoIterator<Item = String>,
    {
        let mut is_client = false;
        let mut client_addr: Option<SocketAddr> = None;
        let mut args = args.into_iter().peekable();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--server" => return NetMode::Server,
                "--client" => {
                    is_client = true;
                    // An address may follow; only consume it if it parses as one, so a
                    // stray non-address arg doesn't get swallowed.
                    if let Some(next) = args.peek()
                        && let Ok(addr) = next.parse::<SocketAddr>()
                    {
                        client_addr = Some(addr);
                        args.next();
                    }
                }
                _ => {}
            }
        }
        if is_client {
            let addr = client_addr
                .unwrap_or_else(|| DEFAULT_SERVER_ADDR.parse().unwrap());
            NetMode::Client(addr)
        } else {
            NetMode::Standalone
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_flags_is_standalone() {
        assert_eq!(NetMode::from_args(args(&[])), NetMode::Standalone);
        // A file path at arg 1 must not be mistaken for a flag.
        assert_eq!(
            NetMode::from_args(args(&["some/file.txt"])),
            NetMode::Standalone
        );
    }

    #[test]
    fn server_flag() {
        assert_eq!(NetMode::from_args(args(&["--server"])), NetMode::Server);
    }

    #[test]
    fn client_flag_uses_default_addr() {
        assert_eq!(
            NetMode::from_args(args(&["--client"])),
            NetMode::Client("127.0.0.1:5000".parse().unwrap())
        );
    }

    #[test]
    fn client_flag_with_addr() {
        assert_eq!(
            NetMode::from_args(args(&["--client", "10.0.0.5:6000"])),
            NetMode::Client("10.0.0.5:6000".parse().unwrap())
        );
    }

    #[test]
    fn client_flag_after_file_path() {
        // A file path is arg 1, the flag follows.
        assert_eq!(
            NetMode::from_args(args(&["some/file.txt", "--client"])),
            NetMode::Client("127.0.0.1:5000".parse().unwrap())
        );
    }

    #[test]
    fn client_flag_does_not_swallow_non_address() {
        // `--client foo` — "foo" is not an address, so the default is used and "foo"
        // is left alone.
        assert_eq!(
            NetMode::from_args(args(&["--client", "foo"])),
            NetMode::Client("127.0.0.1:5000".parse().unwrap())
        );
    }
}

/// Headless integration tests: a server and two clients over localhost UDP, advanced by
/// hand. They prove the full loops — movement → server → interpolated remote player, and
/// shot → lag-compensated hit → health and death — without a window or GPU.
#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::health::{Health, MAX_HEALTH};
    use crate::net::protocol::{NetPose, PlayerEventChannel, PlayerId, ShotFired};
    use crate::sound::SoundCue;
    use bevy::{asset::AssetPlugin, prelude::*, state::app::StatesPlugin, time::TimeUpdateStrategy};
    use bevy_fps_controller::controller::{FpsController, LogicalPlayer};
    use lightyear::prelude::{Client, MessageSender};
    use std::time::Duration;

    const TICK: Duration = Duration::from_nanos(1_000_000_000 / 64);
    /// The sniper's index in `weapon::WEAPONS`, and the SMG's.
    const SNIPER: u8 = 1;
    const SMG: u8 = 0;

    /// Build a minimal client app connected to `addr`, with a local player at `position`
    /// to report to the server.
    fn build_client_app(addr: std::net::SocketAddr, position: Vec3) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(StatesPlugin)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<WorldAsset>()
            //the real game gets this from AudioPlugin
            .init_asset::<AudioSource>()
            .add_plugins(client::NetClientPlugin)
            .insert_resource(NetModeChoice::Client(addr))
            .insert_resource(TimeUpdateStrategy::ManualDuration(TICK))
            .insert_resource(NetClock::Game);
        app.world_mut().spawn((
            LogicalPlayer,
            FpsController::default(),
            bevy_rapier3d::prelude::Velocity::zero(),
            Transform::from_translation(position),
            //the server's word on health lands here; the respawn system itself is
            //not part of this app
            Health::full(),
        ));
        app
    }

    /// A server and two clients, A and B, standing at `pos_a` and `pos_b`, connected
    /// and run long enough for each to see the other.
    struct Match {
        server: App,
        a: App,
        b: App,
        _turn: NetTestTurn,
    }

    /// The network tests take turns: each picks a free port by binding and releasing
    /// it, and two running at once can be handed the same one, so the second server
    /// fails to bind. Held for a test's whole run.
    type NetTestTurn = std::sync::MutexGuard<'static, ()>;

    fn take_turn() -> NetTestTurn {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        // A failed test poisons the lock; the next one may still run.
        TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    impl Match {
        fn new(pos_a: Vec3, pos_b: Vec3) -> Self {
            let turn = take_turn();
            let listen: std::net::SocketAddr =
                format!("127.0.0.1:{}", free_port()).parse().unwrap();
            let mut server = server::build_server_app(listen);
            server.insert_resource(TimeUpdateStrategy::ManualDuration(TICK));
            // Hand-stepped time on every side, so a run is the same every time.
            server.insert_resource(NetClock::Game);
            let mut a = build_client_app(listen, pos_a);
            let mut b = build_client_app(listen, pos_b);
            // Finalize the apps so plugin `finish` hooks (which build the replication
            // channel map) run before the first update.
            server.finish();
            a.finish();
            b.finish();
            let mut game = Match {
                server,
                a,
                b,
                _turn: turn,
            };
            game.run(180);
            // The server sent each to a spawn as they joined; now they walk to their
            // places, and everyone hears about it.
            place(&mut game.a, pos_a);
            place(&mut game.b, pos_b);
            game.run(60);
            game
        }

        fn run(&mut self, frames: usize) {
            for _ in 0..frames {
                self.server.update();
                self.a.update();
                self.b.update();
            }
        }

        /// Client A fires `weapon` from `origin` along `direction`, at the moment its
        /// screen is showing.
        fn a_fires(&mut self, weapon: u8, origin: Vec3, direction: Vec3) {
            let world = self.a.world_mut();
            let view_time = world
                .resource::<client::NetView>()
                .view_time
                .expect("A should be drawing B by now");
            let link = world
                .query::<Entity>()
                .iter(world)
                .find(|&e| world.get::<Client>(e).is_some())
                .expect("client A should have a link");
            world
                .entity_mut(link)
                .get_mut::<MessageSender<ShotFired>>()
                .expect("the link should carry a shot sender")
                .send::<PlayerEventChannel>(ShotFired {
                    origin,
                    direction,
                    max_distance: 100.0,
                    weapon,
                    view_time,
                });
        }
    }

    /// Move a client's local player to `position`.
    fn place(app: &mut App, position: Vec3) {
        let world = app.world_mut();
        world
            .query_filtered::<&mut Transform, With<LogicalPlayer>>()
            .single_mut(world)
            .unwrap()
            .translation = position;
    }

    fn local_health(app: &mut App) -> f32 {
        let world = app.world_mut();
        world
            .query::<&Health>()
            .iter(world)
            .next()
            .expect("the client's player should carry health")
            .current
    }

    fn player_count(world: &mut World) -> usize {
        world.query::<&PlayerId>().iter(world).count()
    }

    /// The positions the server holds for its players.
    fn server_positions(world: &mut World) -> Vec<Vec3> {
        world
            .query::<&NetPose>()
            .iter(world)
            .map(|pose| pose.position)
            .collect()
    }

    /// Pick a free localhost UDP port by binding to port 0 and reading back the
    /// OS-assigned one. Avoids clashing with a port another run (or process) holds.
    fn free_port() -> u16 {
        use std::net::UdpSocket;
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        drop(socket);
        port
    }

    const POS_A: Vec3 = Vec3::new(1.0, 1.625, 6.0);
    const POS_B: Vec3 = Vec3::new(8.0, 1.625, 6.0);

    #[test]
    fn two_clients_see_each_other() {
        let mut game = Match::new(POS_A, POS_B);

        // The server should have one player entity per connected client.
        assert_eq!(player_count(game.server.world_mut()), 2);
        // Each client should receive the other client's player (not its own).
        assert_eq!(player_count(game.a.world_mut()), 1, "A should see B");
        assert_eq!(player_count(game.b.world_mut()), 1, "B should see A");
        // The server took each client's reported position: the input path. Without it
        // the players would sit at the spawn point.
        let positions = server_positions(game.server.world_mut());
        assert!(positions.iter().any(|p| p.distance(POS_A) < 0.1), "{positions:?}");
        assert!(positions.iter().any(|p| p.distance(POS_B) < 0.1), "{positions:?}");
        // And A draws B where B stands: the interpolation has caught up with them.
        let world = game.a.world_mut();
        let drawn = world
            .query_filtered::<&Transform, With<PlayerId>>()
            .single(world)
            .unwrap()
            .translation;
        assert!(drawn.distance(POS_B) < 0.1, "A draws B at {drawn}");
    }

    /// The full combat loop: A shoots B in the head with the sniper (75 x 2), the server
    /// — which decides hits and owns health — finds B along the ray and kills them, and
    /// B's client is told to respawn.
    #[test]
    fn a_headshot_kills_and_the_victim_is_told_to_respawn() {
        let mut game = Match::new(POS_A, POS_B);
        // Straight down the x axis at B's head height (see hitbox.rs).
        game.a_fires(SNIPER, POS_A + Vec3::Y * 1.675, Vec3::X);
        game.run(60);

        // B's client heard: its local player is at zero health, waiting for the
        // respawn system (not part of this test app) to put them back.
        assert_eq!(local_health(&mut game.b), 0.0, "B should know it was killed");
        // A was not the victim.
        assert_eq!(local_health(&mut game.a), MAX_HEALTH);
    }

    /// A body shot that doesn't kill: the victim's HUD follows the server's number.
    #[test]
    fn a_body_shot_takes_health_off_the_victim() {
        let mut game = Match::new(POS_A, POS_B);
        game.a_fires(SMG, POS_A, Vec3::X);
        game.run(60);
        assert_eq!(local_health(&mut game.b), MAX_HEALTH - 25.0);
        assert_eq!(local_health(&mut game.a), MAX_HEALTH);
    }

    /// The server decides: a shot that misses on the server misses, whatever the
    /// shooter's client might think.
    #[test]
    fn a_shot_past_the_victim_does_nothing() {
        let mut game = Match::new(POS_A, POS_B);
        game.a_fires(SNIPER, POS_A, -Vec3::X);
        game.run(60);
        assert_eq!(local_health(&mut game.b), MAX_HEALTH);
    }

    /// The second player to join is sent to the other spawn, not into the first.
    #[test]
    fn players_join_at_different_spawns() {
        let _turn = take_turn();
        let listen: std::net::SocketAddr =
            format!("127.0.0.1:{}", free_port()).parse().unwrap();
        let mut server = server::build_server_app(listen);
        server.insert_resource(TimeUpdateStrategy::ManualDuration(TICK));
        server.insert_resource(NetClock::Game);
        // Both start where a solo game would, as the real game does.
        let mut a = build_client_app(listen, crate::player::SPAWN_POINT);
        let mut b = build_client_app(listen, crate::player::SPAWN_POINT);
        server.finish();
        a.finish();
        b.finish();
        // A joins first...
        for _ in 0..120 {
            server.update();
            a.update();
        }
        // ...then B.
        for _ in 0..120 {
            server.update();
            a.update();
            b.update();
        }
        let local = |app: &mut App| {
            let world = app.world_mut();
            world
                .query_filtered::<&Transform, With<LogicalPlayer>>()
                .single(world)
                .unwrap()
                .translation
        };
        assert_eq!(local(&mut a), crate::player::SPAWN_POINTS[0]);
        assert_eq!(local(&mut b), crate::player::SPAWN_POINTS[1]);
    }

    /// A client that vanishes without a word (a crash, a killed process) is dropped
    /// once the server has heard nothing for CLIENT_TIMEOUT: its player leaves the
    /// server and everyone else's screen, instead of standing there forever.
    #[test]
    fn a_client_that_vanishes_is_dropped() {
        let Match {
            mut server,
            mut a,
            b,
            _turn,
        } = Match::new(POS_A, POS_B);
        // B's process dies: no goodbye, its packets just stop.
        drop(b);
        let frames = ((server::CLIENT_TIMEOUT + 1.0) * 64.0) as usize;
        for _ in 0..frames {
            server.update();
            a.update();
        }
        assert_eq!(player_count(server.world_mut()), 1, "only A should be left");
        assert_eq!(player_count(a.world_mut()), 0, "A should no longer see B");
    }

    /// Lag compensation: the server rewinds B to where A's screen showed them. B has
    /// just stepped out of the line of fire, but A fired at the moment B was still in
    /// it, so the shot lands.
    #[test]
    fn a_shot_lands_where_the_shooter_saw_the_victim() {
        let mut game = Match::new(POS_A, POS_B);
        // The moment A saw B at POS_B, before B moves.
        let seen_at = game.a.world().resource::<client::NetView>().view_time.unwrap();
        // B steps 3 m sideways (out of the ray), and the server hears about it.
        let stepped = POS_B + Vec3::Z * 3.0;
        {
            let world = game.b.world_mut();
            let mut player = world
                .query_filtered::<&mut Transform, With<LogicalPlayer>>()
                .single_mut(world)
                .unwrap();
            player.translation = stepped;
        }
        game.run(4);
        let positions = server_positions(game.server.world_mut());
        assert!(positions.iter().any(|p| p.distance(stepped) < 0.1), "{positions:?}");

        // A's shot, stamped with the moment B was still in the line of fire.
        {
            let world = game.a.world_mut();
            let link = world
                .query::<Entity>()
                .iter(world)
                .find(|&e| world.get::<Client>(e).is_some())
                .unwrap();
            world
                .entity_mut(link)
                .get_mut::<MessageSender<ShotFired>>()
                .unwrap()
                .send::<PlayerEventChannel>(ShotFired {
                    origin: POS_A,
                    direction: Vec3::X,
                    max_distance: 100.0,
                    weapon: SMG,
                    view_time: seen_at,
                });
        }
        game.run(60);
        assert_eq!(local_health(&mut game.b), MAX_HEALTH - 25.0);
    }

    /// The sounds a client is playing right now: the clip, and where it comes from.
    /// The client plays what the server relays the frame it arrives, so this is the
    /// whole path — server, wire, emitter — in one look.
    fn playing_sounds(app: &mut App) -> Vec<(Handle<AudioSource>, Vec3)> {
        let world = app.world_mut();
        world
            .query::<(&AudioPlayer<AudioSource>, Option<&Transform>)>()
            .iter(world)
            .map(|(player, transform)| {
                (
                    player.0.clone(),
                    transform.map(|t| t.translation).unwrap_or_default(),
                )
            })
            .collect()
    }

    /// A shot is heard by everyone but the player who fired it: their own clip played
    /// at their ear the frame they pulled the trigger, and the server does not send it
    /// back. What everyone else hears comes from where the server saw the shooter stand.
    #[test]
    fn a_shot_is_heard_by_everyone_but_the_shooter() {
        let mut game = Match::new(POS_A, POS_B);
        game.a_fires(SMG, POS_A, Vec3::X);
        game.run(60);

        // B's client heard the shot, and put the SMG's clip where A stands
        let heard = playing_sounds(&mut game.b);
        assert_eq!(heard.len(), 1, "B should hear the shot once: {heard:?}");
        assert!(
            heard[0].1.distance(POS_A) < 0.1,
            "B should hear it from where A stands: {heard:?}"
        );
        let library = game.b.world().resource::<crate::sound::Sound>();
        assert_eq!(
            heard[0].0.id(),
            library.handle(SoundCue::SmgFire).id(),
            "B should hear the SMG, not the sniper"
        );
        // A played its own shot locally, so the server left it out
        assert!(
            playing_sounds(&mut game.a).is_empty(),
            "A should not hear itself"
        );
    }

    /// A shot that misses still makes noise: the sound travels with the shot, not with
    /// the hit.
    #[test]
    fn a_shot_that_misses_is_still_heard() {
        let mut game = Match::new(POS_A, POS_B);
        game.a_fires(SNIPER, POS_A, -Vec3::X);
        game.run(60);

        assert_eq!(playing_sounds(&mut game.b).len(), 1, "B should still hear it");
        assert_eq!(local_health(&mut game.b), MAX_HEALTH);
    }
}

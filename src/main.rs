mod camera;
mod debug_hud;
mod dummy;
mod health;
mod hitbox;
mod net;
mod menu;
mod player;
mod slide;
mod weapon;
mod world;
mod crosshair;
mod pausemenu;

use bevy::prelude::*;
use bevy::diagnostic::FrameTimeDiagnosticsPlugin;
use bevy_fps_controller::controller::*;
use bevy_rapier3d::prelude::*;

fn main() {
    let mode = net::NetMode::from_args(std::env::args().skip(1));
    //The server is a separate headless app: no window, no map, no player.
    if let net::NetMode::Server = mode {
        net::server::run_server();
        return;
    }

    // The menu is shown only for a plain standalone launch: a CLI mode is already chosen.
    let show_menu = matches!(mode, net::NetMode::Standalone);
    let initial_state = if show_menu {
        pausemenu::GameState::Menu
    } else {
        pausemenu::GameState::Playing
    };
    let choice = match mode {
        net::NetMode::Client(addr) => net::NetModeChoice::Client(addr),
        _ => net::NetModeChoice::Idle,
    };

    let mut app = App::new();
    // Step Rapier on the same fixed 64 Hz tick the fps controller uses.
    // With the default variable timestep, physics integrated at the frame delta
    // while the controller ticked at 1/64 s, so movement response varied with
    // framerate. dt must match Time::<Fixed>::timestep() (Bevy default = 1/64).
    app.insert_resource(TimestepMode::Fixed {
        dt: 1.0 / 64.0,
        substeps: 1,
    });
    app.add_plugins(DefaultPlugins)
        .add_plugins(FrameTimeDiagnosticsPlugin::default())
        .add_plugins(RapierPhysicsPlugin::<()>::default().in_fixed_schedule())
        .add_plugins(FpsControllerPlugin)
        .add_plugins(slide::SlidePlugin)
        .add_plugins(net::client::NetClientPlugin)
        .add_systems(Startup, setup)
        // The player is spawned in Startup, which runs after the OnEnter(Menu)
        // schedule, so the controllers are disabled here rather than in enter_menu.
        .add_systems(
            Startup,
            menu::disable_controllers.run_if(in_state(pausemenu::GameState::Menu)).after(setup),
        )
        .add_systems(
            Update,
            //fire_tracer first: it reads the lock state of this frame, so the click
            //that locks the cursor is consumed and only fires once already locked
            (
                weapon::fire_tracer,
                weapon::reload,
                weapon::switch_weapons,
                camera::manage_cursor,
                debug_hud::update_debug_hud,
            ),
        )
        .add_systems(
            Update,
            //debug_damage first: a damage that kills in this frame is respawned
            //in the same frame, and the HUD shows the restored value
            (
                health::debug_damage,
                health::respawn_dead_players,
                health::update_health_hud,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (
                weapon::expire_tracers,
                weapon::spawn_impact_markers,
                weapon::expire_impact_marks,
            ),
        )
        .init_resource::<dummy::DummySpawner>()
        .add_systems(
            Update,
            //after fire_tracer: a shot that kills the dummy makes it vanish on
            //the same frame the damage lands
            dummy::update_test_dummy.after(weapon::fire_tracer),
        )
        .add_plugins(crosshair::CrosshairPlugin)
        //character still moves and can shoot while paused, not a big deal rn but the whole click to lock cursor thing will have to go when we want to fix it
        .add_plugins(pausemenu::PauseMenuPlugin);
    //Client mode adds the networking client on top of the usual game.
    if show_menu {
        app.add_plugins(menu::MenuPlugin);
    }
    app.insert_resource(choice)
        .insert_state(initial_state);
    app
        .run();
}

fn setup(mut commands: Commands, asset_server: Res<AssetServer>) {
    player::spawn_player(&mut commands, &asset_server);
    //the test dummy stands a metre from the player's spawn (see dummy.rs)
    dummy::spawn_test_dummy(&mut commands, &asset_server);
    world::spawn_world(&mut commands, asset_server);
    debug_hud::spawn_debug_hud(&mut commands);
    health::spawn_health_hud(&mut commands);
}

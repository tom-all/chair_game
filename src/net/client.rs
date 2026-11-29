//! The client plugin: connects to the server, reports the local player's state each
//! tick, and renders the other players the server replicates back.
//!
//! The plugin is dormant until the [`NetModeChoice`] resource says `Client(addr)`: the
//! startup menu sets that at runtime, so the link entity is spawned from an `Update`
//! system rather than at startup.

use bevy::prelude::*;
use bevy_fps_controller::controller::{FpsController, LogicalPlayer};
use lightyear::prelude::*;
use lightyear::prelude::client::*;

use crate::net::protocol::{PlayerId, PlayerInput, PlayerStateChannel, PlayerYaw};
use crate::net::{NetModeChoice, TICK_HZ};

/// The character model shown for a remote player, following the replicated state.
const PLAYER_MODEL: &str = "models/character1.glb";
/// The model's origin is at its feet, but the replicated position is the player's
/// collider center, so drop it by the collider's half-height (see player.rs) to put
/// its feet on the ground.
const MODEL_Y_OFFSET: f32 = -0.5;

/// Adds the networking client to the app. Dormant until `NetModeChoice` is `Client`.
pub struct NetClientPlugin;

impl Plugin for NetClientPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ClientPlugins {
            tick_duration: core::time::Duration::from_secs_f64(1.0 / TICK_HZ),
        })
        .add_plugins(crate::net::protocol::ProtocolPlugin)
        .add_systems(Startup, spawn_status_text)
        .add_systems(Update, (spawn_client, update_status_text))
        .add_systems(Update, send_player_input)
        .add_systems(
            PostUpdate,
            (spawn_remote_models, update_remote_models).chain(),
        );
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

/// Report the local player's state to the server, once connected.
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
    links: Query<(Has<Connected>, Has<Connecting>, Has<Disconnected>), With<Client>>,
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

/// The model entity for a remote player, stored on the player entity.
#[derive(Component)]
struct ModelEntity(Entity);

/// Spawn a character model for each newly-replicated remote player.
fn spawn_remote_models(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    players: Query<(Entity, &Transform, &PlayerYaw), (Added<PlayerId>, With<Remote>)>,
) {
    for (entity, transform, yaw) in &players {
        let model = commands
            .spawn((
                WorldAssetRoot(asset_server.load(
                    GltfAssetLabel::Scene(0).from_asset(PLAYER_MODEL),
                )),
                Transform {
                    translation: transform.translation + Vec3::Y * MODEL_Y_OFFSET,
                    rotation: Quat::from_rotation_y(yaw.0),
                    ..default()
                },
            ))
            .id();
        commands.entity(entity).insert(ModelEntity(model));
    }
}

/// Point each remote player's model where the server says it is.
fn update_remote_models(
    players: Query<(&Transform, &PlayerYaw, &ModelEntity)>,
    // Without<ModelEntity> keeps this disjoint from the players query above (the
    // models never carry that component).
    mut models: Query<&mut Transform, Without<ModelEntity>>,
) {
    for (transform, yaw, model_entity) in &players {
        if let Ok(mut model) = models.get_mut(model_entity.0) {
            model.translation = transform.translation + Vec3::Y * MODEL_Y_OFFSET;
            model.rotation = Quat::from_rotation_y(yaw.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::NetModeChoice;

    fn client_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(bevy::state::app::StatesPlugin)
            .add_plugins(bevy::asset::AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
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
        app.insert_resource(NetModeChoice::Client(
            "127.0.0.1:5000".parse().unwrap(),
        ));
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
        app.insert_resource(NetModeChoice::Client(
            "127.0.0.1:5000".parse().unwrap(),
        ));
        app.finish();
        app.update();
        app.update();
        assert_eq!(link_count(app.world_mut()), 1);
    }
}

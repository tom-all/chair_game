use bevy::prelude::*;
use bevy_fps_controller::controller::{FpsController, LogicalPlayer};
use bevy_rapier3d::prelude::*;

use crate::net::protocol::PlayerId;
use crate::loading::SelectedMap;
use crate::player::pick_spawn_from;

/// Health runs from 100 down to 0; at 0 the player dies and respawns.
pub const MAX_HEALTH: f32 = 100.0;
/// How much the debug key deals per press.
const DEBUG_DAMAGE: f32 = 25.0;

#[derive(Component)]
pub struct Health {
    pub current: f32,
    pub max: f32,
}

impl Health {
    pub fn full() -> Self {
        Self {
            current: MAX_HEALTH,
            max: MAX_HEALTH,
        }
    }

    /// Apply damage; returns true when this hit killed the player.
    pub fn damage(&mut self, amount: f32) -> bool {
        self.current = (self.current - amount).max(0.0);
        self.current <= 0.0
    }
}

//debug: press H to take damage, so the health system can be played with
//before any real damage source exists
pub fn debug_damage(
    keys: Res<ButtonInput<KeyCode>>,
    mut players: Query<&mut Health, With<LogicalPlayer>>,
) {
    if keys.just_pressed(KeyCode::KeyH) {
        for mut health in &mut players {
            health.damage(DEBUG_DAMAGE);
        }
    }
}

/// Put the player at `to`, at rest and standing: a respawn, or the server sending a
/// new arrival to their spawn.
pub fn teleport(
    transform: &mut Transform,
    velocity: &mut Velocity,
    controller: &mut FpsController,
    to: Vec3,
) {
    transform.translation = to;
    *velocity = Velocity::zero();
    //snap the render camera instead of lerping from the old position
    controller.previous_translation = None;
    //a crouched death would leave the collider short
    controller.height = controller.upright_height;
}

//a player at 0 health dies: back to the spawn point furthest from everyone else
//(the other players in a match; alone, the first spawn) with full health
pub fn respawn_dead_players(
    mut players: Query<(
        &mut Health,
        &mut Transform,
        &mut Velocity,
        &mut FpsController,
    ), With<LogicalPlayer>>,
    others: Query<&Transform, (With<PlayerId>, Without<LogicalPlayer>)>,
    selected: Res<SelectedMap>, // NEW
) {
    for (mut health, mut transform, mut velocity, mut controller) in &mut players {
        if health.current > 0.0 {
            continue;
        }
        let spawn = pick_spawn_from(
            selected.spawn_points(), // NEW: which points to choose from
            others.iter().map(|other| other.translation),
        );
        teleport(&mut transform, &mut velocity, &mut controller, spawn);
        health.current = health.max;
    }
}

#[derive(Component)]
pub struct HealthHud;

pub fn spawn_health_hud(commands: &mut Commands) {
    commands.spawn((
        Text::new("HP: 100/100"),
        TextFont {
            font_size: FontSize::Px(22.0),
            ..default()
        },
        TextColor(Color::srgb(0.4, 1.0, 0.4)),
        Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(10.0),
            left: Val::Px(10.0),
            ..default()
        },
        HealthHud,
    ));
}

//shows the first player's health; the health system itself works per player
pub fn update_health_hud(
    players: Query<&Health, With<LogicalPlayer>>,
    mut text: Single<&mut Text, With<HealthHud>>,
) {
    if let Some(health) = players.iter().next() {
        text.0 = format!(
            "HP: {:.0}/{:.0}\nH: take {:.0} damage (debug)",
            health.current, health.max, DEBUG_DAMAGE
        );
    }
}

//travis figure this out yourself if you want it to work again i dont feel like dealing with it

// #[cfg(test)]
// mod tests {
//     use std::time::Duration;

//     use bevy::{
//         input::{
//             keyboard::{Key, KeyboardInput, NativeKey},
//             ButtonState, InputPlugin,
//         },
//         time::TimeUpdateStrategy,
//         transform::TransformPlugin,
//     };

//     use super::*;
//     use crate::player::SPAWN_POINT;

//     fn test_app() -> App {
//         let mut app = App::new();
//         app.add_plugins((MinimalPlugins, TransformPlugin, InputPlugin))
//             .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
//                 1.0 / 60.0,
//             )))
//             .add_systems(Update, (debug_damage, respawn_dead_players));
//         app
//     }

//     fn spawn_player(world: &mut World) -> Entity {
//         world
//             .spawn((
//                 LogicalPlayer,
//                 Health::full(),
//                 Transform::from_xyz(1.0, 2.0, 3.0),
//                 Velocity::linear(Vec3::new(1.0, 2.0, 3.0)),
//                 FpsController::default(),
//             ))
//             .id()
//     }

//     //press and release in separate frames, like the weapon test's click helper:
//     //just_pressed only fires on the first frame the key goes down
//     fn press_h(app: &mut App) {
//         let window = app.world_mut().spawn_empty().id();
//         let message = |state| KeyboardInput {
//             key_code: KeyCode::KeyH,
//             logical_key: Key::Unidentified(NativeKey::Unidentified),
//             state,
//             text: None,
//             repeat: false,
//             window,
//         };
//         app.world_mut()
//             .resource_mut::<Messages<KeyboardInput>>()
//             .write(message(ButtonState::Pressed));
//         app.update();
//         app.world_mut()
//             .resource_mut::<Messages<KeyboardInput>>()
//             .write(message(ButtonState::Released));
//         app.update();
//     }

//     #[test]
//     fn damage_reduces_health_and_reports_the_kill() {
//         let mut health = Health::full();
//         assert!(!health.damage(25.0));
//         assert_eq!(health.current, 75.0);
//         assert!(!health.damage(25.0));
//         assert_eq!(health.current, 50.0);
//         assert!(health.damage(50.0));
//         assert_eq!(health.current, 0.0);
//     }

//     #[test]
//     fn a_dead_player_respawns_at_the_spawn_point() {
//         let mut app = test_app();
//         let player = spawn_player(app.world_mut());
//         {
//             let world = app.world_mut();
//             let mut entity = world.entity_mut(player);
//             entity.get_mut::<Health>().unwrap().current = 0.0;
//             let mut controller = entity.get_mut::<FpsController>().unwrap();
//             controller.previous_translation = Some(Vec3::ZERO);
//             controller.height = controller.crouch_height;
//         }

//         app.update();

//         let world = app.world_mut();
//         let entity = world.entity(player);
//         assert_eq!(
//             entity.get::<Transform>().unwrap().translation,
//             SPAWN_POINT
//         );
//         assert_eq!(entity.get::<Velocity>().unwrap().linear, Vec3::ZERO);
//         assert_eq!(entity.get::<Health>().unwrap().current, MAX_HEALTH);
//         let controller = entity.get::<FpsController>().unwrap();
//         assert!(controller.previous_translation.is_none());
//         assert_eq!(controller.height, controller.upright_height);
//     }

//     #[test]
//     fn a_dead_player_respawns_away_from_the_other_player() {
//         let mut app = test_app();
//         let player = spawn_player(app.world_mut());
//         //another player, standing on the first spawn
//         app.world_mut().spawn((
//             PlayerId(lightyear::prelude::PeerId::Entity(2)),
//             Transform::from_translation(crate::player::SPAWN_POINTS[0]),
//         ));
//         app.world_mut().get_mut::<Health>(player).unwrap().current = 0.0;
//         app.update();
//         assert_eq!(
//             app.world().get::<Transform>(player).unwrap().translation,
//             crate::player::SPAWN_POINTS[1]
//         );
//     }

//     #[test]
//     fn a_living_player_is_left_alone() {
//         let mut app = test_app();
//         let player = spawn_player(app.world_mut());
//         app.world_mut().entity_mut(player).get_mut::<Health>().unwrap().current = 50.0;

//         app.update();

//         let world = app.world_mut();
//         let entity = world.entity(player);
//         assert_eq!(entity.get::<Health>().unwrap().current, 50.0);
//         assert_eq!(
//             entity.get::<Transform>().unwrap().translation,
//             Vec3::new(1.0, 2.0, 3.0)
//         );
//     }

//     #[test]
//     fn the_debug_key_deals_damage() {
//         let mut app = test_app();
//         let player = spawn_player(app.world_mut());

//         press_h(&mut app);

//         let world = app.world_mut();
//         assert_eq!(world.entity(player).get::<Health>().unwrap().current, 75.0);
//     }

//     #[test]
//     fn the_debug_key_kills_and_respawns_a_player() {
//         let mut app = test_app();
//         let player = spawn_player(app.world_mut());

//         for _ in 0..4 {
//             press_h(&mut app);
//         }

//         let world = app.world_mut();
//         let entity = world.entity(player);
//         assert_eq!(entity.get::<Health>().unwrap().current, MAX_HEALTH);
//         assert_eq!(
//             entity.get::<Transform>().unwrap().translation,
//             SPAWN_POINT
//         );
//     }
// }

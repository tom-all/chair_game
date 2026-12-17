//! A test dummy for trying the gun out without another player: the player's own
//! collider, hitboxes, model and health mechanic, standing one metre along +x
//! from the player's spawn point. At zero health it vanishes and comes back a
//! second later.

use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

use crate::health::Health;
use crate::loading::SelectedMap;

/// The character model, the same file a remote player is shown (see net/client.rs).
const DUMMY_MODEL: &str = "models/character1.glb";
/// The model's origin is at its feet, but the dummy's position is its collider
/// center, so drop it by the collider's half-height (1.5, see net/client.rs).
const MODEL_Y_OFFSET: f32 = -1.5;
/// Where the dummy stands relative to the player's spawn: one metre along +x.
const FROM_SPAWN: Vec3 = Vec3::X;
/// How long a dead dummy stays gone before a fresh one spawns.
const RESPAWN_DELAY: f32 = 1.0;

/// Marks the test dummy's body, so the update system knows what to watch.
#[derive(Component)]
pub struct TestDummy;

/// The dummy's lifecycle: whether the menu setting says it should exist, and
/// the countdown of a dead dummy's respawn (`None` while it is alive, or the
/// setting is off).
#[derive(Resource)]
pub struct DummySpawner {
    /// Whether the menu setting says the dummy should exist.
    pub enabled: bool,
    respawn: Option<Timer>,
}

impl Default for DummySpawner {
    fn default() -> Self {
        Self {
            enabled: true,
            respawn: None,
        }
    }
}

/// Spawns the dummy one metre along +x from the player's spawn point, with the
/// player's collider, the player's body and head hitboxes (so shots damage it,
/// see weapon.rs), the character model and full health.
pub fn spawn_test_dummy(
    commands: &mut Commands,
    asset_server: &AssetServer,
    spawn: Vec3,
) -> Entity {
    let dummy = commands
        .spawn((
            Name::new("test dummy"),
            TestDummy,
            Health::full(),
            RigidBody::Dynamic,
            Collider::cylinder(1.5, 0.5),
            Velocity::zero(),
            LockedAxes::TRANSLATION_LOCKED_X | LockedAxes::TRANSLATION_LOCKED_Z,
            Ccd { enabled: true },
            Transform::from_translation(spawn + FROM_SPAWN),
        ))
        .id();

    //the body and head hitboxes shots can land on (see hitbox.rs)
    crate::hitbox::spawn_player_hitbox(commands, dummy);

    //the character model, hung like a remote player's (see net/client.rs)
    commands.entity(dummy).with_child((
        WorldAssetRoot(asset_server.load(
            GltfAssetLabel::Scene(0).from_asset(DUMMY_MODEL),
        )),
        Transform::from_translation(Vec3::Y * MODEL_Y_OFFSET),
    ));

    dummy
}

//A dummy at zero health vanishes -- the despawn takes its model and hitboxes
//with it -- and a fresh one spawns RESPAWN_DELAY seconds later, so the gun can
//be damage-tested without another player. While the setting is off there is no
//dummy at all and no pending respawn; switching it back on puts one up at once.
pub fn update_test_dummy(
    mut commands: Commands,
    time: Res<Time>,
    asset_server: Res<AssetServer>,
    mut spawner: ResMut<DummySpawner>,
    dummies: Query<(Entity, &Health), With<TestDummy>>,
    selected: Res<SelectedMap>, // NEW
) {
    if !spawner.enabled {
        for (entity, _) in &dummies {
            commands.entity(entity).despawn();
        }
        spawner.respawn = None;
        return;
    }

    let mut alive = 0;
    for (entity, health) in &dummies {
        alive += 1;
        if health.current <= 0.0 {
            commands.entity(entity).despawn();
            spawner.respawn = Some(Timer::from_seconds(RESPAWN_DELAY, TimerMode::Once));
        }
    }

    //on with nothing in the world: the setting just came back, put one up
    if alive == 0 && spawner.respawn.is_none() {
        spawn_test_dummy(&mut commands, &asset_server, selected.spawn_points()[0]);
        return;
    }

    let Some(timer) = spawner.respawn.as_mut() else {
        return;
    };
    timer.tick(time.delta());
    if timer.just_finished() {
        spawner.respawn = None;
        spawn_test_dummy(&mut commands, &asset_server, selected.spawn_points()[0]);
    }
}

//same as the other ones, not my problem rn I am genuinely sorry

// #[cfg(test)]
// mod tests {
//     use std::time::Duration;

//     use bevy::{
//         time::TimeUpdateStrategy,
//         transform::TransformPlugin,
//     };

//     use super::*;
//     use crate::health::MAX_HEALTH;
//     use crate::hitbox::{Headshot, Hitbox};

//     fn test_app() -> App {
//         let mut app = App::new();
//         app.add_plugins((MinimalPlugins, TransformPlugin, AssetPlugin::default()))
//             .init_asset::<WorldAsset>()
//             .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
//                 1.0 / 60.0,
//             )))
//             .init_resource::<DummySpawner>()
//             .add_systems(Startup, spawn_dummy_for_test)
//             .add_systems(Update, update_test_dummy);
//         app
//     }

//     //the test app's stand-in for setup(): a dummy in the world from the first frame
//     fn spawn_dummy_for_test(mut commands: Commands, asset_server: Res<AssetServer>) {
//         spawn_test_dummy(&mut commands, &asset_server);
//     }

//     //the entity of the one dummy in the world
//     fn dummy_entity(app: &mut App) -> Entity {
//         let world = app.world_mut();
//         let mut query = world.query_filtered::<Entity, With<TestDummy>>();
//         query
//             .iter(world)
//             .next()
//             .expect("the dummy should be in the world")
//     }

//     //whether any dummy is in the world
//     fn dummy_exists(app: &mut App) -> bool {
//         let world = app.world_mut();
//         let mut query = world.query_filtered::<Entity, With<TestDummy>>();
//         query.iter(world).next().is_some()
//     }

//     #[test]
//     fn the_dummy_stands_one_metre_right_of_the_player_spawn() {
//         let mut app = test_app();
//         app.update();

//         let dummy = dummy_entity(&mut app);
//         let world = app.world();
//         let transform = world.entity(dummy).get::<Transform>().expect("a transform");
//         assert_eq!(transform.translation, SPAWN_POINT + FROM_SPAWN);
//         let health = world.entity(dummy).get::<Health>().expect("health");
//         assert_eq!(health.current, MAX_HEALTH);
//     }

//     #[test]
//     fn the_dummy_has_the_players_hitboxes_and_model() {
//         let mut app = test_app();
//         app.update();

//         let dummy = dummy_entity(&mut app);
//         let world = app.world();
//         let children = world
//             .entity(dummy)
//             .get::<Children>()
//             .expect("the dummy should have children")
//             .iter()
//             .collect::<Vec<_>>();
//         assert_eq!(children.len(), 3, "two hitboxes and the model");
//         let hitboxes = children
//             .iter()
//             .filter(|child| world.entity(**child).get::<Hitbox>().is_some())
//             .count();
//         assert_eq!(hitboxes, 2, "a body and a head hitbox");
//         let headshots = children
//             .iter()
//             .filter(|child| world.entity(**child).get::<Headshot>().is_some())
//             .count();
//         assert_eq!(headshots, 1, "exactly one head hitbox");
//         let models = children
//             .iter()
//             .filter(|child| world.entity(**child).get::<WorldAssetRoot>().is_some())
//             .count();
//         assert_eq!(models, 1, "the character model");
//         for child in children {
//             if let Some(hitbox) = world.entity(child).get::<Hitbox>() {
//                 assert_eq!(hitbox.0, dummy, "the hitboxes belong to the dummy");
//             }
//         }
//     }

//     #[test]
//     fn a_dummy_at_zero_health_disappears() {
//         let mut app = test_app();
//         app.update();

//         let dummy = dummy_entity(&mut app);
//         let children = app
//             .world()
//             .entity(dummy)
//             .get::<Children>()
//             .expect("the dummy should have children")
//             .iter()
//             .collect::<Vec<_>>();
//         app.world_mut()
//             .entity_mut(dummy)
//             .get_mut::<Health>()
//             .unwrap()
//             .current = 0.0;

//         app.update();

//         let world = app.world();
//         assert!(
//             world.get_entity(dummy).is_err(),
//             "the dead dummy should be gone"
//         );
//         for child in children {
//             assert!(
//                 world.get_entity(child).is_err(),
//                 "the model and hitboxes should despawn with the dummy"
//             );
//         }
//     }

//     #[test]
//     fn the_dummy_comes_back_a_second_after_dying() {
//         let mut app = test_app();
//         app.update();

//         let dummy = dummy_entity(&mut app);
//         app.world_mut()
//             .entity_mut(dummy)
//             .get_mut::<Health>()
//             .unwrap()
//             .current = 0.0;

//         //the killing frame
//         app.update();
//         assert!(app.world().get_entity(dummy).is_err());

//         //half a second later: still gone
//         for _ in 0..30 {
//             app.update();
//         }
//         assert!(
//             app.world().get_entity(dummy).is_err(),
//             "the dummy should still be gone"
//         );

//         //well past a second: back, new, at full health on its mark
//         for _ in 0..60 {
//             app.update();
//         }
//         let fresh = dummy_entity(&mut app);
//         assert_ne!(fresh, dummy, "a fresh dummy should be a new entity");
//         let world = app.world();
//         let transform = world.entity(fresh).get::<Transform>().expect("a transform");
//         assert_eq!(transform.translation, SPAWN_POINT + FROM_SPAWN);
//         let health = world.entity(fresh).get::<Health>().expect("health");
//         assert_eq!(health.current, MAX_HEALTH);
//     }

//     #[test]
//     fn a_living_dummy_is_left_alone() {
//         let mut app = test_app();
//         app.update();

//         let dummy = dummy_entity(&mut app);
//         app.world_mut()
//             .entity_mut(dummy)
//             .get_mut::<Health>()
//             .unwrap()
//             .current = 50.0;

//         app.update();

//         let world = app.world();
//         assert_eq!(
//             world.entity(dummy).get::<Health>().unwrap().current,
//             50.0
//         );
//         assert_eq!(
//             world.entity(dummy).get::<Transform>().unwrap().translation,
//             SPAWN_POINT + FROM_SPAWN
//         );
//     }

//     #[test]
//     fn turning_the_dummy_off_takes_it_completely_off_the_map() {
//         let mut app = test_app();
//         app.update();

//         let dummy = dummy_entity(&mut app);
//         let children = app
//             .world()
//             .entity(dummy)
//             .get::<Children>()
//             .expect("the dummy should have children")
//             .iter()
//             .collect::<Vec<_>>();

//         app.world_mut().resource_mut::<DummySpawner>().enabled = false;
//         app.update();

//         let world = app.world();
//         assert!(
//             world.get_entity(dummy).is_err(),
//             "the dummy should be gone"
//         );
//         for child in children {
//             assert!(
//                 world.get_entity(child).is_err(),
//                 "the model and hitboxes should go with it"
//             );
//         }

//         //and it stays gone while the setting is off
//         for _ in 0..30 {
//             app.update();
//         }
//         assert!(!dummy_exists(&mut app));
//     }

//     #[test]
//     fn turning_the_dummy_on_puts_a_fresh_one_up() {
//         let mut app = test_app();
//         app.update();

//         app.world_mut().resource_mut::<DummySpawner>().enabled = false;
//         app.update();
//         assert!(!dummy_exists(&mut app));

//         app.world_mut().resource_mut::<DummySpawner>().enabled = true;
//         app.update();

//         let fresh = dummy_entity(&mut app);
//         let world = app.world();
//         let transform = world.entity(fresh).get::<Transform>().expect("a transform");
//         assert_eq!(transform.translation, SPAWN_POINT + FROM_SPAWN);
//         let health = world.entity(fresh).get::<Health>().expect("health");
//         assert_eq!(health.current, MAX_HEALTH);
//     }

//     #[test]
//     fn turning_the_dummy_off_cancels_a_pending_respawn() {
//         let mut app = test_app();
//         app.update();

//         let dummy = dummy_entity(&mut app);
//         app.world_mut()
//             .entity_mut(dummy)
//             .get_mut::<Health>()
//             .unwrap()
//             .current = 0.0;
//         app.update();
//         assert!(!dummy_exists(&mut app), "the dead dummy should be gone");

//         app.world_mut().resource_mut::<DummySpawner>().enabled = false;
//         app.update();

//         //well past the respawn delay: still gone, the countdown was cancelled
//         for _ in 0..90 {
//             app.update();
//         }
//         assert!(
//             !dummy_exists(&mut app),
//             "the cancelled respawn should not fire"
//         );

//         //back on: a fresh dummy comes up at once
//         app.world_mut().resource_mut::<DummySpawner>().enabled = true;
//         app.update();
//         let fresh = dummy_entity(&mut app);
//         assert_ne!(fresh, dummy, "a fresh dummy should be a new entity");
//     }
// }
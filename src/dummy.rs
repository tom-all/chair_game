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
            //so the model child's visibility inherits from this entity instead of
            //triggering warning B0004 (the remote players do the same, net/client.rs)
            Visibility::default(),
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


use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

//character1.glb is 3.35 m tall, its origin is at its feet, and it is attached
//0.5 m below the player's collider center (see net/client.rs), so in
//player-local space the model spans y -0.5..2.85. The hitbox covers that:
//body up to the neck, head for the top ~0.45 m.
const BODY_HALF_HEIGHT: f32 = 1.45; //y -0.5..2.4
const BODY_RADIUS: f32 = 0.7;
const BODY_CENTER_Y: f32 = 0.95;
const HEAD_HALF_HEIGHT: f32 = 0.225; //y 2.4..2.85
const HEAD_RADIUS: f32 = 0.4;
const HEAD_CENTER_Y: f32 = 2.625;
//The cylinders sit on the player's axis, not the model's center (which is
//0.3 m back): the body radius must stay outside the movement collider's
//radius (0.5, see player.rs) from every angle, or a shot hits the invisible
//movement collider first and deals no damage.

///Marks a hitbox collider and stores the entity it belongs to, so a shot that
///hits the collider knows who to damage.
#[derive(Component)]
pub struct Hitbox(pub Entity);

///Marks the head hitbox: hits on it deal headshot damage.
#[derive(Component)]
pub struct Headshot;

///Spawns the body and head hitboxes as child colliders of the player. They are
///sensors: shots can hit them, but they push nothing.
pub fn spawn_player_hitbox(commands: &mut Commands, player: Entity) {
    commands
        .entity(player)
        .with_child((
            Collider::cylinder(BODY_HALF_HEIGHT, BODY_RADIUS),
            Transform::from_translation(Vec3::new(0.0, BODY_CENTER_Y, 0.0)),
            Sensor,
            ActiveEvents::default(),
            Hitbox(player),
        ));
    commands
        .entity(player)
        .with_child((
            Collider::cylinder(HEAD_HALF_HEIGHT, HEAD_RADIUS),
            Transform::from_translation(Vec3::new(0.0, HEAD_CENTER_Y, 0.0)),
            Sensor,
            ActiveEvents::default(),
            Hitbox(player),
            Headshot,
        ));
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{
        time::TimeUpdateStrategy,
        transform::TransformPlugin,
    };

    use super::*;
    use bevy_fps_controller::controller::LogicalPlayer;

    fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            RapierPhysicsPlugin::<()>::default(),
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )))
        .init_asset::<Mesh>()
        .init_resource::<RayHit>()
        .add_systems(Update, cast_test_ray);
        app
    }

    //a player standing at the origin: the real movement collider plus the hitbox
    fn spawn_player(world: &mut World) -> Entity {
        let player = world
            .spawn((
                LogicalPlayer,
                RigidBody::Dynamic,
                GravityScale(0.0),
                Collider::cylinder(1.5, 0.5),
                Transform::default(),
            ))
            .id();
        let mut commands = world.commands();
        spawn_player_hitbox(&mut commands, player);
        player
    }

    //the ray to cast; the cast system runs the frame it is inserted
    #[derive(Resource)]
    struct TestRay {
        origin: Vec3,
        dir: Vec3,
    }

    //where the cast landed
    #[derive(Resource, Default)]
    struct RayHit(Option<Entity>);

    fn cast_test_ray(
        ray: Option<Res<TestRay>>,
        rapier_context: ReadRapierContext,
        mut hit: ResMut<RayHit>,
    ) {
        let Some(ray) = ray else {
            return;
        };
        let Ok(context) = rapier_context.single() else {
            return;
        };
        *hit = RayHit(
            context
                .cast_ray(ray.origin, ray.dir, 100.0, true, QueryFilter::default())
                .map(|(entity, _)| entity),
        );
    }

    //the warm-up frames above build the broadphase; the cast runs on a fresh frame
    fn cast(app: &mut App, origin: Vec3, dir: Vec3) -> Option<Entity> {
        app.world_mut().insert_resource(TestRay { origin, dir });
        app.update();
        app.world().resource::<RayHit>().0
    }

    #[test]
    fn a_ray_at_head_height_hits_the_head_hitbox() {
        let mut app = test_app();
        let player = spawn_player(app.world_mut());
        app.update();
        app.update();

        let hit = cast(&mut app, Vec3::new(5.0, HEAD_CENTER_Y, 0.0), -Vec3::X)
            .expect("the ray should hit the head");
        let world = app.world();
        assert!(
            world.get::<Headshot>(hit).is_some(),
            "expected the head hitbox"
        );
        assert_eq!(
            world.entity(hit).get::<Hitbox>().unwrap().0,
            player
        );
    }

    #[test]
    fn a_ray_at_body_height_hits_the_body_hitbox() {
        let mut app = test_app();
        let player = spawn_player(app.world_mut());
        app.update();
        app.update();

        //the ray crosses the movement collider (radius 0.5) at x = 0.5 and the
        //body hitbox (radius 0.7) at x = 0.7: the hitbox must win
        let hit = cast(&mut app, Vec3::new(5.0, BODY_CENTER_Y, 0.0), -Vec3::X)
            .expect("the ray should hit the body");
        let world = app.world();
        assert!(
            world.get::<Hitbox>(hit).is_some(),
            "expected the body hitbox"
        );
        assert!(
            world.get::<Headshot>(hit).is_none(),
            "expected the body, not the head"
        );
        assert_eq!(world.entity(hit).get::<Hitbox>().unwrap().0, player);
    }

    #[test]
    fn a_ray_above_the_player_misses() {
        let mut app = test_app();
        spawn_player(app.world_mut());
        app.update();
        app.update();

        assert!(cast(&mut app, Vec3::new(5.0, 5.0, 0.0), -Vec3::X).is_none());
    }

    #[test]
    fn a_wall_between_the_ray_and_the_player_blocks_the_hit() {
        let mut app = test_app();
        spawn_player(app.world_mut());
        app.world_mut().spawn((
            RigidBody::Fixed,
            Collider::cuboid(0.5, 5.0, 5.0),
            Transform::from_xyz(2.5, 0.0, 0.0),
        ));
        app.update();
        app.update();

        let hit = cast(&mut app, Vec3::new(5.0, BODY_CENTER_Y, 0.0), -Vec3::X)
            .expect("the ray should hit the wall");
        assert!(
            app.world().get::<Hitbox>(hit).is_none(),
            "the wall should be hit, not the player"
        );
    }
}

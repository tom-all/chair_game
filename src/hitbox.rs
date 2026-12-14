use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

//character1.glb is 3.35 m tall, its origin is at its feet, and it is attached
//1.5 m below the player's collider center (see net/client.rs), so in
//player-local space the model spans y -1.5..1.85. The hitbox covers that:
//the body the movement collider's full height (y -1.5..1.5, so no shot can
//slip past it onto the bare movement collider), the head the top 0.35 m
//(above the head sphere's equator, which sits at y 1.5).
const BODY_HALF_HEIGHT: f32 = 1.5; //y -1.5..1.5
const BODY_RADIUS: f32 = 0.7;
const BODY_CENTER_Y: f32 = 0.0;
const HEAD_HALF_HEIGHT: f32 = 0.175; //y 1.5..1.85
const HEAD_RADIUS: f32 = 0.4;
const HEAD_CENTER_Y: f32 = 1.675;
//The cylinders sit on the player's axis, not the model's center (which is
//0.3 m back): the body radius must stay outside the movement collider's
//radius (0.5, see player.rs) from every angle, or a shot hits the invisible
//movement collider first and deals no damage.

/// The body and head cylinders as (center y, half-height, radius, headshot),
/// offsets from a player's position: their collider center. The local hitbox
/// colliders are built from these, and remote players — which carry no
/// colliders at all — are tested against them by hand (see ray_hit_player).
fn player_cylinders() -> [(f32, f32, f32, bool); 2] {
    [
        (BODY_CENTER_Y, BODY_HALF_HEIGHT, BODY_RADIUS, false),
        (HEAD_CENTER_Y, HEAD_HALF_HEIGHT, HEAD_RADIUS, true),
    ]
}

/// Tests a shot ray against the player standing at `center` (their collider
/// center, as replicated): the nearest body-or-head hit along the ray, as
/// (distance, headshot), or None. Remote players carry no colliders — their
/// state is replicated, not simulated — so this geometric test is how shots
/// find them (see weapon.rs).
pub fn ray_hit_player(
    origin: Vec3,
    direction: Vec3,
    max_toi: f32,
    center: Vec3,
) -> Option<(f32, bool)> {
    player_cylinders()
        .into_iter()
        .filter_map(|(center_y, half_height, radius, head)| {
            ray_cylinder_hit(
                origin,
                direction,
                max_toi,
                center + Vec3::Y * center_y,
                radius,
                half_height,
            )
            .map(|toi| (toi, head))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The distance along `origin + t * direction` where the ray first enters the
/// vertical cylinder at `center`, or None. The ray is inside the cylinder
/// where its xz distance from the axis is within `radius` and its height is
/// within `half_height` of `center.y`; the hit is where those two spans of t
/// overlap, clipped to the ray's own span [0, max_toi].
fn ray_cylinder_hit(
    origin: Vec3,
    direction: Vec3,
    max_toi: f32,
    center: Vec3,
    radius: f32,
    half_height: f32,
) -> Option<f32> {
    //the span of t where the ray is within the cylinder's radius (the xz plane)
    let oc_x = origin.x - center.x;
    let oc_z = origin.z - center.z;
    let a = direction.x * direction.x + direction.z * direction.z;
    let b = 2.0 * (oc_x * direction.x + oc_z * direction.z);
    let c = oc_x * oc_x + oc_z * oc_z - radius * radius;
    let (radius_lo, radius_hi) = if a < f32::EPSILON {
        //a vertical ray: within the radius its whole length, or never
        if c <= 0.0 {
            (f32::NEG_INFINITY, f32::INFINITY)
        } else {
            return None;
        }
    } else {
        let discriminant = b * b - 4.0 * a * c;
        if discriminant < 0.0 {
            return None;
        }
        let root = discriminant.sqrt();
        let (t1, t2) = ((-b - root) / (2.0 * a), (-b + root) / (2.0 * a));
        (t1.min(t2), t1.max(t2))
    };
    //the span of t where the ray is within the cylinder's height
    let (height_lo, height_hi) = if direction.y.abs() < f32::EPSILON {
        //a horizontal ray: at one height its whole length
        if (origin.y - center.y).abs() <= half_height {
            (f32::NEG_INFINITY, f32::INFINITY)
        } else {
            return None;
        }
    } else {
        let t1 = (center.y - half_height - origin.y) / direction.y;
        let t2 = (center.y + half_height - origin.y) / direction.y;
        (t1.min(t2), t1.max(t2))
    };
    //the shot lands where the two spans overlap, if at all
    let lo = radius_lo.max(height_lo).max(0.0);
    let hi = radius_hi.min(height_hi).min(max_toi);
    if lo <= hi {
        Some(lo)
    } else {
        None
    }
}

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

    //the geometric test remote players are shot with (see ray_hit_player):
    //no physics, just the same cylinders the local hitboxes are built from

    #[test]
    fn a_ray_at_body_height_hits_the_body() {
        //the body cylinder's surface is 0.7 m from the player's axis
        let hit = ray_hit_player(
            Vec3::new(5.0, BODY_CENTER_Y, 0.0),
            -Vec3::X,
            100.0,
            Vec3::ZERO,
        )
        .expect("the ray should hit the body");
        assert!((hit.0 - (5.0 - BODY_RADIUS)).abs() < 1e-4, "got {}", hit.0);
        assert!(!hit.1, "the body is not a headshot");
    }

    #[test]
    fn a_ray_at_head_height_is_a_headshot() {
        let hit = ray_hit_player(
            Vec3::new(5.0, HEAD_CENTER_Y, 0.0),
            -Vec3::X,
            100.0,
            Vec3::ZERO,
        )
        .expect("the ray should hit the head");
        assert!((hit.0 - (5.0 - HEAD_RADIUS)).abs() < 1e-4, "got {}", hit.0);
        assert!(hit.1, "the head is a headshot");
    }

    #[test]
    fn a_ray_over_or_under_the_player_misses() {
        //above the head sphere's top, below the feet
        assert!(ray_hit_player(Vec3::new(5.0, 5.0, 0.0), -Vec3::X, 100.0, Vec3::ZERO).is_none());
        assert!(ray_hit_player(Vec3::new(5.0, -3.0, 0.0), -Vec3::X, 100.0, Vec3::ZERO).is_none());
    }

    #[test]
    fn a_ray_pointing_away_misses() {
        //behind the player and moving further away: both cylinder roots are
        //negative, so the overlap with the ray's own span is empty
        assert!(
            ray_hit_player(Vec3::new(-5.0, BODY_CENTER_Y, 0.0), -Vec3::X, 100.0, Vec3::ZERO)
                .is_none()
        );
    }

    #[test]
    fn a_hit_beyond_max_toi_misses() {
        //the body's surface is 4.3 m away; the shot gives up after 1 m
        assert!(ray_hit_player(Vec3::new(5.0, BODY_CENTER_Y, 0.0), -Vec3::X, 1.0, Vec3::ZERO).is_none());
    }

    #[test]
    fn a_shot_from_inside_the_hitbox_lands_at_zero() {
        //point-blank: the muzzle is inside the body cylinder, so the hit is
        //where the ray starts
        let hit = ray_hit_player(Vec3::new(0.3, BODY_CENTER_Y, 0.0), -Vec3::X, 100.0, Vec3::ZERO)
            .expect("the ray should hit the body");
        assert_eq!(hit.0, 0.0);
    }
}

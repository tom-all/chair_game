use bevy::{
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};
use bevy_fps_controller::controller::{LogicalPlayer, RenderPlayer};
use bevy_rapier3d::prelude::*;

use crate::health::Health;
use crate::hitbox::{Headshot, Hitbox};

/// How far a shot travels before giving up, in world units.
const MAX_TOI: f32 = 100.0;
/// How fast a bullet flies, in world units per second.
const BULLET_SPEED: f32 = 100.0;
/// The bullet's radius, in world units.
const BULLET_RADIUS: f32 = 0.005;
/// The bullet's length, in world units.
const BULLET_LENGTH: f32 = 0.04;
/// The radius of the yellow sphere that marks where a bullet lands, in world units.
const IMPACT_SPHERE_RADIUS: f32 = 0.05;
/// The tip of the gun model in camera space: the front of the cone in
/// models/weapon1.glb (0.2733, -0.1166, -0.2039 in the file) shifted by
/// player::GUN_VIEW_OFFSET, so the bullet starts at the muzzle.
const MUZZLE_OFFSET: Vec3 = Vec3::new(0.1133, -0.0266, -0.2039);
///Damage per shot, in health points: the body, and the head (multiplied).
const BODY_DAMAGE: f32 = 25.0;
const HEADSHOT_MULTIPLIER: f32 = 2.0;

/// A bullet in flight: where it is heading and how much of the shot is left.
#[derive(Component)]
pub struct Bullet {
    direction: Vec3,
    remaining: f32,
}

/// A pending impact marker: a yellow sphere that appears at the shot's impact
/// point the frame the bullet gets there. `time_left` is the flight time
/// (impact distance / BULLET_SPEED), counting down each frame.
#[derive(Component)]
pub struct ImpactMarker {
    position: Vec3,
    time_left: f32,
}

//left-click fires a bullet while the cursor is locked. This must run before
//manage_cursor (see main.rs), so the click that locks the cursor still sees the
//old state and is consumed: the first shot only goes off once the cursor is
//already locked.
pub fn fire_bullet(
    mouse: Res<ButtonInput<MouseButton>>,
    cursor: Single<&CursorOptions>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<RenderPlayer>>,
    player: Single<Entity, With<LogicalPlayer>>,
    hitboxes: Query<(&Hitbox, Option<&Headshot>)>,
    mut healths: Query<&mut Health>,
    rapier_context: ReadRapierContext,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if cursor.grab_mode != CursorGrabMode::Locked || !mouse.just_pressed(MouseButton::Left) {
        return;
    }

    //the cursor is locked, so the aim is the middle of the screen
    let Ok(aim) = camera.0.viewport_to_world(camera.1, window.size() / 2.0) else {
        return;
    };
    //the shot comes out of the gun model's muzzle and converges on
    //whatever the cursor points at
    let origin = camera.1.translation() + camera.1.rotation() * MUZZLE_OFFSET;

    //exclude the player's own collider, or every shot hits the body at range zero
    let filter = QueryFilter::new().exclude_rigid_body(*player);
    let Ok(context) = rapier_context.single() else {
        return;
    };
    //cast along the aim ray so the bullet converges on the crosshair at the
    //target, not at a fixed distance in front of the camera
    let hit = context.cast_ray(aim.origin, *aim.direction, MAX_TOI, true, filter);
    //hitscan: a shot that lands on a hitbox deals damage the frame it is
    //fired; the bullet is only the visual
    if let Some((hit_entity, _)) = hit
        && let Ok((hitbox, head)) = hitboxes.get(hit_entity)
    {
        let amount = match head {
            Some(_) => BODY_DAMAGE * HEADSHOT_MULTIPLIER,
            None => BODY_DAMAGE,
        };
        if let Ok(mut health) = healths.get_mut(hitbox.0) {
            health.damage(amount);
        }
    }
    let toi = hit.map(|(_, toi)| toi).unwrap_or(MAX_TOI);

    let impact: Vec3 = (aim.origin + aim.direction * toi).into();
    let dir = (impact - origin).normalize();
    let length = (impact - origin).length();
    if length < f32::EPSILON {
        return;
    }

    let mesh = meshes.add(Cylinder {
        radius: BULLET_RADIUS,
        half_height: BULLET_LENGTH / 2.0,
    });
    let material = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.85, 0.0),
        emissive: Color::srgb(1.0, 0.85, 0.0).to_linear(),
        ..default()
    });
    commands.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform {
            translation: origin,
            //the cylinder's axis is Y; point it along the shot
            rotation: Quat::from_rotation_arc(Vec3::Y, dir),
            ..default()
        },
        Bullet {
            direction: dir,
            remaining: length,
        },
    ));
    //the bullet takes length / BULLET_SPEED to reach the impact; schedule a
    //yellow sphere to appear there the frame it gets there
    commands.spawn(ImpactMarker {
        position: impact,
        time_left: length / BULLET_SPEED,
    });
}

//fly the bullets along the shot and despawn them at the impact
pub fn move_bullets(
    time: Res<Time>,
    mut bullets: Query<(Entity, &mut Transform, &mut Bullet)>,
    mut commands: Commands,
) {
    let step = BULLET_SPEED * time.delta_secs();
    for (entity, mut transform, mut bullet) in &mut bullets {
        let travel = step.min(bullet.remaining);
        transform.translation += bullet.direction * travel;
        bullet.remaining -= travel;
        if bullet.remaining <= 0.0 {
            commands.entity(entity).despawn();
        }
    }
}

//count down the pending impacts and, the frame the bullet arrives, drop a
//yellow sphere at the impact point
pub fn spawn_impact_markers(
    time: Res<Time>,
    mut markers: Query<(Entity, &mut ImpactMarker)>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let dt = time.delta_secs();
    for (entity, mut marker) in &mut markers {
        marker.time_left -= dt;
        if marker.time_left <= 0.0 {
            let mesh = meshes.add(Sphere {
                radius: IMPACT_SPHERE_RADIUS,
            });
            let material = materials.add(StandardMaterial {
                base_color: Color::srgb(1.0, 1.0, 0.0),
                emissive: Color::srgb(1.0, 1.0, 0.0).to_linear(),
                ..default()
            });
            commands.spawn((
                Mesh3d(mesh),
                MeshMaterial3d(material),
                Transform::from_translation(marker.position),
            ));
            commands.entity(entity).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{
        input::{
            mouse::MouseButtonInput,
            ButtonState, InputPlugin,
        },
        time::TimeUpdateStrategy,
        transform::TransformPlugin,
        window::{PrimaryWindow, WindowResolution},
    };
    use bevy::camera::RenderTargetInfo;

    use super::*;
    use crate::health::MAX_HEALTH;

    const SIZE: (u32, u32) = (1280, 720);

    //camera at the origin looking down -Z; the player's collider sits around the
    //camera, and a wall stands 5 m ahead.
    fn test_app() -> (App, Entity, Entity, Entity) {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            InputPlugin,
            AssetPlugin::default(),
            RapierPhysicsPlugin::<()>::default(),
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .add_systems(Update, (fire_bullet, move_bullets, spawn_impact_markers));

        let world = app.world_mut();
        let window = world.spawn((
            Window {
                resolution: WindowResolution::new(SIZE.0, SIZE.1),
                ..default()
            },
            PrimaryWindow,
            CursorOptions {
                grab_mode: CursorGrabMode::Locked,
                ..default()
            },
        ))
        .id();
        let player = world.spawn((
            LogicalPlayer,
            RigidBody::Dynamic,
            GravityScale(0.0),
            Collider::cuboid(1.0, 1.0, 1.0),
            Transform::from_xyz(0.0, 0.0, -0.5),
            Health::full(),
        ))
        .id();
        //the player carries a hitbox like the real one, so the damage tests
        //exercise the same path
        {
            let mut commands = world.commands();
            crate::hitbox::spawn_player_hitbox(&mut commands, player);
        }
        let camera = world.spawn((
            Camera3d::default(),
            RenderPlayer { logical_entity: player },
        ))
        .id();
        world.spawn((
            RigidBody::Fixed,
            Collider::cuboid(10.0, 10.0, 0.5),
            Transform::from_xyz(0.0, 0.0, -5.0),
        ));

        //MinimalPlugins has no render pipeline, so give the camera its matrices by hand
        let mut cam = world.entity_mut(camera);
        let mut camera_comp = cam.get_mut::<Camera>().unwrap();
        camera_comp.computed.target_info = Some(RenderTargetInfo {
            physical_size: UVec2::new(SIZE.0, SIZE.1),
            scale_factor: 1.0,
        });
        let mut projection = Projection::Perspective(PerspectiveProjection {
            fov: std::f32::consts::PI / 3.6,
            ..default()
        });
        projection.update(SIZE.0 as f32, SIZE.1 as f32);
        camera_comp.computed.clip_from_view = projection.get_clip_from_view();

        (app, window, camera, player)
    }

    //two warm-up frames so physics builds the broadphase
    fn warm_up(app: &mut App) {
        app.update();
        app.update();
    }

    fn click(app: &mut App, window: Entity) {
        let button = |state| MouseButtonInput {
            button: MouseButton::Left,
            state,
            window,
        };
        app.world_mut()
            .resource_mut::<Messages<MouseButtonInput>>()
            .write(button(ButtonState::Pressed));
        app.update();
        app.world_mut()
            .resource_mut::<Messages<MouseButtonInput>>()
            .write(button(ButtonState::Released));
        app.update();
    }

    fn bullets(world: &mut World) -> Vec<Entity> {
        world
            .query_filtered::<Entity, With<Bullet>>()
            .iter(world)
            .collect()
    }

    //the impact spheres: mesh entities that are not bullets
    fn impact_spheres(world: &mut World) -> Vec<Vec3> {
        world
            .query_filtered::<&Transform, (With<Mesh3d>, Without<Bullet>)>()
            .iter(world)
            .map(|t| t.translation)
            .collect()
    }

    #[test]
    fn fires_at_the_wall_and_not_the_player() {
        let (mut app, window, _camera, _player) = test_app();
        warm_up(&mut app);
        click(&mut app, window);

        let mut world = app.world_mut();
        let spawned = bullets(&mut world);
        assert_eq!(spawned.len(), 1);
        let transform = world.entity(spawned[0]).get::<Transform>().unwrap();
        //the ray is cast along the aim ray (down -Z) from the camera, so it lands on
        //the wall's front face at -4.5 m, on the crosshair line (x = 0). The bullet
        //spawns at the gun's muzzle and flies along the muzzle-to-impact line, so it
        //converges on the crosshair at the target. If the player weren't excluded,
        //the ray would start inside the player's collider and the shot would collapse
        //to zero length.
        let impact = Vec3::new(0.0, 0.0, -4.5);
        //the camera sits at the origin, so the muzzle is MUZZLE_OFFSET in world space
        let muzzle = MUZZLE_OFFSET;
        let dir = (impact - muzzle).normalize();
        //the click helper runs two frames (press, release). fire_bullet's spawn
        //is applied after the firing frame's systems, so by the end of the click
        //the bullet has flown one frame's worth of the shot
        let flown = BULLET_SPEED / 60.0;
        assert!(
            transform.translation.abs_diff_eq(muzzle + dir * flown, 1e-2),
            "{transform:?}"
        );
        //the cylinder points from the muzzle toward the crosshair target
        let axis = transform.rotation * Vec3::Y;
        assert!(axis.abs_diff_eq(dir, 1e-2), "{axis:?}");
    }

    #[test]
    fn does_not_fire_while_unlocked() {
        let (mut app, window, _camera, _player) = test_app();
        let world = app.world_mut();
        let mut entity = world.entity_mut(window);
        let mut cursor = entity.get_mut::<CursorOptions>().unwrap();
        cursor.grab_mode = CursorGrabMode::None;
        warm_up(&mut app);
        click(&mut app, window);

        assert!(bullets(&mut app.world_mut()).is_empty());
    }

    #[test]
    fn a_miss_flies_to_max_toi() {
        let (mut app, window, camera, _player) = test_app();
        //look away from the wall, down +X
        app.world_mut()
            .entity_mut(camera)
            .insert(Transform::from_rotation(Quat::from_rotation_y(-std::f32::consts::PI / 2.0)));
        warm_up(&mut app);
        click(&mut app, window);

        let mut world = app.world_mut();
        let spawned = bullets(&mut world);
        assert_eq!(spawned.len(), 1);
        let transform = world.entity(spawned[0]).get::<Transform>().unwrap();
        //the ray is cast along the aim ray (down +X) and misses the wall, so the
        //bullet flies to MAX_TOI. It spawns at the muzzle (rotated with the camera)
        //and is one frame into the shot after the click.
        const NEAR: f32 = 0.1; //viewport_to_world returns the ray from the near plane
        let rot = Quat::from_rotation_y(-std::f32::consts::PI / 2.0);
        let muzzle = rot * MUZZLE_OFFSET;
        let impact = Vec3::new(NEAR + MAX_TOI, 0.0, 0.0);
        let dir = (impact - muzzle).normalize();
        let flown = BULLET_SPEED / 60.0;
        assert!(
            transform.translation.abs_diff_eq(muzzle + dir * flown, 1e-2),
            "{transform:?}"
        );

        //the miss covers the full MAX_TOI at BULLET_SPEED: 60 frames, one of
        //which the click already flew
        for _ in 0..60 {
            app.update();
        }
        assert!(bullets(&mut app.world_mut()).is_empty());
    }

    #[test]
    fn bullet_despawns_at_the_impact() {
        let (mut app, window, _camera, _player) = test_app();
        warm_up(&mut app);
        click(&mut app, window);
        assert_eq!(bullets(&mut app.world_mut()).len(), 1);

        //the shot runs about 4.3 m from the muzzle to the wall at 100 m/s: 2.6
        //frames, and the click has already flown one of them, so two more frames
        //put the bullet past the impact
        for _ in 0..2 {
            app.update();
        }
        assert!(bullets(&mut app.world_mut()).is_empty());
    }

    #[test]
    fn impact_marker_appears_when_the_bullet_arrives() {
        let (mut app, window, _camera, _player) = test_app();
        warm_up(&mut app);
        click(&mut app, window);
        assert_eq!(bullets(&mut app.world_mut()).len(), 1);

        //the click has flown the bullet one frame; one more frame keeps it in
        //flight, so no marker yet
        app.update();
        assert_eq!(bullets(&mut app.world_mut()).len(), 1);
        assert!(impact_spheres(&mut app.world_mut()).is_empty());

        //the next frame puts the bullet past the impact: it despawns and the
        //marker drops its sphere at the impact point the same frame
        app.update();
        assert!(bullets(&mut app.world_mut()).is_empty());
        let impact = Vec3::new(0.0, 0.0, -4.5);
        let spheres = impact_spheres(&mut app.world_mut());
        assert_eq!(spheres.len(), 1, "{spheres:?}");
        assert!(spheres[0].abs_diff_eq(impact, 1e-2), "{spheres:?}");
    }

    //a dummy target standing between the camera and the wall: health and a
    //hitbox, no controller
    fn spawn_target(world: &mut World, position: Vec3) -> Entity {
        let target = world
            .spawn((
                RigidBody::Dynamic,
                GravityScale(0.0),
                Health::full(),
                Transform::from_translation(position),
            ))
            .id();
        let mut commands = world.commands();
        crate::hitbox::spawn_player_hitbox(&mut commands, target);
        target
    }

    fn health_of(world: &World, entity: Entity) -> f32 {
        world.entity(entity).get::<Health>().unwrap().current
    }

    #[test]
    fn a_shot_deals_body_damage_to_the_target() {
        let (mut app, window, _camera, _player) = test_app();
        let target = spawn_target(app.world_mut(), Vec3::new(0.0, 0.0, -2.5));
        warm_up(&mut app);
        click(&mut app, window);

        //the aim ray goes straight down -Z at y = 0, through the body
        assert_eq!(
            health_of(app.world(), target),
            MAX_HEALTH - BODY_DAMAGE
        );
    }

    #[test]
    fn a_shot_at_the_head_deals_headshot_damage() {
        let (mut app, window, _camera, _player) = test_app();
        //sink the target so its head center (2.625 above its own center, see
        //hitbox.rs) sits at the camera's height: the aim ray goes through the head
        let target = spawn_target(app.world_mut(), Vec3::new(0.0, -2.625, -2.5));
        warm_up(&mut app);
        click(&mut app, window);

        assert_eq!(
            health_of(app.world(), target),
            MAX_HEALTH - BODY_DAMAGE * HEADSHOT_MULTIPLIER
        );
    }

    #[test]
    fn a_wall_blocks_damage() {
        let (mut app, window, _camera, _player) = test_app();
        //behind the wall: the shot lands on the wall's face, not the target
        let target = spawn_target(app.world_mut(), Vec3::new(0.0, 0.0, -6.0));
        warm_up(&mut app);
        click(&mut app, window);

        assert_eq!(health_of(app.world(), target), MAX_HEALTH);
    }

    #[test]
    fn shooting_yourself_deals_no_damage() {
        let (mut app, window, _camera, player) = test_app();
        warm_up(&mut app);
        click(&mut app, window);

        //the camera sits inside the player's own hitbox; the shot still lands
        //on the wall, not the body
        assert_eq!(health_of(app.world(), player), MAX_HEALTH);
    }
}

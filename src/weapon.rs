use bevy::{
    ecs::relationship::Relationship,
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};
use bevy_fps_controller::controller::{LogicalPlayer, RenderPlayer};
use bevy_rapier3d::prelude::*;
use lightyear::prelude::{Client, Connected, MessageSender};
use rand::random;

use crate::health::Health;
use crate::hitbox::{Headshot, Hitbox, ray_hit_player};
use crate::net::client::NetView;
use crate::net::protocol::{PlayerEventChannel, PlayerId, ShotFired};
use crate::sound::{self, SoundCue};

/// How far a shot travels before giving up, in world units.
pub const MAX_TOI: f32 = 100.0;
/// How many frames a tracer stays visible. A shot fires in one frame and the
/// tracer is gone by the next, whatever the frame rate.
const TRACER_FRAMES: u32 = 1;
/// The tracer's radius, in world units.
const TRACER_RADIUS: f32 = 0.0125 / 12.0;
/// The radius of the yellow sphere that marks where a shot lands, in world units.
const IMPACT_SPHERE_RADIUS: f32 = 0.05;
/// How long an impact marker (the yellow sphere) stays visible, in seconds.
const MARKER_LIFETIME: f32 = 3.0;
///How much a headshot multiplies the weapon's body damage.
pub const HEADSHOT_MULTIPLIER: f32 = 2.0;

/// One weapon's stats. A new weapon is a new entry in [`WEAPONS`].
#[derive(Clone, Copy)]
pub struct WeaponDef {
    /// Display name, shown by the debug HUD.
    pub name: &'static str,
    /// Shots per second, at most: the gap between shots is 1 / fire_rate,
    /// however the trigger is pressed.
    pub fire_rate: f32,
    /// Half-angle of the cone shots scatter inside, in radians.
    pub spread: f32,
    /// Shots the magazine holds. The reserve is infinite: R refills it.
    pub magazine_size: u32,
    /// The viewmodel glb carried while this weapon is equipped.
    pub model: &'static str,
    /// Where the viewmodel's root sits relative to the camera. A model is not
    /// necessarily centred on its file's origin, so this slides it into the
    /// lower right of the view.
    pub viewmodel_offset: Vec3,
    /// Uniform scale for the viewmodel: models arrive at whatever size their
    /// file author chose, this brings them to the game's.
    pub viewmodel_scale: f32,
    /// Where the tracer starts, in camera space: the weapon's muzzle, at the
    /// front of its barrel. Each model puts it somewhere different; see the
    /// SMG and sniper defs for how the numbers were found.
    pub muzzle: Vec3,
    /// The clip fired with this weapon, from the sound table; None while the weapon
    /// is silent.
    pub fire_cue: Option<SoundCue>,
    /// Damage per shot on the body, in health points; the headshot multiplier
    /// applies on top.
    pub damage: f32,
    /// True: one shot per click. False: the trigger keeps firing while held,
    /// at `fire_rate`.
    pub semi_auto: bool,
}

/// The SMG: the gun that has always been in the game.
pub const SMG: WeaponDef = WeaponDef {
    name: "SMG",
    fire_rate: 10.0,  // 600 rounds per minute
    spread: 0.02,     // about 1.1 degrees of half-angle
    magazine_size: 30,
    model: "models/weapon1.glb",
    //the SMG sits at (0.27, -0.12, -0.16) in its file, outside a narrow fov,
    //so it is shifted into the lower right of the view
    viewmodel_offset: Vec3::new(-0.16, 0.09, 0.0),
    viewmodel_scale: 1.0,
    //the front of the cone in the file, (0.2733, -0.1166, -0.2039), shifted
    //by the offset above
    muzzle: Vec3::new(0.1133, -0.0266, -0.2039),
    fire_cue: Some(SoundCue::SmgFire),
    damage: 25.0,
    semi_auto: false,
};

/// The sniper rifle: one shot per click, four seconds between them, and 75
/// damage a round.
pub const SNIPER: WeaponDef = WeaponDef {
    name: "Sniper Rifle",
    fire_rate: 0.25, // one shot every 4 s
    spread: 0.0,     // a sniper does not scatter
    magazine_size: 5,
    model: "models/snipe1.glb",
    //snipe1.glb is not centred: the whole gun sits around (1.32, -0.5, -1.5)
    //in file space, 2.56 units long, its barrel tip at (1.3185, -0.4256,
    //-2.8). Scale 0.06 makes it about 1.8 times the SMG's length; the offset
    //puts the scaled tip on the SMG's muzzle line, 6 cm further out front.
    viewmodel_offset: Vec3::new(0.0342, -0.0011, -0.092),
    viewmodel_scale: 0.06,
    muzzle: Vec3::new(0.1133, -0.0266, -0.26),
    fire_cue: Some(SoundCue::SniperFire),
    damage: 75.0,
    semi_auto: true,
};

/// Every weapon in the game, in the order the number keys equip them: 1 is the
/// SMG, 2 the sniper rifle.
pub const WEAPONS: [WeaponDef; 2] = [SMG, SNIPER];

/// The weapon a player carries: its stats, the rounds left in the magazine and
/// the seconds until another shot. Sits on the logical player.
#[derive(Component)]
pub struct Weapon {
    pub def: WeaponDef,
    pub ammo: u32,
    /// Seconds until the next shot; counts down every frame, trigger held or not.
    pub cooldown: f32,
}

impl Weapon {
    /// Fresh from the rack: full magazine, ready to fire.
    pub fn new(def: WeaponDef) -> Self {
        Self {
            def,
            ammo: def.magazine_size,
            cooldown: 0.0,
        }
    }
}

/// The gun model the camera carries: a child of the camera entity holding the
/// equipped weapon's viewmodel. `player.rs` spawns the first one; `switch_weapons`
/// swaps it when the weapon changes.
#[derive(Component)]
pub struct GunViewmodel;

/// A tracer line from muzzle to impact: the frames it has left to show.
#[derive(Component)]
pub struct Tracer {
    frames_left: u32,
}

/// A pending impact marker: a yellow sphere that appears at the shot's impact
/// point as the tracer fades. `frames_left` is TRACER_FRAMES, counting down
/// each frame.
#[derive(Component)]
pub struct ImpactMarker {
    position: Vec3,
    frames_left: u32,
}

/// A landed shot's yellow sphere, already dropped at the impact point:
/// `time_left` is MARKER_LIFETIME, counting down each frame until the sphere
/// despawns.
#[derive(Component)]
pub struct ImpactMark {
    time_left: f32,
}

//left mouse fires while the cursor is locked: an automatic weapon keeps firing
//at its rate while the trigger is held, a semi-automatic one only on the click
//that presses it, until the magazine runs dry. This must run before
//manage_cursor (see main.rs), so the click that locks the cursor still sees the
//old state and is consumed: the first shot only goes off once the cursor is
//already locked.
//a Bevy system takes one parameter per resource and query it reads
#[allow(clippy::too_many_arguments)]
pub fn fire_tracer(
    time: Res<Time>,
    mouse: Res<ButtonInput<MouseButton>>,
    cursor: Single<&CursorOptions>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &Transform), With<RenderPlayer>>,
    player: Single<(Entity, &mut Weapon), With<LogicalPlayer>>,
    hitboxes: Query<(&Hitbox, Option<&Headshot>)>,
    mut healths: Query<&mut Health>,
    remote_players: Query<&Transform, With<PlayerId>>,
    mut shot_senders: Query<&mut MessageSender<ShotFired>, (With<Client>, With<Connected>)>,
    net_view: Option<Res<NetView>>,
    rapier_context: ReadRapierContext,
    //the clips, the player's volume and the rate limit, in one resource; the real
    //game gets it from sound::SoundPlugin
    mut sounds: ResMut<sound::Sound>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let (player_entity, mut weapon) = player.into_inner();
    //the cooldown ticks whether or not the trigger is held, so bursts spaced
    //apart still respect the rate
    weapon.cooldown = (weapon.cooldown - time.delta_secs()).max(0.0);

    //a semi-auto weapon fires on the click that presses the trigger; an
    //automatic one keeps firing while it is held
    let trigger = if weapon.def.semi_auto {
        mouse.just_pressed(MouseButton::Left)
    } else {
        mouse.pressed(MouseButton::Left)
    };
    if cursor.grab_mode != CursorGrabMode::Locked || !trigger {
        return;
    }
    //a dry magazine holds fire: no shot, no sound
    if weapon.ammo == 0 {
        return;
    }
    //the rate: the next shot waits for the cooldown out, however the trigger
    //is pressed
    if weapon.cooldown > 0.0 {
        return;
    }

    //the camera has no parent, so its local transform is its world transform —
    //and unlike the GlobalTransform it is already current here: the controller
    //writes it in RunFixedMainLoop, while the GlobalTransform only syncs in
    //PostUpdate, a frame behind. Reading the stale one started the tracer a
    //frame's worth of movement beside the gun's tip while strafing.
    let camera_transform = GlobalTransform::from(*camera.1);
    //the cursor is locked, so the aim is the middle of the screen
    let Ok(aim) = camera.0.viewport_to_world(&camera_transform, window.size() / 2.0) else {
        return;
    };

    //the shot is committed: spend a round, start the cooldown, play the sound
    weapon.ammo -= 1;
    weapon.cooldown = 1.0 / weapon.def.fire_rate;
    //Your own shot, at your ear, this frame — never waited for, and never relayed
    //back to you: the server leaves your own link out (see net/server.rs).
    if let Some(cue) = weapon.def.fire_cue {
        sounds.play_here(
            &mut commands,
            time.elapsed_secs() as f64,
            cue,
            sound::SoundSource::LOCAL,
        );
    }

    //the shot comes out of the gun model's muzzle, scattered by the weapon's
    //spread, and converges on whatever the aim ray lands on
    let direction = apply_spread(*aim.direction, weapon.def.spread);
    let origin = camera_transform.translation() + camera_transform.rotation() * weapon.def.muzzle;

    //exclude the player's own collider, or every shot hits the body at range zero
    let filter = QueryFilter::new().exclude_rigid_body(player_entity);
    let Ok(context) = rapier_context.single() else {
        return;
    };
    //cast along the aim ray so the tracer converges on the crosshair at the
    //target, not at a fixed distance in front of the camera
    let hit = context.cast_ray(aim.origin, direction, MAX_TOI, true, filter);
    //hitscan: a shot that lands on a hitbox deals damage the frame it is
    //fired; the tracer is only the visual
    if let Some((hit_entity, _)) = hit
        && let Ok((hitbox, head)) = hitboxes.get(hit_entity)
    {
        let amount = match head {
            Some(_) => weapon.def.damage * HEADSHOT_MULTIPLIER,
            None => weapon.def.damage,
        };
        if let Ok(mut health) = healths.get_mut(hitbox.0) {
            health.damage(amount);
        }
    }
    let world_toi = hit.map(|(_, toi)| toi).unwrap_or(MAX_TOI);

    //in a match, the server decides what every shot hit (see net/server.rs): it
    //gets the ray, the weapon and the moment this screen showed the other
    //players at, rewinds them to it and deals the damage. The wall the ray
    //stopped at here travels too: the server has no map.
    if let Some(view_time) = net_view.as_ref().and_then(|view| view.view_time) {
        let weapon_index = WEAPONS
            .iter()
            .position(|def| def.name == weapon.def.name)
            .unwrap_or(0) as u8;
        for mut sender in &mut shot_senders {
            sender.send::<PlayerEventChannel>(ShotFired {
                origin: aim.origin,
                direction,
                max_distance: world_toi,
                weapon: weapon_index,
                view_time,
            });
        }
    }

    //remote players carry no colliders: their pose is replicated, not simulated.
    //The tracer still has to stop at one, so the ray is also tested against
    //their body and head cylinders where this screen draws them — the same
    //spot the server rewinds them to, so what stops the tracer is what the
    //server counts as a hit
    let remote_toi = remote_players
        .iter()
        .filter_map(|transform| {
            ray_hit_player(aim.origin, direction, world_toi, transform.translation)
        })
        .map(|(toi, _)| toi)
        .min_by(f32::total_cmp);
    let toi = remote_toi.unwrap_or(world_toi);

    let impact: Vec3 = aim.origin + direction * toi;
    let dir = (impact - origin).normalize();
    let length = (impact - origin).length();
    if length < f32::EPSILON {
        return;
    }

    let mesh = meshes.add(Cylinder {
        radius: TRACER_RADIUS,
        half_height: length / 2.0,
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
            translation: (origin + impact) / 2.0,
            //the cylinder's axis is Y; point it along the shot
            rotation: Quat::from_rotation_arc(Vec3::Y, dir),
            ..default()
        },
        Tracer { frames_left: TRACER_FRAMES },
    ));
    //the sphere drops where the shot landed, the same moment the tracer fades
    commands.spawn(ImpactMarker {
        position: impact,
        frames_left: TRACER_FRAMES,
    });
}

/// Nudge a direction by a random offset inside a cone of `spread` radians
/// half-angle — the weapon's spread. The offset is uniform over the disk, so
/// shots cluster near the crosshair but can land anywhere in the cone.
fn apply_spread(direction: Vec3, spread: f32) -> Vec3 {
    if spread <= 0.0 {
        return direction;
    }
    //a point in the unit disk; the sqrt keeps the sampling even across it
    let radius = random::<f32>().sqrt();
    let angle = random::<f32>() * std::f32::consts::TAU;
    let (right, up) = perpendicular_to(direction);
    //the tangent of the half-angle lifts the disk offset onto the cone's surface
    (direction + (right * angle.cos() + up * angle.sin()) * radius * spread.tan()).normalize()
}

/// Two unit vectors perpendicular to `direction`, for building the spread cone.
fn perpendicular_to(direction: Vec3) -> (Vec3, Vec3) {
    //cross with whichever axis the aim is least aligned with, so it never degenerates
    let axis = if direction.x.abs() < direction.y.abs() && direction.x.abs() < direction.z.abs() {
        Vec3::X
    } else if direction.y.abs() < direction.z.abs() {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let right = direction.cross(axis).normalize();
    let up = direction.cross(right);
    (right, up)
}

//R refills the magazine; the reserve is infinite
pub fn reload(
    keys: Res<ButtonInput<KeyCode>>,
    mut weapons: Query<&mut Weapon, With<LogicalPlayer>>,
) {
    if !keys.just_pressed(KeyCode::KeyR) {
        return;
    }
    for mut weapon in &mut weapons {
        weapon.ammo = weapon.def.magazine_size;
    }
}

//the number keys equip the weapon in that slot, like a rack: 1 is the SMG,
//2 the sniper rifle; a third weapon extends the key list. Switching hands out
//a fresh magazine (the reserve is infinite anyway) and a spent cooldown, and
//swaps the gun the camera carries when the new weapon has a different model.
pub fn switch_weapons(
    keys: Res<ButtonInput<KeyCode>>,
    mut weapon: Single<&mut Weapon, With<LogicalPlayer>>,
    viewmodel: Single<(Entity, &ChildOf), With<GunViewmodel>>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
) {
    let slot = [KeyCode::Digit1, KeyCode::Digit2]
        .into_iter()
        .position(|key| keys.just_pressed(key));
    let Some(&def) = slot.and_then(|slot| WEAPONS.get(slot)) else {
        return;
    };
    let old_model = weapon.def.model;
    weapon.def = def;
    weapon.ammo = def.magazine_size;
    weapon.cooldown = 0.0;
    if def.model == old_model {
        return;
    }
    //the old gun goes with the old weapon; the new one spawns under the same
    //parent, placed and scaled by the def the way player.rs spawns it
    let parent = viewmodel.1.get();
    commands.entity(viewmodel.0).despawn();
    commands.entity(parent).with_child((
        GunViewmodel,
        WorldAssetRoot(asset_server.load(
            GltfAssetLabel::Scene(0).from_asset(def.model),
        )),
        Transform::from_translation(def.viewmodel_offset)
            .with_scale(Vec3::splat(def.viewmodel_scale)),
    ));
}

//despawn tracers once their lifetime runs out. The frame the shot fires in is
//not counted — a tracer spawned by fire_tracer is not visible to this system
//until the next frame — so a one-frame tracer shows exactly its firing frame.
pub fn expire_tracers(
    mut tracers: Query<(Entity, &mut Tracer)>,
    mut commands: Commands,
) {
    for (entity, mut tracer) in &mut tracers {
        tracer.frames_left = tracer.frames_left.saturating_sub(1);
        if tracer.frames_left == 0 {
            commands.entity(entity).despawn();
        }
    }
}

//count down the pending impacts and, as the tracer fades, drop a
//yellow sphere at the impact point
pub fn spawn_impact_markers(
    mut markers: Query<(Entity, &mut ImpactMarker)>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (entity, mut marker) in &mut markers {
        marker.frames_left = marker.frames_left.saturating_sub(1);
        if marker.frames_left == 0 {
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
                ImpactMark { time_left: MARKER_LIFETIME },
            ));
            commands.entity(entity).despawn();
        }
    }
}

//despawn impact spheres once their lifetime runs out
pub fn expire_impact_marks(
    time: Res<Time>,
    mut marks: Query<(Entity, &mut ImpactMark)>,
    mut commands: Commands,
) {
    let dt = time.delta_secs();
    for (entity, mut mark) in &mut marks {
        mark.time_left -= dt;
        if mark.time_left <= 0.0 {
            commands.entity(entity).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{
        input::{
            keyboard::{Key, KeyboardInput, NativeKey},
            mouse::MouseButtonInput,
            ButtonState, InputPlugin,
        },
        time::TimeUpdateStrategy,
        transform::TransformPlugin,
        window::{PrimaryWindow, WindowResolution},
    };
    use bevy::audio::AudioLoader;
    use bevy::camera::RenderTargetInfo;

    use super::*;
    use crate::health::MAX_HEALTH;
    use lightyear::prelude::PeerId;

    const SIZE: (u32, u32) = (1280, 720);

    //the tests aim precisely: the real SMG scatters, which the spread test
    //checks on its own
    fn precise_def() -> WeaponDef {
        WeaponDef {
            spread: 0.0,
            ..SMG
        }
    }

    //a semi-automatic weapon fast enough that no cooldown is in the way: the
    //one-shot-per-click rule on its own, without the sniper's slow rate
    fn semi_def() -> WeaponDef {
        WeaponDef {
            fire_rate: 60.0,
            semi_auto: true,
            ..precise_def()
        }
    }

    //camera at the origin looking down -Z; the player's collider sits around the
    //camera, and a wall stands 5 m ahead.
    fn test_app() -> (App, Entity, Entity, Entity) {
        test_app_with(precise_def())
    }

    fn test_app_with(def: WeaponDef) -> (App, Entity, Entity, Entity) {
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
        //the fire-sound test loads an AudioSource; the real game gets this from AudioPlugin
        .init_asset::<AudioSource>()
        .init_asset_loader::<AudioLoader>()
        //fire_tracer plays through the sound table; the real game gets this from
        //sound::SoundPlugin
        .init_resource::<crate::sound::Sound>()
        //the gun viewmodels are WorldAssets; the real game gets this from WorldSerializationPlugin
        .init_asset::<WorldAsset>()
        .add_systems(
            Update,
            (
                fire_tracer,
                reload,
                switch_weapons,
                expire_tracers,
                spawn_impact_markers,
                expire_impact_marks,
            ),
        );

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
            Weapon::new(def),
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
        //the gun the camera carries, spawned the way player.rs spawns it, so
        //switching has something to swap
        {
            let handle = world
                .resource::<AssetServer>()
                .load(GltfAssetLabel::Scene(0).from_asset(def.model));
            world.entity_mut(camera).with_child((
                GunViewmodel,
                WorldAssetRoot(handle),
                Transform::from_translation(def.viewmodel_offset)
                    .with_scale(Vec3::splat(def.viewmodel_scale)),
            ));
        }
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

    //hold the trigger down: one Pressed message and no release, so `pressed`
    //stays true across frames
    fn hold(app: &mut App, window: Entity) {
        app.world_mut()
            .resource_mut::<Messages<MouseButtonInput>>()
            .write(MouseButtonInput {
                button: MouseButton::Left,
                state: ButtonState::Pressed,
                window,
            });
    }

    //press and release a key in separate frames, like the click helper
    fn press_key(app: &mut App, window: Entity, key: KeyCode) {
        let message = |state| KeyboardInput {
            key_code: key,
            logical_key: Key::Unidentified(NativeKey::Unidentified),
            state,
            text: None,
            repeat: false,
            window,
        };
        app.world_mut()
            .resource_mut::<Messages<KeyboardInput>>()
            .write(message(ButtonState::Pressed));
        app.update();
        app.world_mut()
            .resource_mut::<Messages<KeyboardInput>>()
            .write(message(ButtonState::Released));
        app.update();
    }

    fn ammo_of(world: &World, entity: Entity) -> u32 {
        world.entity(entity).get::<Weapon>().unwrap().ammo
    }

    //the gun the camera carries: the one entity marked GunViewmodel, under it
    fn gun_under(world: &mut World, camera: Entity) -> Entity {
        let guns = world
            .query_filtered::<Entity, With<GunViewmodel>>()
            .iter(world)
            .inspect(|gun| {
                assert_eq!(
                    world.get::<ChildOf>(*gun).unwrap().get(),
                    camera,
                    "the gun should sit under the camera"
                );
            })
            .collect::<Vec<_>>();
        assert_eq!(guns.len(), 1, "the camera should carry exactly one gun");
        guns[0]
    }

    fn tracers(world: &mut World) -> Vec<Entity> {
        world
            .query_filtered::<Entity, With<Tracer>>()
            .iter(world)
            .collect()
    }

    //the impact spheres: the entities carrying the marker's countdown
    fn impact_spheres(world: &mut World) -> Vec<Vec3> {
        world
            .query_filtered::<&Transform, With<ImpactMark>>()
            .iter(world)
            .map(|t| t.translation)
            .collect()
    }

    #[test]
    fn fires_at_the_wall_and_not_the_player() {
        let (mut app, window, _camera, _player) = test_app();
        warm_up(&mut app);
        //the tracer lives a single frame: check it on the frame the shot fires
        hold(&mut app, window);
        app.update();

        let world = app.world_mut();
        let spawned = tracers(world);
        assert_eq!(spawned.len(), 1);
        let transform = world.entity(spawned[0]).get::<Transform>().unwrap();
        //the ray is cast along the aim ray (down -Z) from the camera, so it lands on
        //the wall's front face at -4.5 m, on the crosshair line (x = 0). The tracer
        //runs from the gun's muzzle to that impact, so it converges on the
        //crosshair at the target. If the player weren't excluded, the ray would start
        //inside the player's collider and the tracer would collapse to zero length.
        let impact = Vec3::new(0.0, 0.0, -4.5);
        //the camera sits at the origin, so the muzzle is the weapon's, in world space
        let muzzle = SMG.muzzle;
        let dir = (impact - muzzle).normalize();
        //the cylinder spans muzzle to impact, so it sits at their midpoint
        assert!(
            transform.translation.abs_diff_eq((muzzle + impact) / 2.0, 1e-2),
            "{transform:?}"
        );
        //the cylinder points from the muzzle toward the crosshair target
        let axis = transform.rotation * Vec3::Y;
        assert!(axis.abs_diff_eq(dir, 1e-2), "{axis:?}");
    }

    //remote players carry no colliders: the shot must stop at their body
    //cylinder by hand, not pass through to the wall behind (see fire_tracer)
    #[test]
    fn a_shot_stops_at_a_remote_player_in_front_of_the_wall() {
        let (mut app, window, _camera, _player) = test_app();
        warm_up(&mut app);
        //a remote player, as the server replicates it: identity and position,
        //no colliders — the geometric test is what finds it
        app.world_mut().spawn((
            crate::net::protocol::PlayerId(PeerId::Entity(2)),
            Transform::from_xyz(0.0, 0.0, -3.0),
        ));
        hold(&mut app, window);
        app.update();

        let world = app.world_mut();
        let spawned = tracers(world);
        assert_eq!(spawned.len(), 1);
        let transform = world.entity(spawned[0]).get::<Transform>().unwrap();
        //the ray enters the remote player's body cylinder (radius 0.7 about
        //its axis, 3 m ahead) at z = -2.3, in front of the wall's -4.5
        let impact = Vec3::new(0.0, 0.0, -2.3);
        let muzzle = SMG.muzzle;
        let dir = (impact - muzzle).normalize();
        assert!(
            transform.translation.abs_diff_eq((muzzle + impact) / 2.0, 1e-2),
            "{transform:?}"
        );
        let axis = transform.rotation * Vec3::Y;
        assert!(axis.abs_diff_eq(dir, 1e-2), "{axis:?}");
    }

    //the camera's GlobalTransform lags its Transform by a frame: propagation runs
    //in PostUpdate, but fire_tracer reads the camera in Update. While the player
    //moves, the stale GlobalTransform sits a frame behind the gun the renderer
    //draws, so a tracer started from it begins beside the muzzle instead of at
    //it. The tracer must start at the Transform's muzzle — where the gun is drawn
    //— not at the stale GlobalTransform's.
    #[test]
    fn tracer_starts_at_the_transform_not_the_stale_global_transform() {
        let (mut app, window, camera, _player) = test_app();
        warm_up(&mut app);
        //the camera sits at the origin (its Transform), but its GlobalTransform is
        //a metre to the right, as if the camera had moved since last frame's
        //propagation: exactly the one-frame lag fire_tracer hits while strafing
        app.world_mut()
            .entity_mut(camera)
            .insert(GlobalTransform::from_translation(Vec3::X));
        //fire without another propagation pass resyncing the GlobalTransform: the
        //shot goes off in this frame's Update, before PostUpdate syncs it away
        hold(&mut app, window);
        app.update();

        let world = app.world_mut();
        let spawned = tracers(world);
        assert_eq!(spawned.len(), 1);
        let transform = world.entity(spawned[0]).get::<Transform>().unwrap();
        //the aim ray comes from the Transform at the origin, so the impact is on
        //the crosshair line at the wall and the muzzle is the weapon's from it
        let impact = Vec3::new(0.0, 0.0, -4.5);
        let muzzle = SMG.muzzle;
        let dir = (impact - muzzle).normalize();
        assert!(
            transform.translation.abs_diff_eq((muzzle + impact) / 2.0, 1e-2),
            "{transform:?}"
        );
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

        assert!(tracers(app.world_mut()).is_empty());
    }

    #[test]
    fn a_miss_spans_to_max_toi() {
        let (mut app, window, camera, _player) = test_app();
        //look away from the wall, down +X
        app.world_mut()
            .entity_mut(camera)
            .insert(Transform::from_rotation(Quat::from_rotation_y(-std::f32::consts::PI / 2.0)));
        warm_up(&mut app);
        //the tracer lives a single frame: check it on the frame the shot fires
        hold(&mut app, window);
        app.update();

        let world = app.world_mut();
        let spawned = tracers(world);
        assert_eq!(spawned.len(), 1);
        let transform = world.entity(spawned[0]).get::<Transform>().unwrap();
        //the ray is cast along the aim ray (down +X) and misses the wall, so the
        //tracer runs all the way to MAX_TOI. It spans from the muzzle (rotated
        //with the camera) to the impact 100 m out, so its midpoint sits about
        //half that way along +X.
        const NEAR: f32 = 0.1; //viewport_to_world returns the ray from the near plane
        let rot = Quat::from_rotation_y(-std::f32::consts::PI / 2.0);
        let muzzle = rot * SMG.muzzle;
        let impact = Vec3::new(NEAR + MAX_TOI, 0.0, 0.0);
        assert!(
            transform.translation.abs_diff_eq((muzzle + impact) / 2.0, 1e-2),
            "{transform:?}"
        );

        //the tracer lives a single frame, so it is long gone by now
        for _ in 0..6 {
            app.update();
        }
        assert!(tracers(app.world_mut()).is_empty());
    }

    #[test]
    fn tracer_despawns_after_its_lifetime() {
        let (mut app, window, _camera, _player) = test_app();
        warm_up(&mut app);
        hold(&mut app, window);
        //the frame the shot fires in still shows the tracer
        app.update();
        assert_eq!(tracers(app.world_mut()).len(), 1);

        //the tracer lives a single frame: the next frame it is gone
        app.update();
        assert!(tracers(app.world_mut()).is_empty());
    }

    #[test]
    fn impact_marker_appears_as_the_tracer_fades() {
        let (mut app, window, _camera, _player) = test_app();
        warm_up(&mut app);
        hold(&mut app, window);
        //the frame the shot fires in: the tracer line is up, no marker yet
        app.update();
        assert_eq!(tracers(app.world_mut()).len(), 1);
        assert!(impact_spheres(app.world_mut()).is_empty());

        //the next frame the tracer is gone and the sphere has dropped at the
        //impact point
        app.update();
        assert!(tracers(app.world_mut()).is_empty());
        let impact = Vec3::new(0.0, 0.0, -4.5);
        let spheres = impact_spheres(app.world_mut());
        assert_eq!(spheres.len(), 1, "{spheres:?}");
        assert!(spheres[0].abs_diff_eq(impact, 1e-2), "{spheres:?}");
    }

    #[test]
    fn impact_markers_despawn_after_three_seconds() {
        let (mut app, window, _camera, _player) = test_app();
        warm_up(&mut app);
        click(&mut app, window);

        //let the tracer fade and the sphere drop: a few frames past the click
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(impact_spheres(app.world_mut()).len(), 1);

        //2.5 s of life is not yet 3: the sphere is still on the wall
        for _ in 0..150 {
            app.update();
        }
        assert_eq!(impact_spheres(app.world_mut()).len(), 1);

        //3 s is 180 frames at 60 fps: past that the sphere is gone
        for _ in 0..40 {
            app.update();
        }
        assert!(impact_spheres(app.world_mut()).is_empty());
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
            MAX_HEALTH - SMG.damage
        );
    }

    #[test]
    fn a_shot_at_the_head_deals_headshot_damage() {
        let (mut app, window, _camera, _player) = test_app();
        //sink the target so its head center (1.675 above its own center, see
        //hitbox.rs) sits at the camera's height: the aim ray goes through the head
        let target = spawn_target(app.world_mut(), Vec3::new(0.0, -1.675, -2.5));
        warm_up(&mut app);
        click(&mut app, window);

        assert_eq!(
            health_of(app.world(), target),
            MAX_HEALTH - SMG.damage * HEADSHOT_MULTIPLIER
        );
    }

    #[test]
    fn the_sniper_deals_75_body_damage() {
        let (mut app, window, _camera, _player) = test_app_with(SNIPER);
        let target = spawn_target(app.world_mut(), Vec3::new(0.0, 0.0, -2.5));
        warm_up(&mut app);
        click(&mut app, window);

        //the aim ray goes straight down -Z at y = 0, through the body: 75 of
        //the target's 100 health in one shot
        assert_eq!(health_of(app.world(), target), MAX_HEALTH - 75.0);
    }

    #[test]
    fn the_snipers_headshot_doubles_its_damage() {
        let (mut app, window, _camera, _player) = test_app_with(SNIPER);
        let target = spawn_target(app.world_mut(), Vec3::new(0.0, -1.675, -2.5));
        //150 on the head is more than a full-health target holds: give it the
        //health to show the exact number
        app.world_mut()
            .entity_mut(target)
            .insert(Health {
                current: 1000.0,
                max: 1000.0,
            });
        warm_up(&mut app);
        click(&mut app, window);

        assert_eq!(health_of(app.world(), target), 1000.0 - 150.0);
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

    #[test]
    fn the_first_shot_is_immediate_and_holding_fires_at_the_rate() {
        let (mut app, window, _camera, player) = test_app();
        warm_up(&mut app);
        hold(&mut app, window);

        //the first frame fires at once: the cooldown starts spent
        app.update();
        assert_eq!(ammo_of(app.world(), player), SMG.magazine_size - 1);

        //then one shot every fire_interval. 10/s is every 6 frames at 1/60, so
        //60 frames of holding land about 10 shots; the ± is float rounding in
        //the cooldown, not a different rate. Far from firing every frame (60).
        for _ in 0..59 {
            app.update();
        }
        let shots = SMG.magazine_size - ammo_of(app.world(), player);
        assert!((8..=12).contains(&shots), "{shots} shots in 60 frames");
    }

    #[test]
    fn a_semi_auto_trigger_fires_one_shot_per_click() {
        let (mut app, window, _camera, player) = test_app_with(semi_def());
        warm_up(&mut app);
        click(&mut app, window);
        click(&mut app, window);
        //two clicks, two shots: each click's press fires once
        assert_eq!(
            ammo_of(app.world(), player),
            semi_def().magazine_size - 2
        );
    }

    #[test]
    fn holding_a_semi_auto_trigger_fires_once() {
        let (mut app, window, _camera, player) = test_app_with(semi_def());
        warm_up(&mut app);
        hold(&mut app, window);
        //60 frames of holding: an automatic weapon at this rate would empty a
        //third of the magazine; the semi-auto fires only the opening click
        for _ in 0..60 {
            app.update();
        }
        assert_eq!(ammo_of(app.world(), player), semi_def().magazine_size - 1);
    }

    #[test]
    fn the_sniper_waits_four_seconds_between_shots() {
        let (mut app, window, _camera, player) = test_app_with(SNIPER);
        warm_up(&mut app);
        click(&mut app, window);
        assert_eq!(ammo_of(app.world(), player), SNIPER.magazine_size - 1);

        //the cooldown is 4 s: a second click right away finds it still spent
        click(&mut app, window);
        assert_eq!(ammo_of(app.world(), player), SNIPER.magazine_size - 1);

        //4 s is 240 frames at 1/60 s; the slack covers the cooldown's float
        //drift before the third click can fire
        for _ in 0..250 {
            app.update();
        }
        click(&mut app, window);
        assert_eq!(ammo_of(app.world(), player), SNIPER.magazine_size - 2);
    }

    #[test]
    fn the_snipers_tracer_starts_at_its_muzzle() {
        let (mut app, window, _camera, _player) = test_app_with(SNIPER);
        warm_up(&mut app);
        //the tracer lives a single frame: check it on the frame the shot fires
        hold(&mut app, window);
        app.update();

        let world = app.world_mut();
        let spawned = tracers(world);
        assert_eq!(spawned.len(), 1);
        let transform = world.entity(spawned[0]).get::<Transform>().unwrap();
        //the aim ray goes straight down -Z at y = 0, through the wall's front
        //face at -4.5 m; the tracer runs from the sniper's muzzle — its own
        //def's, not the SMG's — to that impact
        let impact = Vec3::new(0.0, 0.0, -4.5);
        let dir = (impact - SNIPER.muzzle).normalize();
        assert!(
            transform.translation.abs_diff_eq((SNIPER.muzzle + impact) / 2.0, 1e-2),
            "{transform:?}"
        );
        let axis = transform.rotation * Vec3::Y;
        assert!(axis.abs_diff_eq(dir, 1e-2), "{axis:?}");
    }

    #[test]
    fn an_empty_magazine_holds_fire_and_r_reloads() {
        let (mut app, window, _camera, player) = test_app();
        warm_up(&mut app);
        app.world_mut()
            .entity_mut(player)
            .get_mut::<Weapon>()
            .unwrap()
            .ammo = 0;

        //dry: the click spends nothing and spawns nothing
        click(&mut app, window);
        assert_eq!(ammo_of(app.world(), player), 0);
        assert!(tracers(app.world_mut()).is_empty());

        //R refills the magazine...
        press_key(&mut app, window, KeyCode::KeyR);
        assert_eq!(ammo_of(app.world(), player), SMG.magazine_size);

        //...and the gun fires again
        hold(&mut app, window);
        app.update();
        assert_eq!(ammo_of(app.world(), player), SMG.magazine_size - 1);
        assert_eq!(tracers(app.world_mut()).len(), 1);
    }

    #[test]
    fn number_keys_switch_weapons_and_refill_the_magazine() {
        let (mut app, window, _camera, player) = test_app();
        warm_up(&mut app);
        click(&mut app, window);
        assert_eq!(ammo_of(app.world(), player), SMG.magazine_size - 1);

        press_key(&mut app, window, KeyCode::Digit2);
        {
            let weapon = app.world().entity(player).get::<Weapon>().unwrap();
            assert_eq!(weapon.def.name, SNIPER.name);
            assert!(weapon.def.semi_auto);
            //the switch hands out a fresh magazine, whatever the old one held
            assert_eq!(weapon.ammo, SNIPER.magazine_size);
        }

        press_key(&mut app, window, KeyCode::Digit1);
        {
            let weapon = app.world().entity(player).get::<Weapon>().unwrap();
            assert_eq!(weapon.def.name, SMG.name);
            assert_eq!(weapon.ammo, SMG.magazine_size);
        }
    }

    #[test]
    fn switching_swaps_the_gun_the_camera_carries() {
        let (mut app, window, camera, _player) = test_app();
        warm_up(&mut app);

        press_key(&mut app, window, KeyCode::Digit2);
        //exactly one gun left under the camera — the old one is despawned —
        //and it carries the sniper's placement
        let gun = gun_under(app.world_mut(), camera);
        let transform = app.world().entity(gun).get::<Transform>().unwrap();
        assert!(transform
            .translation
            .abs_diff_eq(SNIPER.viewmodel_offset, 1e-6));
        assert!(transform
            .scale
            .abs_diff_eq(Vec3::splat(SNIPER.viewmodel_scale), 1e-6));

        //and back: the SMG's placement again
        press_key(&mut app, window, KeyCode::Digit1);
        let back_gun = gun_under(app.world_mut(), camera);
        let transform = app.world().entity(back_gun).get::<Transform>().unwrap();
        assert!(transform
            .translation
            .abs_diff_eq(SMG.viewmodel_offset, 1e-6));
    }

    #[test]
    fn spread_keeps_shots_inside_the_cone() {
        //the real SMG, spread and all
        let (mut app, window, _camera, _player) = test_app_with(SMG);
        warm_up(&mut app);

        //hold the trigger long enough for a handful of shots, then let them land
        hold(&mut app, window);
        for _ in 0..120 {
            app.update();
        }
        for _ in 0..10 {
            app.update();
        }

        let spheres = impact_spheres(app.world_mut());
        assert!(spheres.len() >= 10, "only {} impacts", spheres.len());
        //the camera sits at the origin aiming down -Z: every impact must sit
        //inside the SMG's cone around that aim
        let aim = Vec3::NEG_Z;
        for impact in &spheres {
            let off_axis = aim.dot(impact.normalize()).acos();
            assert!(
                off_axis <= SMG.spread + 1e-3,
                "impact {impact:?} is {off_axis:?} rad off the aim"
            );
        }
        //and the shots are not all in the same place: spread actually moves them
        assert!(
            spheres.windows(2).any(|pair| pair[0] != pair[1]),
            "{spheres:?}"
        );
    }

    #[test]
    fn a_weapon_with_a_fire_cue_spawns_a_player_for_it() {
        //the real SMG's cue: the test app has no audio sink, so nothing decodes it,
        //and the clip is only ever started when the asset is ready
        let (mut app, window, _camera, _player) = test_app_with(WeaponDef {
            fire_cue: Some(SoundCue::SmgFire),
            ..precise_def()
        });
        warm_up(&mut app);
        click(&mut app, window);

        let world = app.world_mut();
        let players = world
            .query_filtered::<&AudioPlayer, ()>()
            .iter(world)
            .count();
        assert_eq!(players, 1);
    }
}

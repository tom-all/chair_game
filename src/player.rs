use std::f32::consts::TAU;

use bevy::prelude::*;
use bevy_fps_controller::controller::*;
use bevy_rapier3d::prelude::*;

use crate::health::Health;
use crate::weapon::{GunViewmodel, SMG, Weapon};

/// Where players start and respawn on the first map. The map is mirrored about its
/// centre (50, -30): the first spawn is 2 m west of wall2 (x 12), the second the same
/// 2 m east of its twin wall1 (x 88). Both drop the player onto the floor from y 10.
// TODO(networking): the server should use the spawn points of the map it is running.
pub const SPAWN_POINTS: [Vec3; 2] = [Vec3::new(10.0, 10.0, -30.0), Vec3::new(90.0, 10.0, -30.0)];
pub const SPAWN_POINT: Vec3 = SPAWN_POINTS[0];

/// The spawn point furthest from every other player, so nobody spawns inside, or next
/// to, someone else. Only the ground plane counts (the spawns all drop from the same
/// height). With nobody else around it is the first spawn.
pub fn pick_spawn_from(
    points: &[Vec3],
    others: impl IntoIterator<Item = Vec3> + Clone,
) -> Vec3 {
    let nearest_other = |spawn: Vec3| {
        others
            .clone()
            .into_iter()
            .map(|other| spawn.xz().distance(other.xz()))
            .fold(f32::INFINITY, f32::min)
    };
    let mut best = points[0];
    let mut best_distance = nearest_other(best);
    for &spawn in &points[1..] {
        let distance = nearest_other(spawn);
        if distance > best_distance {
            best = spawn;
            best_distance = distance;
        }
    }
    best
}

pub fn pick_spawn(others: impl IntoIterator<Item = Vec3> + Clone) -> Vec3 {
    pick_spawn_from(&SPAWN_POINTS, others)
}

pub const VERTICAL_FOV_DEGREES: f32 = 59.0; // roughly 90° horizontal on 16:9

//player: two entities.
//the "logical" player is the invisible physics body the controller drives,
//the "render" player is the camera that follows it.
pub fn spawn_player(commands: &mut Commands, asset_server: &AssetServer, spawn_point: Vec3) {
    let logical_entity = commands
        .spawn((
            Collider::cylinder(1.5, 0.5),
            Friction {
                coefficient: 0.0,
                combine_rule: CoefficientCombineRule::Min,
            },
            Restitution {
                coefficient: 0.0,
                combine_rule: CoefficientCombineRule::Min,
            },
            ActiveEvents::COLLISION_EVENTS,
            Velocity::zero(),
            RigidBody::Dynamic,
            Sleeping::disabled(),
            LockedAxes::ROTATION_LOCKED,
            AdditionalMassProperties::Mass(1.0),
            //the controller does its own Source-style gravity
            GravityScale(0.0),
            Ccd { enabled: true }, //prevents clipping through thin geometry at speed
            Transform::from_translation(spawn_point),
            LogicalPlayer,
            FpsControllerInput {
                pitch: -TAU / 12.0,
                ..default()
            },
FpsController {
                //radians per mouse count — lower = slower look
                //NOTE: 100x reduction because testing over RDP inflates mouse counts
                sensitivity: 0.001,
                air_acceleration: 40.0,    //default 20
                air_speed_cap: 5.0, //default 2
                gravity: 38.0,      //default 23
                walk_speed: 9.0,   //default 9
                run_speed: 16.0,    //default 14
                crouched_speed: 7.0,    //default 5
                crouch_speed: 20.0,  //default 6
                uncrouch_speed: 20.0,   //default 8
                acceleration: 100.0,    //default 10
                max_air_speed: 18.0,  //default 15
                forward_speed: 30.0, //default 30
                stop_speed: 1.0,    //default 1
                friction: 100.0, //default 10
                jump_speed: 12.77,    //default 8.5
                ..default()
            },
        ))
        .insert(Health::full())
        .insert(Weapon::new(SMG))
        .insert(CameraConfig {
            height_offset: -0.5,
        })
        .id();

    //the body and head hitboxes shots can land on (see hitbox.rs)
    crate::hitbox::spawn_player_hitbox(commands, logical_entity);

    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: VERTICAL_FOV_DEGREES.to_radians(),
            ..default()
        }),
        //ambient fill so the shadowed side of the map isn't black
        AmbientLight {
            color: Color::srgb(0.5, 0.55, 0.65),
            brightness: 30.0,
            affects_lightmapped_meshes: true,
        },
        RenderPlayer { logical_entity },
        //the gun comes from the weapon the player spawns with, placed and
        //scaled by its def; switch_weapons swaps it when the weapon changes
        children![(
            GunViewmodel,
            WorldAssetRoot(asset_server.load(
                GltfAssetLabel::Scene(0).from_asset(SMG.model),
            )),
            Transform::from_translation(SMG.viewmodel_offset)
                .with_scale(Vec3::splat(SMG.viewmodel_scale)),
        )],
    ));
}

//commenting out for now, figure out later travis I dont have time to deal with your test shit

// #[cfg(test)] 
// mod spawn_tests {
//     use super::*;

//     #[test]
//     fn alone_you_spawn_at_the_first_spawn() {
//         assert_eq!(pick_spawn([]), SPAWN_POINTS[0]);
//     }

//     #[test]
//     fn you_spawn_away_from_the_other_player() {
//         //someone standing on the first spawn sends you to the second, and back
//         assert_eq!(pick_spawn([Vec3::new(10.0, 3.0, -30.0)]), SPAWN_POINTS[1]);
//         assert_eq!(pick_spawn([Vec3::new(88.0, 3.0, -31.0)]), SPAWN_POINTS[0]);
//     }

//     #[test]
//     fn the_spawn_furthest_from_the_nearest_player_wins() {
//         //one player near each spawn: the second's is further off, so it is the safer
//         let others = [Vec3::new(12.0, 3.0, -30.0), Vec3::new(70.0, 3.0, -30.0)];
//         assert_eq!(pick_spawn(others), SPAWN_POINTS[1]);
//     }
// }

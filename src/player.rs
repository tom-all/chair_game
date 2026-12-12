use std::f32::consts::TAU;

use bevy::prelude::*;
use bevy_fps_controller::controller::*;
use bevy_rapier3d::prelude::*;

use crate::health::Health;
use crate::weapon::{SMG, Weapon};

/// Moves the gun model from where it sits in its file into the camera's view.
const GUN_VIEW_OFFSET: Vec3 = Vec3::new(-0.16, 0.09, 0.0);
pub const SPAWN_POINT: Vec3 = Vec3::new(10.0, 10.0, -30.0);   //x,y,z (actually might by x,z,y)
pub const VERTICAL_FOV_DEGREES: f32 = 59.0; // roughly 90° horizontal on 16:9

//player: two entities.
//the "logical" player is the invisible physics body the controller drives,
//the "render" player is the camera that follows it.
pub fn spawn_player(commands: &mut Commands, asset_server: &AssetServer) {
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
            Transform::from_translation(SPAWN_POINT),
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
        //the gun sits at (0.27, -0.12, -0.16) in its file, which is outside
        //bevy's default 45 degree fov, so shift it into the lower right of the
        //view; the model comes from the weapon the player spawns with
        children![(
            WorldAssetRoot(asset_server.load(
                GltfAssetLabel::Scene(0).from_asset(SMG.model),
            )),
            Transform::from_translation(GUN_VIEW_OFFSET),
        )],
    ));
}

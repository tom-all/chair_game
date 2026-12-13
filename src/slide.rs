//! STRAFTAT-style slide: world-locked decaying-force impulse (mirrors the game's
//! forceFactor model), 2s cooldown, slide-jump burst. Runs each fixed tick AFTER
//! bevy_fps_controller's move system, so it never forks the controller.
//! All feel knobs live in the constants block — tune locally at TRAVSPC.

use bevy::prelude::*;
use bevy::input::mouse::MouseButton;
use bevy_fps_controller::controller::*;
use bevy_rapier3d::prelude::*;

// ------------------------------------------------------------- tuning -----
// Starting values; ALL of these get tuned locally at TRAVSPC (see design note).
const SLIDE_COOLDOWN: f32 = 1.0; // s between slide initiations (Straftat wiki says 2; Travis tuned to 1 for faster chains)
const SLIDE_MIN_SPEED: f32 = 12.0; // min horizontal speed to start (~75% of run 16)
const SLIDE_START_SPEED: f32 = 15.0; // speed floor at trigger (pops small slides up)
const SLIDE_FORCE: f32 = 32.0; // m/s² push along locked dir, decays linearly
const SLIDE_DURATION: f32 = 1.2; // s for force to decay 1 -> 0
const SLIDE_FRICTION: f32 = 1.0; // controller friction while sliding (vs 100 normal)
const SLIDE_MAX_SPEED: f32 = 21.0; // horizontal cap while sliding (~1.3x run)
const SLIDE_STEER_RATE: f32 = 120.0; // deg/s the slide dir chases camera yaw (Straftat carve)
const SLIDE_JUMP_BURST: f32 = 5.0; // +m/s along dir on slide jump
const SLIDE_JUMP_CAP: f32 = 24.0; // horizontal cap during burst grace
const BURST_GRACE: f32 = 0.7; // s slide overrides (friction/accel/air cap) stay up after a slide jump - covers a full jump arc (~0.67 s at gravity 38)
const CROUCH_EASE_FRICTION: f32 = 4.0; // friction while easing into crouch speed (100 = instant snap); ~0.2 s from 16 to 7
const CROUCH_AIR_GRAVITY_MULT: f32 = 1.3; // gravity multiplier while holding crouch airborne (Straftat's crouchGravity); 38 -> ~49
const SLIDE_AIR_GRACE: f32 = 0.3; // s of airborne tolerance before a slide ends (crouch-drop stutter + ledge hops)
const SLIDE_FOV_KICK: f32 = 15.0; // extra degrees of vertical FOV while sliding
const SPRINT_FOV_KICK: f32 = 8.0; // extra degrees while actually sprinting (stacks with slide)
const RUN_FOV_MIN_SPEED: f32 = 10.0; // sprint FOV only above this speed (walk is 9)
const SLIDE_FOV_LERP: f32 = 8.0; // FOV smoothing rate (1/s)

#[derive(Component)]
pub struct Slide {
    active: bool,
    force_factor: f32, // 1.0 -> 0.0 over SLIDE_DURATION
    cooldown: f32,
    burst_grace: f32,
    air_time: f32,
    crouch_easing: bool, // mid-deceleration from run speed into crouch speed
    dir: Vec3, // world-locked slide direction (XZ, normalized)
    crouch_grav: bool, // gravity boosted while holding crouch airborne
    saved_friction: f32,
    saved_acceleration: f32,
    saved_max_air_speed: f32,
    saved_gravity: f32,
}

impl Slide {
    fn new(controller: &FpsController) -> Self {
        Self {
            active: false,
            force_factor: 0.0,
            cooldown: 0.0,
            burst_grace: 0.0,
            air_time: 0.0,
            crouch_easing: false,
            dir: Vec3::ZERO,
            crouch_grav: false,
            // captured once from the real controller, so local tuning of those
            // fields in player.rs is picked up automatically
            saved_friction: controller.friction,
            saved_acceleration: controller.acceleration,
            saved_max_air_speed: controller.max_air_speed,
            saved_gravity: controller.gravity,
        }
    }
}

pub struct SlidePlugin;

impl Plugin for SlidePlugin {
    fn build(&self, app: &mut App) {
        app
            // runs each frame until every player entity has a Slide; also
            // re-arms on respawn if a fresh entity is ever made
            .add_systems(First, init_slide)
            // TEST-ONLY remap, delete when done testing. Chained ahead of
            // slide_control so the crouch flag is set before it reads input.
            .add_systems(
                FixedPreUpdate,
                (mouse_back_crouch, slide_control)
                    .chain()
                    .before(fps_controller_move),
            )
            .add_systems(Update, slide_fov);
    }
}

fn init_slide(mut commands: Commands, query: Query<(Entity, &FpsController), Without<Slide>>) {
    for (entity, controller) in &query {
        commands.entity(entity).insert(Slide::new(controller));
    }
}

fn slide_control(
    time: Res<Time<Fixed>>,
    mut query: Query<(&FpsControllerInput, &mut FpsController, &mut Velocity, &mut Slide)>,
) {
    let dt = time.delta_secs();

    for (input, mut controller, mut velocity, mut slide) in query.iter_mut() {
        if slide.cooldown > 0.0 {
            slide.cooldown = (slide.cooldown - dt).max(0.0);
        }

        let grounded = controller.ground_tick >= 1;
        let hspeed = velocity.linear.xz().length();

        // Crouch air gravity (Straftat's crouchGravity): holding crouch while
        // airborne multiplies gravity - faster falls, snappier landings,
        // tighter slide-jump chains. Not slide-specific: own flag, own saved
        // value, restored on landing or crouch release. Never touches the
        // slide/grace overrides.
        if input.crouch && !grounded {
            if !slide.crouch_grav {
                controller.gravity = slide.saved_gravity * CROUCH_AIR_GRAVITY_MULT;
                slide.crouch_grav = true;
            }
        } else if slide.crouch_grav {
            controller.gravity = slide.saved_gravity;
            slide.crouch_grav = false;
        }

        // burst grace: slide physics overrides (friction, acceleration, air
        // cap) stay up after a slide jump so the burst survives the jump tick
        // and the whole flight; restore everything when the grace expires
        if slide.burst_grace > 0.0 {
            slide.burst_grace = (slide.burst_grace - dt).max(0.0);
            if slide.burst_grace <= 0.0 && !slide.active {
                controller.friction = slide.saved_friction;
                controller.acceleration = slide.saved_acceleration;
                controller.max_air_speed = slide.saved_max_air_speed;
            }
        }

        // ---- already sliding: force, cap, end conditions ----
        if slide.active {
            // slide jump: jump pressed while grounded mid-slide -> burst + end.
            // End the slide STATE but keep the physics overrides through the
            // burst grace: restoring friction-100 on the jump tick would let
            // the controller zero the burst before the player is even
            // airborne, and with crouch still held the crouch-wish (7) would
            // snap what's left to crouch speed mid-flight.
            if input.jump && grounded {
                velocity.linear.x += slide.dir.x * SLIDE_JUMP_BURST;
                velocity.linear.z += slide.dir.z * SLIDE_JUMP_BURST;
                cap_horizontal(&mut velocity.linear, SLIDE_JUMP_CAP);
                slide.active = false;
                slide.force_factor = 0.0;
                slide.air_time = 0.0;
                slide.crouch_easing = false;
                controller.max_air_speed = SLIDE_JUMP_CAP;
                slide.burst_grace = BURST_GRACE;
                continue;
            }

            // crouch released -> slide ends, no burst. Placed AFTER the
            // slide-jump check so jump + crouch-release on the same tick
            // still gets the burst (wiki: "jump and let go of crouch during
            // a slide to cancel it, giving you a burst of speed").
            if !input.crouch {
                end_slide(&mut controller, &mut slide, true);
                continue;
            }

            // Airborne tolerance: crouching shrinks the collider around its
            // center, so the player briefly drops away from the floor and the
            // ground cast misses for ~0.2 s (0.75 m drop at gravity 34 ≈ 13
            // ticks). Ending on the first missed tick killed slides two ticks
            // after they started. Only end after SLIDE_AIR_GRACE of real
            // airtime; the force keeps pushing through the stutter so speed
            // carries through the drop and over small bumps.
            if !grounded {
                slide.air_time += dt;
                if slide.air_time >= SLIDE_AIR_GRACE {
                    end_slide(&mut controller, &mut slide, true);
                    continue;
                }
            } else {
                slide.air_time = 0.0;
            }

            // Steering (Straftat carve): the slide direction chases the camera
            // yaw at a limited rate and velocity follows the direction. Smooth
            // turns keep up; fast flicks trail behind - the rate limit IS the
            // "flick tax" from Straftat's CARVE widget.
            let steer_target = Vec3::new(-input.yaw.sin(), 0.0, -input.yaw.cos());
            slide.dir = rotate_toward_xz(
                slide.dir,
                steer_target,
                SLIDE_STEER_RATE.to_radians() * dt,
            );
            let speed = velocity.linear.xz().length();
            velocity.linear.x = slide.dir.x * speed;
            velocity.linear.z = slide.dir.z * speed;

            // decaying force push along the (now steered) slide direction
            slide.force_factor = (slide.force_factor - dt / SLIDE_DURATION).max(0.0);
            velocity.linear.x += slide.dir.x * SLIDE_FORCE * slide.force_factor * dt;
            velocity.linear.z += slide.dir.z * SLIDE_FORCE * slide.force_factor * dt;
            cap_horizontal(&mut velocity.linear, SLIDE_MAX_SPEED);

            if slide.force_factor <= 0.0 {
                end_slide(&mut controller, &mut slide, true);
            }
            continue;
        }

        // ---- not sliding: maybe start one ----
        // The speed gate works because this system runs BEFORE the controller's
        // move system (see plugin registration): we read pre-friction run speed.
        if grounded && input.crouch && hspeed >= SLIDE_MIN_SPEED && slide.cooldown <= 0.0 {
            slide.dir = Vec3::new(velocity.linear.x, 0.0, velocity.linear.z).normalize_or_zero();
            if hspeed < SLIDE_START_SPEED {
                let scale = SLIDE_START_SPEED / hspeed;
                velocity.linear.x *= scale;
                velocity.linear.z *= scale;
            }
            slide.active = true;
            slide.force_factor = 1.0;
            slide.cooldown = SLIDE_COOLDOWN;
            controller.friction = SLIDE_FRICTION;
            controller.acceleration = 0.0; // kill wish-dir influence -> world-locked
            controller.max_air_speed = controller.max_air_speed.max(SLIDE_MAX_SPEED);
            slide.crouch_easing = false; // the slide owns the friction now
        }

        // ---- crouch ease ----
        // Sprinting into a crouch normally snaps 16 -> 7 instantly (friction
        // 100 + accel 100). While easing, friction temporarily drops to
        // CROUCH_EASE_FRICTION so the slowdown reads as a deceleration
        // (~0.2 s from run speed). Never fights the slide: skipped while a
        // slide is active or its burst grace holds the overrides.
        let crouch_floor = controller.crouched_speed + 0.5;
        if slide.crouch_easing {
            if !input.crouch || !grounded || slide.active || hspeed <= crouch_floor {
                controller.friction = slide.saved_friction;
                slide.crouch_easing = false;
            }
        } else if !slide.active
            && slide.burst_grace <= 0.0
            && input.crouch
            && grounded
            && hspeed > crouch_floor
        {
            controller.friction = CROUCH_EASE_FRICTION;
            slide.crouch_easing = true;
        }
    }
}

/// TEST-ONLY remap: ORs the mouse back button into the crouch input so the
/// slide can be tested without reaching for Ctrl. Behaves exactly like the
/// crouch key (crouch height, crouch speed, slide trigger). Delete this
/// system, its registration line, and the MouseButton import when done.
fn mouse_back_crouch(
    mouse: Res<ButtonInput<MouseButton>>,
    mut query: Query<&mut FpsControllerInput, With<LogicalPlayer>>,
) {
    if !mouse.pressed(MouseButton::Back) {
        return;
    }
    for mut input in &mut query {
        input.crouch = true;
    }
}

/// Rotate `from` toward `to` in the XZ plane by at most `max_angle` radians.
/// Both expected unit-ish in XZ; used for the slide's rate-limited carve.
fn rotate_toward_xz(from: Vec3, to: Vec3, max_angle: f32) -> Vec3 {
    use std::f32::consts::{PI, TAU};
    let a0 = from.z.atan2(from.x);
    let a1 = to.z.atan2(to.x);
    let mut delta = a1 - a0;
    if delta > PI {
        delta -= TAU;
    } else if delta < -PI {
        delta += TAU;
    }
    let a = a0 + delta.clamp(-max_angle, max_angle);
    Vec3::new(a.cos(), 0.0, a.sin())
}

fn cap_horizontal(vel: &mut Vec3, cap: f32) {
    let hspeed = vel.xz().length();
    if hspeed > cap && hspeed > 0.0 {
        let scale = cap / hspeed;
        vel.x *= scale;
        vel.z *= scale;
    }
}

/// Restore the controller fields we overrode. `restore_air_cap = false` keeps the
/// raised cap for the burst grace window after a slide jump.
fn end_slide(controller: &mut FpsController, slide: &mut Slide, restore_air_cap: bool) {
    controller.friction = slide.saved_friction;
    controller.acceleration = slide.saved_acceleration;
    slide.active = false;
    slide.force_factor = 0.0;
    slide.air_time = 0.0;
    if restore_air_cap {
        controller.max_air_speed = slide.saved_max_air_speed;
    }
}

fn slide_fov(
    time: Res<Time>,
    mut cameras: Query<(&RenderPlayer, &mut Projection)>,
    players: Query<(&Slide, &Velocity), With<LogicalPlayer>>,
) {
    let base = crate::player::VERTICAL_FOV_DEGREES.to_radians();
    for (render_player, mut projection) in &mut cameras {
        let Ok((slide, velocity)) = players.get(render_player.logical_entity) else {
            continue;
        };
        // Straftat-style FOV tiers: run, slide, and both stack. Run is keyed
        // off SPEED, not the sprint key: FpsControllerInput.sprint is transient
        // (the controller's clear_input resets it between frames), so reading
        // it from an Update system flips with the fixed-tick cadence and the
        // FOV target oscillates - which shook the gun (a camera child) back
        // and forth while sprinting. Speed is persistent state, and Straftat's
        // own FOV fields are speed-driven.
        let running = velocity.linear.xz().length() >= RUN_FOV_MIN_SPEED;
        let mut target = base;
        if running {
            target += SPRINT_FOV_KICK.to_radians();
        }
        if slide.active {
            target += SLIDE_FOV_KICK.to_radians();
        }
        if let Projection::Perspective(p) = &mut *projection {
            p.fov += (target - p.fov) * (SLIDE_FOV_LERP * time.delta_secs()).min(1.0);
        }
    }
}

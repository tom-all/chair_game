use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    input::mouse::MouseMotion,
    prelude::*,
};
use bevy_fps_controller::controller::*;

use crate::weapon::Weapon;

#[derive(Component)]
pub struct DebugHud;

//debug HUD: shows look angles + raw mouse motion
pub fn spawn_debug_hud(commands: &mut Commands) {
    commands.spawn((
        Text::new("debug"),
        TextFont {
            font_size: FontSize::Px(22.0),
            ..default()
        },
        TextColor(Color::srgb(1.0, 1.0, 0.0)),
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(10.0),
            left: Val::Px(10.0),
            ..default()
        },
        DebugHud,
    ));
}

//shows the look angles and raw mouse counts so we can see what's actually happening
pub fn update_debug_hud(
    mut mouse_events: MessageReader<MouseMotion>,
    input: Single<&FpsControllerInput>,
    weapon: Single<&Weapon, With<LogicalPlayer>>,
    diagnostics: Res<DiagnosticsStore>,
    mut text: Single<&mut Text, With<DebugHud>>,
) {
    let (mut dx, mut dy) = (0.0_f32, 0.0_f32);
    for event in mouse_events.read() {
        dx += event.delta.x;
        dy += event.delta.y;
    }
    //fps averaged over the recent frame history (0 until the first frame is measured)
    let fps = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(|d| d.average())
        .unwrap_or(0.0);
    text.0 = format!(
        "{:6.0} fps\nyaw: {:7.1}   pitch: {:7.1}\nmouse: {:+9.0} , {:+9.0}\narrow keys: look (RDP test)\nweapon: {} {}/{} (R reload)",
        fps,
        input.yaw.to_degrees(),
        input.pitch.to_degrees(),
        dx,
        dy,
        weapon.def.name,
        weapon.ammo,
        weapon.def.magazine_size
    );
}

#[cfg(test)]
mod tests {
    use bevy::{
        diagnostic::FrameTimeDiagnosticsPlugin,
        input::InputPlugin,
        prelude::*,
        time::TimeUpdateStrategy,
    };
    use bevy_fps_controller::controller::{FpsControllerInput, LogicalPlayer};
    use std::time::Duration;

    use super::{update_debug_hud, DebugHud};
    use crate::weapon::{SMG, Weapon};

    //the HUD shows the frame rate from the frame-time diagnostics
    #[test]
    fn hud_shows_fps() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            InputPlugin,
            FrameTimeDiagnosticsPlugin::default(),
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )))
        .add_systems(Update, update_debug_hud);

        //the HUD reads the equipped weapon, so the app needs a player carrying one
        app.world_mut()
            .spawn((FpsControllerInput::default(), LogicalPlayer, Weapon::new(SMG)));
        let hud = app.world_mut().spawn((Text::new("debug"), DebugHud)).id();

        //a few frames so the fps diagnostic has values to average
        for _ in 0..5 {
            app.update();
        }

        let text = app.world().entity(hud).get::<Text>().unwrap().0.clone();
        assert!(
            text.contains("fps"),
            "HUD should contain the fps line: {text}"
        );
        assert!(
            text.contains("60"),
            "HUD should show ~60 fps under the 1/60 s manual clock: {text}"
        );
    }
}

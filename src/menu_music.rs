use bevy::{
    picking::hover::Hovered,
    prelude::*,
    ui_widgets::{observe, Activate, Button},
};

use crate::pausemenu::GameState;

/// Marks the menu music, so it can be found and stopped.
#[derive(Component)]
struct MenuMusic;

/// Whether the player has muted the menu music. Lives for the whole session.
#[derive(Resource, Default)]
pub struct MusicSettings {
    pub muted: bool,
}

/// The two pictures for the mute button.
#[derive(Resource)]
pub struct MusicIcons {
    on: Handle<Image>,
    off: Handle<Image>,
}

impl FromWorld for MusicIcons {
    fn from_world(world: &mut World) -> Self {
        let asset_server = world.resource::<AssetServer>();
        Self {
            on: asset_server.load("ui/musicOn.png"),
            off: asset_server.load("ui/musicOff.png"),
        }
    }
}

#[derive(Component)]
struct MusicButton;

pub struct MenuMusicPlugin;

impl Plugin for MenuMusicPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MusicSettings>()
            .init_resource::<MusicIcons>()
            .add_systems(OnEnter(GameState::Menu), start_menu_music)
            .add_systems(OnEnter(GameState::Playing), stop_menu_music)
            .add_systems(Update, sync_music);
    }
}

fn start_menu_music(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    settings: Res<MusicSettings>,
    already_playing: Query<(), With<MenuMusic>>,
) {
    // Going Back from the map screen re-enters Menu: don't start a second copy
    if !already_playing.is_empty() {
        return;
    }
    commands.spawn((
        MenuMusic,
        AudioPlayer::new(asset_server.load("sounds/music/menu.ogg")),
        // start silent if the player had it muted
        PlaybackSettings {
            muted: settings.muted,
            ..PlaybackSettings::LOOP
        },
    ));
}

fn stop_menu_music(mut commands: Commands, music: Query<Entity, With<MenuMusic>>) {
    for entity in &music {
        commands.entity(entity).despawn();
    }
}

/// Keeps the sound and the button's picture in step with the setting.
fn sync_music(
    settings: Res<MusicSettings>,
    icons: Res<MusicIcons>,
    mut sinks: Query<&mut AudioSink, With<MenuMusic>>,
    mut buttons: Query<&mut ImageNode, With<MusicButton>>,
) {
    // The sink only exists once the file has loaded and started playing
    for mut sink in &mut sinks {
        if sink.is_muted() != settings.muted {
            if settings.muted {
                sink.mute();
            } else {
                sink.unmute();
            }
        }
    }

    let wanted = if settings.muted { &icons.off } else { &icons.on };
    for mut image in &mut buttons {
        if image.image != *wanted {
            image.image = wanted.clone();
        }
    }
}

/// Builds the mute button in the bottom-left corner. Add the returned entity to the
/// menu's root node so it is removed with the rest of the menu.
pub fn spawn_music_button(commands: &mut Commands, icons: &MusicIcons, muted: bool) -> Entity {
    let icon = if muted {
        icons.off.clone()
    } else {
        icons.on.clone()
    };
    commands
        .spawn((
            MusicButton,
            Button,
            Hovered::default(),
            ImageNode {
                image: icon,
                ..default()
            },
            Node {
                position_type: PositionType::Absolute,
                bottom: px(20),
                left: px(20),
                width: px(160),
                height: px(44),
                ..default()
            },
            observe(|_activate: On<Activate>, mut settings: ResMut<MusicSettings>| {
                settings.muted = !settings.muted;
            }),
        ))
        .id()
}
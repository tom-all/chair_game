use bevy::{
    color::palettes::tailwind::SLATE_300,
    input_focus::{
        tab_navigation::{TabGroup, TabIndex, TabNavigationPlugin},
        AutoFocus, InputFocus,
    },
    prelude::*,
    text::{EditableText, EditableTextFilter, TextCursorStyle},
    ui_widgets::TextInput,
    window::{CursorGrabMode, CursorOptions},
};
use bevy_fps_controller::controller::FpsController;

use crate::dummy::DummySpawner;

const BASE_SENSITIVITY: f32 = 0.001; // check the crate's default before relying on this
const MIN_MULTIPLIER: f32 = 0.1;
const MAX_MULTIPLIER: f32 = 10.0;

#[derive(States, Default, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GameState {
    #[default]
    Playing,
    Paused,
    /// Startup menu: play solo or join a friend's server.
    Menu,
    MapSelect,
    Loading,
}

#[derive(Resource)]
pub struct MouseSettings {
    pub multiplier: f32, // 1.0 = the crate's default feel
}

impl Default for MouseSettings {
    fn default() -> Self {
        Self { multiplier: 1.0 }
    }
}

#[derive(Component)]
struct PauseMenuRoot;

#[derive(Component)]
struct SensitivityInput;

#[derive(Component)]
struct CurrentValueLabel;

#[derive(Component)]
struct DummyInput;

#[derive(Component)]
struct DummyValueLabel;
pub struct PauseMenuPlugin;

impl Plugin for PauseMenuPlugin {
    fn build(&self, app: &mut App) {
        // GameState is registered in main.rs (insert_state) so the initial state can be
        // Menu or Playing; the menu plugin is added only when the menu is shown.
        app.add_plugins(TabNavigationPlugin)
            .init_resource::<MouseSettings>()
            .add_systems(
                Update,
                (
                    toggle_pause,
                    apply_sensitivity,
                    submit_sensitivity,
                    submit_dummy,
                    update_value_label,
                ),
            )
            .add_systems(OnEnter(GameState::Paused), (enter_pause, spawn_menu))
            .add_systems(OnExit(GameState::Paused), (exit_pause, despawn_menu));
    }
}

fn toggle_pause(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<GameState>>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    // Escape does nothing in the menu: the menu owns the cursor and the buttons.
    if matches!(state.get(), GameState::Menu | GameState::MapSelect |GameState::Loading) {
        return;
    }
    if keys.just_pressed(KeyCode::Escape) {
        next_state.set(match state.get() {
            GameState::Playing => GameState::Paused,
            _ => GameState::Playing,
        });
    }
}

fn enter_pause(
    mut cursor: Single<&mut CursorOptions>,
    mut controllers: Query<&mut FpsController>,
) {
    cursor.grab_mode = CursorGrabMode::None;
    cursor.visible = true;
    for mut controller in &mut controllers {
        controller.enable_input = false;
    }
}

fn exit_pause(
    mut cursor: Single<&mut CursorOptions>,
    mut controllers: Query<&mut FpsController>,
) {
    cursor.grab_mode = CursorGrabMode::Locked;
    cursor.visible = false;
    for mut controller in &mut controllers {
        controller.enable_input = true;
    }
}

fn spawn_menu(mut commands: Commands, settings: Res<MouseSettings>, spawner: Res<DummySpawner>) {
    // The text field
    let input = commands
        .spawn((
            Node {
                border: px(2).all(),
                ..default()
            },
            BorderColor::from(Color::from(SLATE_300)),
            SensitivityInput,
            TextInput,
            EditableText {
                visible_width: Some(10.0),
                allow_newlines: false,
                max_characters: Some(6),
                ..default()
            },
            EditableTextFilter::new(|c| c.is_ascii_digit() || c == '.'),
            TextLayout::no_wrap(),
            TextFont {
                font_size: FontSize::Px(24.0),
                ..default()
            },
            TextCursorStyle::default(),
            TabIndex(0),
            BackgroundColor(Color::srgb(0.2, 0.2, 0.2)),
        ))
        .id();

    // Container that gives the field focus as soon as the menu opens
    let input_container = commands
        .spawn((Node::default(), AutoFocus, TabGroup::new(0)))
        .id();
    commands.entity(input_container).add_children(&[input]);

    // Text lines
    let title = commands
        .spawn((
            Text::new("Paused"),
            TextFont {
                font_size: FontSize::Px(40.0),
                ..default()
            },
        ))
        .id();

    let hint = commands
        .spawn((
            Text::new("Mouse sensitivity (0.1 - 10). Type a number and press Enter."),
            TextFont {
                font_size: FontSize::Px(20.0),
                ..default()
            },
        ))
        .id();

    let value_label = commands
        .spawn((
            Text::new(format!("Current: {:.2}", settings.multiplier)),
            TextFont {
                font_size: FontSize::Px(24.0),
                ..default()
            },
            CurrentValueLabel,
        ))
        .id();

    // The dummy setting: a second field, reached with Tab, taking on or off
    let dummy_hint = commands
        .spawn((
            Text::new("Test dummy: type on or off and press Enter."),
            TextFont {
                font_size: FontSize::Px(20.0),
                ..default()
            },
        ))
        .id();

    let dummy_input = commands
        .spawn((
            Node {
                border: px(2).all(),
                ..default()
            },
            BorderColor::from(Color::from(SLATE_300)),
            DummyInput,
            TextInput,
            EditableText {
                visible_width: Some(10.0),
                allow_newlines: false,
                max_characters: Some(3),
                ..default()
            },
            EditableTextFilter::new(|c| c.is_ascii_alphabetic()),
            TextLayout::no_wrap(),
            TextFont {
                font_size: FontSize::Px(24.0),
                ..default()
            },
            TextCursorStyle::default(),
            TabIndex(1),
            BackgroundColor(Color::srgb(0.2, 0.2, 0.2)),
        ))
        .id();

    // its own tab group, so Tab moves from the sensitivity field to this one
    let dummy_container = commands
        .spawn((Node::default(), TabGroup::new(1)))
        .id();
    commands.entity(dummy_container).add_children(&[dummy_input]);

    let dummy_label = commands
        .spawn((
            Text::new(if spawner.enabled {
                "Current: on"
            } else {
                "Current: off"
            }),
            TextFont {
                font_size: FontSize::Px(24.0),
                ..default()
            },
            DummyValueLabel,
        ))
        .id();

    // Column holding everything
    let panel = commands
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(16),
            padding: px(24).all(),
            ..default()
        })
        .id();
    commands
        .entity(panel)
        .add_children(&[title, hint, input_container, value_label, dummy_hint, dummy_container, dummy_label]);

    // Full-screen dimmed backdrop that centers the panel
    let root = commands
        .spawn((
            PauseMenuRoot,
            Node {
                width: percent(100),
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.6)),
        ))
        .id();
    commands.entity(root).add_children(&[panel]);
}

fn despawn_menu(mut commands: Commands, roots: Query<Entity, With<PauseMenuRoot>>) {
    for entity in &roots {
        commands.entity(entity).despawn();
    }
}

fn apply_sensitivity(
    settings: Res<MouseSettings>,
    mut controllers: Query<&mut FpsController>,
) {
    for mut controller in &mut controllers {
        controller.sensitivity = BASE_SENSITIVITY * settings.multiplier;
    }
}

fn submit_sensitivity(
    input_focus: Res<InputFocus>,
    keys: Res<ButtonInput<KeyCode>>,
    mut inputs: Query<&mut EditableText, With<SensitivityInput>>,
    mut settings: ResMut<MouseSettings>,
) {
    if keys.just_pressed(KeyCode::Enter)
        && let Some(entity) = input_focus.get()
        && let Ok(mut text) = inputs.get_mut(entity)
    {
        if let Ok(value) = text.value().to_string().trim().parse::<f32>() {
            settings.multiplier = value.clamp(MIN_MULTIPLIER, MAX_MULTIPLIER);
        }
        text.clear();
    }
}

fn update_value_label(
    settings: Res<MouseSettings>,
    mut labels: Query<&mut Text, With<CurrentValueLabel>>,
) {
    if settings.is_changed() {
        for mut text in &mut labels {
            text.0 = format!("Current: {:.2}", settings.multiplier);
        }
    }
}

/// The dummy field takes "on" or "off" in any case; anything else is ignored.
fn parse_on_off(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn submit_dummy(
    input_focus: Res<InputFocus>,
    keys: Res<ButtonInput<KeyCode>>,
    mut inputs: Query<&mut EditableText, With<DummyInput>>,
    mut spawner: ResMut<DummySpawner>,
    mut labels: Query<&mut Text, With<DummyValueLabel>>,
) {
    if keys.just_pressed(KeyCode::Enter)
        && let Some(entity) = input_focus.get()
        && let Ok(mut text) = inputs.get_mut(entity)
    {
        if let Some(enabled) = parse_on_off(&text.value().to_string()) {
            spawner.enabled = enabled;
            for mut label in &mut labels {
                label.0 = if enabled {
                    "Current: on".into()
                } else {
                    "Current: off".into()
                };
            }
        }
        text.clear();
    }
}

#[cfg(test)]
mod tests {
    use bevy::{
        input::{
            keyboard::{Key, KeyboardInput, NativeKey},
            ButtonState, InputPlugin,
        },
        input_focus::FocusCause,
    };

    use super::*;

    #[test]
    fn the_dummy_field_accepts_on_and_off() {
        assert_eq!(parse_on_off("on"), Some(true));
        assert_eq!(parse_on_off("OFF"), Some(false));
        assert_eq!(parse_on_off("  On "), Some(true));
        assert_eq!(parse_on_off("maybe"), None);
        assert_eq!(parse_on_off(""), None);
    }

    fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, InputPlugin))
            .init_resource::<InputFocus>()
            .init_resource::<DummySpawner>()
            .add_systems(Update, submit_dummy);
        app
    }

    //one frame carries the Enter message, which is all just_pressed needs
    fn press_enter(app: &mut App) {
        let window = app.world_mut().spawn_empty().id();
        app.world_mut()
            .resource_mut::<Messages<KeyboardInput>>()
            .write(KeyboardInput {
                key_code: KeyCode::Enter,
                logical_key: Key::Unidentified(NativeKey::Unidentified),
                state: ButtonState::Pressed,
                text: None,
                repeat: false,
                window,
            });
        app.update();
    }

    //type into the field the way the text system would, then focus it
    fn dummy_field(app: &mut App, typed: &str) -> Entity {
        let field = app.world_mut().spawn((DummyInput, EditableText::default())).id();
        app.world_mut()
            .entity_mut(field)
            .get_mut::<EditableText>()
            .unwrap()
            .editor
            .set_text(typed);
        app.world_mut()
            .resource_mut::<InputFocus>()
            .set(field, FocusCause::Navigated);
        field
    }

    #[test]
    fn enter_on_the_dummy_field_flips_the_setting() {
        let mut app = test_app();
        let field = dummy_field(&mut app, "off");
        let label = app
            .world_mut()
            .spawn((Text::new("Current: on"), DummyValueLabel))
            .id();

        press_enter(&mut app);

        let world = app.world();
        assert!(
            !world.resource::<DummySpawner>().enabled,
            "off should take"
        );
        assert_eq!(
            world.entity(label).get::<Text>().unwrap().0,
            "Current: off"
        );
        assert_eq!(
            world.entity(field).get::<EditableText>().unwrap().value().to_string(),
            "",
            "the field clears for the next entry"
        );
    }

    #[test]
    fn anything_else_in_the_dummy_field_is_ignored() {
        let mut app = test_app();
        dummy_field(&mut app, "maybe");

        press_enter(&mut app);

        assert!(
            app.world().resource::<DummySpawner>().enabled,
            "the setting should not move"
        );
    }
}
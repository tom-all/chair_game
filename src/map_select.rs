use bevy::{
    picking::hover::Hovered,
    prelude::*,
    ui_widgets::{Activate, Button},
};

use crate::loading::{SelectedMap, MAPS};
use crate::pausemenu::GameState;

pub struct MapSelectPlugin;

impl Plugin for MapSelectPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(GameState::MapSelect), spawn_map_select);
    }
}

fn spawn_map_select(mut commands: Commands, asset_server: Res<AssetServer>) {
    let background: Handle<Image> = asset_server.load("ui/whichmap.png");
    // UI needs a camera, and the main menu's camera was removed when it closed
    commands.spawn((Camera2d, DespawnOnExit(GameState::MapSelect)));

    commands
        .spawn((
            DespawnOnExit(GameState::MapSelect),
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: px(16),
                ..default()
            },
            ImageNode {
                image: background,
                ..default()
            },
        ))
        .with_children(|parent| {
            // parent.spawn((
            //     Text::new("Select a map"),
            //     TextFont {
            //         font_size: FontSize::Px(48.0),
            //         ..default()
            //     },
            // ));

            // One button per entry in MAPS
            for (index, map) in MAPS.iter().enumerate() {
                parent.spawn(map_button(map.name)).observe(
                    move |_: On<Activate>,
                          mut selected: ResMut<SelectedMap>,
                          mut next_state: ResMut<NextState<GameState>>| {
                        selected.0 = index;
                        next_state.set(GameState::Loading);
                    },
                );
            }

            parent.spawn(map_button("Back")).observe(
                |_: On<Activate>, mut next_state: ResMut<NextState<GameState>>| {
                    next_state.set(GameState::Menu);
                },
            );
        });
}

fn map_button(label: &str) -> impl Bundle {
    (
        Button,
        Hovered::default(),
        Node {
            width: px(280),
            height: px(60),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Color::srgb(0.2, 0.2, 0.25)),
        children![(
            Text::new(label),
            TextFont {
                font_size: FontSize::Px(26.0),
                ..default()
            },
        )],
    )
}
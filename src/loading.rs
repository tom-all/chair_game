use bevy::{
    asset::{LoadState, UntypedHandle},
    gltf::Gltf,
    prelude::*,
};

use crate::pausemenu::GameState;

//everything the game needs to know about one map
pub struct MapDef {
    pub name: &'static str,
    pub scene_path: &'static str,
    pub spawn_points: &'static [Vec3],
    /// Other .glb files only this map uses (props, etc.)
    pub extra_assets: &'static [&'static str],
}

//map list
pub const MAPS: &[MapDef] = &[
    MapDef {
        name: "brawl",
        scene_path: "maps/map1.glb",
        spawn_points: &crate::player::SPAWN_POINTS,
        extra_assets: &[],
    },
    MapDef {
        name: "lansdowne",
        scene_path: "maps/lansdowne.glb",
        spawn_points: &[Vec3::new(10.0, 10.0, -30.0), Vec3::new(90.0, 10.0, -30.0)],
        extra_assets: &[],
    },
    MapDef {
        name: "first ever",
        scene_path: "maps/first.glb",
        spawn_points: &[Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, 5.0, 0.0)],
        extra_assets: &[],
    },
    
];

//index into MAPS, set by the map-select screen (solo play)
#[derive(Resource, Default)]
pub struct SelectedMap(pub usize);

impl SelectedMap {
    //spawn points of the selected map.
    pub fn spawn_points(&self) -> &'static [Vec3] {
        MAPS[self.0].spawn_points
    }
}

//handles for the map being loaded or played
//while this exists assets stay in memory, removing it lets Bevy free them.
#[derive(Resource)]
struct MapAssets(Vec<UntypedHandle>);

pub struct LoadingPlugin;

impl Plugin for LoadingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SelectedMap>()
            .add_systems(OnEnter(GameState::Loading), start_loading)
            .add_systems(Update, check_loaded.run_if(in_state(GameState::Loading)))
            .add_systems(OnEnter(GameState::Menu), release_map_assets);
    }
}

fn start_loading(
    mut commands: Commands,
    selected: Res<SelectedMap>,
    asset_server: Res<AssetServer>,
    sounds: Res<crate::sound::Sound>,
) {
    let map = &MAPS[selected.0];

    let mut handles: Vec<UntypedHandle> =
        vec![asset_server.load::<Gltf>(map.scene_path).untyped()];
    for path in map.extra_assets {
        handles.push(asset_server.load::<Gltf>(*path).untyped());
    }
    //the sound clips too: a match should not open on a silent first shot. The library
    //keeps its own handles, so dropping these here does not unload them
    handles.extend(sounds.untyped_handles());
    commands.insert_resource(MapAssets(handles));

    // Loading screen: it needs its own camera, since the player's doesn't exist yet
    commands.spawn((Camera2d, DespawnOnExit(GameState::Loading)));
    commands.spawn((
        DespawnOnExit(GameState::Loading),
        Node {
            width: percent(100),
            height: percent(100),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        BackgroundColor(Color::srgb(0.05, 0.05, 0.07)),
        children![(
            Text::new(format!("Loading {}...", map.name)),
            TextFont {
                font_size: FontSize::Px(36.0),
                ..default()
            },
        )],
    ));
}

fn check_loaded(
    asset_server: Res<AssetServer>,
    assets: Res<MapAssets>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    let mut all_loaded = true;
    for handle in &assets.0 {
        if let LoadState::Failed(err) = asset_server.load_state(handle.id()) {
            // Don't hang on a loading screen forever
            error!("Map asset failed to load: {err}");
            next_state.set(GameState::Menu);
            return;
        }
        if !asset_server.is_loaded_with_dependencies(handle.id()) {
            all_loaded = false;
        }
    }
    if all_loaded {
        next_state.set(GameState::Playing);
    }
}

fn release_map_assets(mut commands: Commands) {
    commands.remove_resource::<MapAssets>();
}
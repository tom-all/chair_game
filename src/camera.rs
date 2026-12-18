use bevy::{
    prelude::*,
    window::{CursorGrabMode, CursorOptions, Window},
};
use bevy_fps_controller::controller::*;

use crate::pausemenu::GameState;

//click to capture the mouse (and enable the controller), esc to release;
//the capturing click is consumed, so a shot only fires once the cursor is locked.
//see sync_cursor_on_focus_loss for why a click can be needed again mid-game
pub fn manage_cursor(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<GameState>>,
    mut cursor: Single<&mut CursorOptions>,
    mut controllers: Query<&mut FpsController>,
) {
    // The menu owns the cursor: a click there must not lock it or enable the controllers.
    if *state.get() == GameState::Menu {
        return;
    }
    if mouse.just_pressed(MouseButton::Left) && cursor.grab_mode != CursorGrabMode::Locked {
        cursor.visible = false;
        cursor.grab_mode = CursorGrabMode::Locked;
        for mut controller in &mut controllers {
            controller.enable_input = true;
        }
    }
    if keys.just_pressed(KeyCode::Escape) {
        cursor.visible = true;
        cursor.grab_mode = CursorGrabMode::None;
        for mut controller in &mut controllers {
            controller.enable_input = false;
        }
    }
}

/// The OS silently releases the cursor lock whenever the window loses focus
/// (alt-tab, clicking another window, an overlay popup). winit applies the grab
/// once and never re-applies it, and `CursorOptions` only stores what we asked
/// for, so `grab_mode` still reads `Locked` afterwards: the click handler in
/// `manage_cursor` never re-locks and the player is left with a cursor that
/// wanders off-screen and a camera that no longer responds to clicks.
///
/// Track the focus transition and reset the logical lock state when focus is
/// lost, so the next click re-locks the cursor. Controller input is disabled
/// immediately, so stray mouse motion can't spin the camera while unlocked.
pub fn sync_cursor_on_focus_loss(
    windows: Single<&Window>,
    mut cursor: Single<&mut CursorOptions>,
    mut controllers: Query<&mut FpsController>,
    state: Res<State<GameState>>,
    mut was_focused: Local<bool>,
) {
    let focused = windows.focused;
    let lost_focus = *was_focused && !focused;
    *was_focused = focused;
    if !lost_focus || *state.get() != GameState::Playing {
        return;
    }
    if cursor.grab_mode == CursorGrabMode::Locked {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
        for mut controller in &mut controllers {
            controller.enable_input = false;
        }
    }
}

use crate::{
    EditorCommand, Gallery, Palette, editor_command_menu_item, editor_menu_command, frame_image_commands,
    playback_clock, run_editor_command,
};
use dynamic_aero2_for_gpui::controls;
use gpui::{Context, Div, prelude::*};

pub(crate) fn menu(view: &Gallery, palette: Palette, cx: &Context<Gallery>) -> Div {
    let theme = palette.theme();
    let command = |(action, label, shortcut, enabled)| {
        editor_command_menu_item(view, action, label, shortcut, enabled, theme, cx, move |view, window, cx| {
            run_editor_command(view, action, window, cx)
        })
    };
    let actions = [
        (EditorCommand::PlayPause, "再生 / 一時停止", Some("Space"), true),
        (EditorCommand::StopPlayback, "停止して先頭に戻る", None, view.is_playing || view.project.current_frame != 0),
        (EditorCommand::SeekStart, "先頭フレームへ", Some("Home"), view.project.current_frame != 0),
        (EditorCommand::SeekEnd, "末尾フレームへ", Some("End"), view.project.tracks.iter().any(|track| !track.clips.is_empty())),
        (EditorCommand::StepFrame { forward: false }, "1フレーム戻る", Some("←"), view.project.current_frame != 0),
        (EditorCommand::StepFrame { forward: true }, "1フレーム進む", Some("→"), true),
        (EditorCommand::StepSecond { forward: false }, "1秒戻る", None, view.project.current_frame != 0),
        (EditorCommand::StepSecond { forward: true }, "1秒進む", None, true),
    ];
    controls::menu_popup(theme).w(gpui::px(260.))
        .children(actions.into_iter().enumerate().map(|(index, action)| {
            command(action).when(index == 0, |row| row.track_focus(&view.edit_pane_focus))
        }))
        .child(controls::menu_separator(theme))
        .child(editor_menu_command("リピート再生", None, view.repeat_preview, true, theme, cx,
            |view, window, cx| run_editor_command(view, EditorCommand::ToggleRepeat, window, cx)))
        .children([
            (EditorCommand::PreviewSpeed { step: -1 }, "プレビューを遅くする", view.preview_speed > playback_clock::PREVIEW_SPEEDS[0].0),
            (EditorCommand::PreviewSpeed { step: 1 }, "プレビューを速くする", view.preview_speed < playback_clock::PREVIEW_SPEEDS.last().unwrap().0),
            (EditorCommand::PreviewSpeed { step: 0 }, "プレビューを等速に戻す", view.preview_speed != 100),
        ].into_iter().map(|(action, label, enabled)| command((action, label, None, enabled))))
        .child(controls::menu_separator(theme))
        .children([
            (EditorCommand::PreviewZoom { factor: Some(1.25) }, "プレビューを拡大", view.preview_zoom.is_none_or(|scale| scale < 8.)),
            (EditorCommand::PreviewZoom { factor: Some(0.8) }, "プレビューを縮小", view.preview_zoom.is_none_or(|scale| scale > 0.01)),
            (EditorCommand::PreviewZoom { factor: None }, "プレビューをフィット", view.preview_zoom.is_some()),
        ].into_iter().map(|(action, label, enabled)| command((action, label, None, enabled))))
        .child(controls::menu_separator(theme))
        .when(view.packages.enabled("publish"), |menu| menu.children(frame_image_commands(theme, cx)))
}

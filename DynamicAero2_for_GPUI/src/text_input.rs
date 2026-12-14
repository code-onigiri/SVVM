//! Single-line, themed text editing, adapted from GPUI 0.2.2's input example.
//! Original work by Zed Industries, licensed under Apache-2.0 (see upstream/LICENSE.GPUI).
//! This version adds Aero2 styling, horizontal scrolling, and scoped edit actions.

use crate::{ThemeKind, controls::{menu_command, menu_popup}};
use std::{ops::Range, rc::Rc};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, GlobalElementId, Hsla,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    Pixels, Point, ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle,
    Window, actions, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    aero_text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        Paste,
        Cut,
        Copy,
        Submit,
        Cancel,
    ]
);

/// Install the single-line input shortcuts once on the application.
pub fn bind_keys(cx: &mut App) {
    let scope = Some("AeroTextInput");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, scope),
        KeyBinding::new("delete", Delete, scope),
        KeyBinding::new("left", Left, scope),
        KeyBinding::new("right", Right, scope),
        KeyBinding::new("shift-left", SelectLeft, scope),
        KeyBinding::new("shift-right", SelectRight, scope),
        KeyBinding::new("home", Home, scope),
        KeyBinding::new("end", End, scope),
        KeyBinding::new("ctrl-a", SelectAll, scope),
        KeyBinding::new("ctrl-c", Copy, scope),
        KeyBinding::new("ctrl-x", Cut, scope),
        KeyBinding::new("ctrl-v", Paste, scope),
        KeyBinding::new("enter", Submit, scope),
        KeyBinding::new("escape", Cancel, scope),
    ]);
}

pub enum TextInputEvent {
    Submit,
    Cancel,
}

/// A themed single-line field. Embed its entity in a GPUI view.
pub struct TextInput {
    theme: ThemeKind,
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: Option<SharedString>,
    height: f32,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<Rc<TextLayout>>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    scroll_x: Pixels,
    align_right: bool,
    context_menu: Option<Point<Pixels>>,
    context_menu_selected: usize,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl TextInput {
    pub fn new(text: impl Into<SharedString>, theme: ThemeKind, cx: &mut Context<Self>) -> Self {
        let content = single_line(&text.into());
        let end = content.len();
        Self {
            theme,
            focus_handle: cx.focus_handle().tab_stop(true),
            content,
            placeholder: None,
            height: 26.,
            selected_range: end..end,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            scroll_x: px(0.),
            align_right: false,
            context_menu: None,
            context_menu_selected: 0,
        }
    }

    /// Set the field height; text sizing scales from the 26px default.
    pub fn with_height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// Show placeholder text while the field is empty.
    pub fn with_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    /// An enclosing inline editor must not commit on clicks in the deferred menu.
    pub fn context_menu_open(&self) -> bool {
        self.context_menu.is_some()
    }

    /// Start with the current value selected, ready to replace.
    pub fn selected(mut self) -> Self {
        self.selected_range = 0..self.content.len();
        self
    }

    /// Align values against the right edge when they fit inside the field.
    pub fn right_aligned(mut self) -> Self {
        self.align_right = true;
        self
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Current selection in UTF-8 bytes.
    pub fn selection(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    /// Position the caret at a UTF-8 boundary after splitting or joining lines.
    pub fn set_caret(&mut self, byte: usize, cx: &mut Context<Self>) {
        assert!(self.content.is_char_boundary(byte));
        self.move_to(byte, cx);
    }

    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.content = single_line(&text.into());
        self.marked_range = None;
        self.move_to(self.content.len(), cx);
    }

    pub fn set_theme(&mut self, theme: ThemeKind, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_none() {
            cx.emit(TextInputEvent::Submit);
        }
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        } else if self.marked_range.is_none() {
            cx.emit(TextInputEvent::Cancel);
        }
    }

    fn open_context_menu(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.prevent_default();
        cx.stop_propagation();
        if self.marked_range.is_none() {
            self.context_menu = Some(event.position);
            self.context_menu_selected = self
                .context_menu_enabled()
                .iter()
                .position(|enabled| *enabled)
                .unwrap_or(0);
            window.focus(&self.focus_handle);
            cx.notify();
        }
    }

    fn context_menu_enabled(&self) -> [bool; 5] {
        let composing = self.marked_range.is_some();
        let has_selection = !self.selected_range.is_empty();
        [
            has_selection && !composing,
            has_selection && !composing,
            !composing,
            !composing
                && (has_selection || self.selected_range.end < self.content.len()),
            !composing && self.selected_range != (0..self.content.len()),
        ]
    }

    fn on_context_menu_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.context_menu.is_none() {
            return;
        }
        let enabled = self.context_menu_enabled();
        match event.keystroke.key.as_str() {
            "escape" => self.context_menu = None,
            "up" | "down" => {
                let step = if event.keystroke.key == "up" { 4 } else { 1 };
                for _ in 0..enabled.len() {
                    self.context_menu_selected =
                        (self.context_menu_selected + step) % enabled.len();
                    if enabled[self.context_menu_selected] {
                        break;
                    }
                }
            }
            "enter" if enabled[self.context_menu_selected] => {
                self.run_menu_action(TEXT_MENU[self.context_menu_selected].0, window, cx);
            }
            _ => {}
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn run_menu_action(
        &mut self,
        action: TextMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        match action {
            TextMenuAction::Cut => self.cut(&Cut, window, cx),
            TextMenuAction::Copy => self.copy(&Copy, window, cx),
            TextMenuAction::Paste => self.paste(&Paste, window, cx),
            TextMenuAction::Delete => self.delete(&Delete, window, cx),
            TextMenuAction::SelectAll => self.select_all(&SelectAll, window, cx),
        }
        window.focus(&self.focus_handle);
        cx.notify();
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx)
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx)
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;

        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }

        let (Some(bounds), Some(line)) = (
            self.last_bounds.as_ref(),
            self.last_layout.as_ref().map(|layout| &layout.line),
        ) else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        if line.text != self.content {
            return self.cursor_offset();
        }
        line.closest_index_for_x(position.x - bounds.left() + self.scroll_x)
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        utf8_offset(&self.content, offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.content[..offset].encode_utf16().count()
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn replace_range(&mut self, range: Range<usize>, text: &str) {
        self.content = format!(
            "{}{}{}",
            &self.content[..range.start],
            text,
            &self.content[range.end..]
        )
        .into();
    }
}

fn single_line(text: &str) -> SharedString {
    text.replace("\r\n", " ")
        .replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ")
        .into()
}

fn utf8_offset(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > utf16_offset {
            return byte;
        }
    }
    text.len()
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        let new_text = single_line(new_text);
        self.replace_range(range.clone(), &new_text);
        self.marked_range = None;
        self.move_to(range.start + new_text.len(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        let new_text = single_line(new_text);
        self.replace_range(range.clone(), &new_text);
        let end = range.start + new_text.len();
        self.marked_range = (!new_text.is_empty()).then_some(range.start..end);
        self.selected_range = new_selected_range_utf16
            .map(|selection| {
                (range.start + utf8_offset(&new_text, selection.start))
                    ..(range.start + utf8_offset(&new_text, selection.end))
            })
            .unwrap_or(end..end);
        self.selection_reversed = false;

        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = &self.last_layout.as_ref()?.line;
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() - self.scroll_x + last_layout.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() - self.scroll_x + last_layout.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        if !bounds.contains(&point) {
            return None;
        }
        let last_layout = &self.last_layout.as_ref()?.line;

        if last_layout.text != self.content {
            return None;
        }
        let utf8_index = last_layout.index_for_x(point.x - bounds.left() + self.scroll_x)?;
        Some(self.offset_to_utf16(utf8_index))
    }
}

#[derive(Clone, Copy)]
enum TextMenuAction {
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

const TEXT_MENU: [(TextMenuAction, &str, Option<&str>); 5] = [
    (TextMenuAction::Cut, "切り取り", Some("Ctrl+X")),
    (TextMenuAction::Copy, "コピー", Some("Ctrl+C")),
    (TextMenuAction::Paste, "貼り付け", Some("Ctrl+V")),
    (TextMenuAction::Delete, "削除", Some("Delete")),
    (TextMenuAction::SelectAll, "すべて選択", Some("Ctrl+A")),
];

struct TextLayout {
    line: ShapedLine,
    font: Font,
    font_size: Pixels,
    color: Hsla,
    marked: Option<Range<usize>>,
    placeholder: Option<ShapedLine>,
    placeholder_text: Option<SharedString>,
}

impl TextInput {
    fn layout(&self, window: &Window) -> Rc<TextLayout> {
        let style = window.text_style();
        let font = style.font();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let color = style.color;
        if let Some(layout) = &self.last_layout
            && layout.line.text == self.content
            && layout.font == font
            && layout.font_size == font_size
            && layout.color == color
            && layout.marked == self.marked_range
            && layout.placeholder_text == self.placeholder
        {
            return layout.clone();
        }

        let marked = self.marked_range.clone();
        let run = TextRun {
            len: self.content.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = marked.as_ref() {
            vec![
                TextRun {
                    len: marked_range.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: self.content.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let line = window
            .text_system()
            .shape_line(self.content.clone(), font_size, &runs, None);
        let placeholder = if self.content.is_empty() {
            self.placeholder.as_ref().map(|text| {
                let mut placeholder_color = color;
                placeholder_color.a *= 0.5;
                let placeholder_run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: placeholder_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .shape_line(text.clone(), font_size, &[placeholder_run], None)
            })
        } else {
            None
        };
        Rc::new(TextLayout {
            line,
            placeholder,
            placeholder_text: self.placeholder.clone(),
            font,
            font_size,
            color,
            marked,
        })
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    layout: Rc<TextLayout>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
    scroll_x: Pixels,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let layout = input.layout(window);
        let line = &layout.line;
        let cursor = input.cursor_offset();
        let cursor_pos = line.x_for_index(cursor);
        let right_edge = line.width - bounds.size.width + px(1.);
        let scroll_x = if input.align_right && right_edge < px(0.) {
            right_edge
        } else {
            input
                .scroll_x
                .max(cursor_pos - bounds.size.width + px(1.))
                .min(cursor_pos)
                .clamp(px(0.), right_edge.max(px(0.)))
        };
        let origin_x = bounds.left() - scroll_x;
        let (selection, cursor) = if !input.focus_handle.is_focused(window) {
            (None, None)
        } else if input.selected_range.is_empty() {
            let caret_color = input
                .theme
                .color_resource("TextBox.Static.Caret")
                .unwrap_or_else(|| input.theme.palette().foreground);
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(origin_x + cursor_pos, bounds.top()),
                        size(px(1.), bounds.bottom() - bounds.top()),
                    ),
                    caret_color,
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            origin_x + line.x_for_index(input.selected_range.start),
                            bounds.top(),
                        ),
                        point(
                            origin_x + line.x_for_index(input.selected_range.end),
                            bounds.bottom(),
                        ),
                    ),
                    input.theme.palette().selected,
                )),
                None,
            )
        };
        PrepaintState {
            layout,
            cursor,
            selection,
            scroll_x,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.input.read(cx);
        let focused = input.focus_handle.is_focused(window);
        let geometry_changed = input.last_bounds != Some(bounds)
            || input.scroll_x != prepaint.scroll_x
            || input
                .last_layout
                .as_ref()
                .is_none_or(|last| !Rc::ptr_eq(last, &prepaint.layout));
        if focused {
            window.handle_input(
                &input.focus_handle,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
            if let Some(selection) = prepaint.selection.take() {
                window.paint_quad(selection);
            }
        }
        let origin = point(bounds.left() - prepaint.scroll_x, bounds.top());
        if let Some(placeholder) = &prepaint.layout.placeholder {
            let _ = placeholder.paint(origin, window.line_height(), window, cx);
        } else {
            let _ = prepaint
                .layout
                .line
                .paint(origin, window.line_height(), window, cx);
        }

        if focused && let Some(cursor) = prepaint.cursor.take() {
            window.paint_quad(cursor);
        }

        if geometry_changed {
            self.input.update(cx, |input, _cx| {
                input.last_layout = Some(prepaint.layout.clone());
                input.last_bounds = Some(bounds);
                input.scroll_x = prepaint.scroll_x;
            });
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.theme.palette();
        let border = self
            .theme
            .color_resource("TextBox.Static.Border")
            .unwrap_or(palette.border);
        let hover = self
            .theme
            .color_resource("TextBox.MouseOver.Border")
            .unwrap_or(border);
        let focus = self
            .theme
            .color_resource("TextBox.Focus.Border")
            .unwrap_or(border);
        div()
            .id("text-input")
            .flex()
            .flex_1()
            .min_w(px(0.))
            .h(px(self.height))
            .items_center()
            .px(px(6.))
            .key_context(if self.context_menu.is_some() { "AeroTextMenu" } else { "AeroTextInput" })
            .track_focus(&self.focus_handle)
            .relative()
            .cursor(CursorStyle::IBeam)
            .bg(palette.input)
            .text_color(palette.foreground)
            .border_1()
            .border_color(border)
            .hover(move |style| style.border_color(hover))
            .focus(move |style| style.border_color(focus))
            .overflow_hidden()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::open_context_menu))
            .on_key_down(cx.listener(Self::on_context_menu_key))
            .line_height(px(18. * self.height / 26.))
            .text_size(px(13. * self.height / 26.))
            .child(TextElement { input: cx.entity() })
            .when_some(self.context_menu, |this, position| {
                let enabled = self.context_menu_enabled();
                let theme = self.theme;
                let selected = self.context_menu_selected;
                let menu = menu_popup(theme).w(px(196.))
                    .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.context_menu = None;
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .children(TEXT_MENU.into_iter().enumerate().map(
                    |(index, (action, label, shortcut))| {
                        let is_enabled = enabled[index];
                        menu_command(
                            ("text-menu", index),
                            label,
                            false,
                            shortcut,
                            is_enabled,
                            theme,
                        )
                        .when(index == selected, |item| {
                            item.bg(theme.palette().hover)
                        })
                        .when(is_enabled, |item| {
                            item.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                    this.run_menu_action(action, window, cx);
                                    window.prevent_default();
                                    cx.stop_propagation();
                                }),
                            )
                        })
                    },
                ));
                this.child(
                    gpui::deferred(
                        gpui::anchored()
                            .position(position)
                            .snap_to_window()
                            .child(menu),
                    ),
                )
            })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_keep_japanese_and_surrogate_pairs_on_utf8_boundaries() {
        let text = "あ🎬字";
        assert_eq!(utf8_offset(text, 0), 0);
        assert_eq!(utf8_offset(text, 1), "あ".len());
        assert_eq!(utf8_offset(text, 2), "あ".len());
        assert_eq!(utf8_offset(text, 3), "あ🎬".len());
        assert_eq!(utf8_offset(text, 4), text.len());
        assert_eq!(utf8_offset(text, 10), text.len());
    }

    #[test]
    fn pasted_multiline_text_remains_a_single_line() {
        let text = single_line("名前\r\n次の行\n最後\u{2028}終");
        assert_eq!(text.as_ref(), "名前 次の行 最後 終");
    }
}

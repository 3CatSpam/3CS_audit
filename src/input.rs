// Single-line text field, adapted from the `input` example in GPUI 0.3
// (Zed Industries, Apache-2.0): app-set accent colour, an Enter `Submitted` event,
// and a public constructor and text accessors.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Style, Task, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div,
    fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::*;

actions!(
    text_input,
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
        SelectToHome,
        SelectToEnd,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToHome,
        DeleteToEnd,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Submit,
        AcceptCompletion,
        DismissCompletion,
        SuggestionUp,
        SuggestionDown,
    ]
);

pub struct TextInput {
    /// Cursor and selection colour; the owner sets it from the theme before each render.
    pub accent: Hsla,
    focus_handle: FocusHandle,
    content: SharedString,
    pub placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    /// Caret blink: shown/hidden every `BLINK`, shown again on every move or edit.
    cursor_visible: bool,
    blink_task: Task<()>,
    /// Focus and caret state seen at the last paint, to restart the blink when they change.
    painted_state: Option<(SharedString, Range<usize>)>,
    /// Addresses offered as inline completions while typing, best first. Each one also
    /// matches without its `scheme://` and `www.`, so `inst` completes `https://www.instagram.com`.
    pub completions: Vec<SharedString>,
    /// Addresses found online for what was typed, tried after `completions`.
    online: Vec<SharedString>,
    /// The selected text after the caret is a completion the user hasn't accepted yet.
    completing: bool,
    /// What the user typed, before any completion: what the suggestions list matches.
    typed: SharedString,
    /// The suggestions list is open (it shows while there are matches and the field has focus).
    menu_open: bool,
    /// The suggestion picked with ↑/↓ (it is also what the field shows), if any.
    menu_index: Option<usize>,
}

/// Most entries in the suggestions list.
const MENU_LEN: usize = 6;

const BLINK: Duration = Duration::from_millis(530);

/// Emitted when Enter is pressed in the field.
pub struct Submitted;

impl EventEmitter<Submitted> for TextInput {}

/// Emitted on each keystroke that adds text: what was typed (without the completion), so
/// the owner can look further (online) and answer with `offer_completions`.
pub struct NeedsCompletion(pub String);

impl EventEmitter<NeedsCompletion> for TextInput {}

/// Key bindings for every text field; call once at startup.
pub fn bind_keys(cx: &mut App) {
    let ctx = Some("TextInput");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new(crate::platform_key("secondary-a"), SelectAll, ctx),
        KeyBinding::new(crate::platform_key("secondary-v"), Paste, ctx),
        KeyBinding::new(crate::platform_key("secondary-c"), Copy, ctx),
        KeyBinding::new(crate::platform_key("secondary-x"), Cut, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new(crate::platform_key("secondary-left"), Home, ctx),
        KeyBinding::new(crate::platform_key("secondary-right"), End, ctx),
        KeyBinding::new("shift-home", SelectToHome, ctx),
        KeyBinding::new("shift-end", SelectToEnd, ctx),
        KeyBinding::new(crate::platform_key("secondary-shift-left"), SelectToHome, ctx),
        KeyBinding::new(crate::platform_key("secondary-shift-right"), SelectToEnd, ctx),
        KeyBinding::new("up", SuggestionUp, ctx),
        KeyBinding::new("down", SuggestionDown, ctx),
        KeyBinding::new("shift-up", SelectToHome, ctx),
        KeyBinding::new("shift-down", SelectToEnd, ctx),
        KeyBinding::new("enter", Submit, ctx),
        KeyBinding::new("tab", AcceptCompletion, ctx),
        KeyBinding::new("escape", DismissCompletion, ctx),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, ctx),
        // Word-wise editing: Ctrl+Backspace works everywhere, as in browsers.
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, ctx),
        KeyBinding::new("ctrl-delete", DeleteWordRight, ctx),
    ]);
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("alt-left", WordLeft, ctx),
            KeyBinding::new("alt-right", WordRight, ctx),
            KeyBinding::new("alt-shift-left", SelectWordLeft, ctx),
            KeyBinding::new("alt-shift-right", SelectWordRight, ctx),
            KeyBinding::new("alt-backspace", DeleteWordLeft, ctx),
            KeyBinding::new("alt-delete", DeleteWordRight, ctx),
            KeyBinding::new("cmd-backspace", DeleteToHome, ctx),
            KeyBinding::new("cmd-delete", DeleteToEnd, ctx),
            // The system-wide Emacs keys of every macOS text field.
            KeyBinding::new("ctrl-a", Home, ctx),
            KeyBinding::new("ctrl-e", End, ctx),
            KeyBinding::new("ctrl-k", DeleteToEnd, ctx),
            KeyBinding::new("ctrl-h", Backspace, ctx),
            KeyBinding::new("ctrl-d", Delete, ctx),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-left", WordLeft, ctx),
            KeyBinding::new("ctrl-right", WordRight, ctx),
            KeyBinding::new("ctrl-shift-left", SelectWordLeft, ctx),
            KeyBinding::new("ctrl-shift-right", SelectWordRight, ctx),
        ]);
    }
}

/// Word characters for word-wise moves and double-click: letters, digits and `_`, so in
/// `https://www.example.com/path` the words are `https`, `www`, `example`, `com` and `path`.
fn char_class(c: char) -> u8 {
    if c.is_alphanumeric() || c == '_' {
        2
    } else if c.is_whitespace() {
        0
    } else {
        1
    }
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, accent: Hsla, cx: &mut Context<Self>) -> Self {
        Self {
            accent,
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            cursor_visible: true,
            blink_task: Task::ready(()),
            painted_state: None,
            completions: Vec::new(),
            online: Vec::new(),
            completing: false,
            typed: "".into(),
            menu_open: false,
            menu_index: None,
        }
    }

    /// After typing at the end of the field, selects the rest of the first matching
    /// completion after the caret, as browsers' address bars do.
    fn autocomplete(&mut self) {
        let end = self.content.len();
        if self.marked_range.is_some() || self.selected_range != (end..end) {
            return;
        }
        let Some(rest) = completion_suffix(&self.content, self.completions.iter().chain(&self.online)) else {
            return;
        };
        let rest = rest.to_string();
        self.content = (self.content.to_string() + &rest).into();
        self.selected_range = end..self.content.len();
        self.selection_reversed = false;
        self.completing = true;
    }

    /// More completions for `typed` (from `NeedsCompletion`). Completes now if the field
    /// still holds just that text with the caret at its end.
    pub fn offer_completions(&mut self, typed: &str, found: Vec<String>, cx: &mut Context<Self>) {
        for f in found {
            if !self.online.iter().any(|o| o.eq_ignore_ascii_case(&f)) {
                self.online.push(f.into());
            }
        }
        if self.online.len() > 500 {
            self.online.drain(..self.online.len() - 500);
        }
        if !self.completing && self.content.as_ref() == typed && self.typed.as_ref() == typed {
            self.autocomplete();
            if self.completing {
                self.menu_index = Some(0);
            }
        }
        cx.notify();
    }

    /// Tab: takes the completion and puts the caret after it.
    fn accept_completion(&mut self, _: &AcceptCompletion, window: &mut Window, cx: &mut Context<Self>) {
        if self.completing {
            self.move_to(self.content.len(), window, cx);
        } else {
            cx.propagate();
        }
    }

    /// Escape: drops the completion, keeps what was typed and closes the suggestions.
    fn dismiss_completion(&mut self, _: &DismissCompletion, window: &mut Window, cx: &mut Context<Self>) {
        if !self.completing && !self.menu_open {
            cx.propagate();
            return;
        }
        if self.completing {
            self.replace_text(None, "", window, cx);
        }
        self.close_menu(cx);
    }

    /// The suggestions to list under the field (empty when the list is closed).
    pub fn suggestions(&self) -> Vec<SharedString> {
        if !self.menu_open {
            return Vec::new();
        }
        let mut out: Vec<SharedString> = Vec::new();
        for c in self.completions.iter().chain(&self.online) {
            if let Some(rest) = completion_for(&self.typed, c) {
                let item: SharedString = format!("{}{rest}", self.typed).into();
                if !out.iter().any(|o| o.eq_ignore_ascii_case(&item)) {
                    out.push(item);
                    if out.len() == MENU_LEN {
                        break;
                    }
                }
            }
        }
        out
    }

    /// The suggestion highlighted with ↑/↓ or taken as the inline completion.
    pub fn menu_index(&self) -> Option<usize> {
        self.menu_index
    }

    /// The field's text area on screen at the last paint.
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.last_bounds
    }

    /// Puts suggestion `index` in the field (a click in the list); the owner then runs it.
    pub fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(item) = self.suggestions().get(index).cloned() {
            self.set_text(item, cx);
        }
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.menu_index = None;
        cx.notify();
    }

    fn suggestion_up(&mut self, _: &SuggestionUp, window: &mut Window, cx: &mut Context<Self>) {
        self.step_menu(false, window, cx);
    }

    fn suggestion_down(&mut self, _: &SuggestionDown, window: &mut Window, cx: &mut Context<Self>) {
        self.step_menu(true, window, cx);
    }

    /// ↑/↓: walks the suggestions (and back to what was typed), showing each in the field.
    /// With no list open they go to the start and end, as in any single-line field.
    fn step_menu(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.suggestions();
        if items.is_empty() {
            let to = if down { self.content.len() } else { 0 };
            self.move_to(to, window, cx);
            return;
        }
        let last = items.len() - 1;
        self.menu_index = match (self.menu_index, down) {
            (None, true) => Some(0),
            (None, false) => Some(last),
            (Some(i), true) if i < last => Some(i + 1),
            (Some(i), false) if i > 0 => Some(i - 1),
            _ => None,
        };
        let typed_len = self.typed.len();
        self.content = match self.menu_index {
            Some(i) => items[i].clone(),
            None => self.typed.clone(),
        };
        let end = self.content.len();
        self.selected_range = if end > typed_len { typed_len..end } else { end..end };
        self.selection_reversed = false;
        self.completing = end > typed_len;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    /// Shows the caret and restarts the blink timer from now.
    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        self.blink_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let alive = this.update(cx, |input, cx| {
                    input.cursor_visible = !input.cursor_visible;
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
    }

    pub fn text(&self) -> String {
        self.content.to_string()
    }

    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.content = text.into();
        self.selected_range = self.content.len()..self.content.len();
        self.marked_range = None;
        self.completing = false;
        self.menu_open = false;
        self.menu_index = None;
        cx.notify();
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        cx.emit(Submitted);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn select_to_home(&mut self, _: &SelectToHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, window, cx);
    }

    fn select_to_end(&mut self, _: &SelectToEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), window, cx);
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        let from = if self.selected_range.is_empty() { self.cursor_offset() } else { self.selected_range.start };
        self.move_to(previous_word_start(&self.content, from), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        let from = if self.selected_range.is_empty() { self.cursor_offset() } else { self.selected_range.end };
        self.move_to(next_word_end(&self.content, from), window, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(previous_word_start(&self.content, self.cursor_offset()), window, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(next_word_end(&self.content, self.cursor_offset()), window, cx);
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        let to = previous_word_start(&self.content, self.cursor_offset());
        self.delete_to(to, window, cx);
    }

    fn delete_word_right(&mut self, _: &DeleteWordRight, window: &mut Window, cx: &mut Context<Self>) {
        let to = next_word_end(&self.content, self.cursor_offset());
        self.delete_to(to, window, cx);
    }

    fn delete_to_home(&mut self, _: &DeleteToHome, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(0, window, cx);
    }

    fn delete_to_end(&mut self, _: &DeleteToEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(self.content.len(), window, cx);
    }

    /// Deletes the selection if there is one, otherwise from the cursor to `offset`.
    fn delete_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            if offset == self.cursor_offset() {
                window.play_system_bell();
                return;
            }
            self.select_to(offset, window, cx);
        }
        self.replace_text(None, "", window, cx)
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                window.play_system_bell();
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.request_virtual_keyboard();

        let index = self.index_for_mouse_position(event.position);
        if event.click_count >= 3 {
            // Triple-click: the whole field (it's a single line).
            self.is_selecting = false;
            self.move_to(0, window, cx);
            self.select_to(self.content.len(), window, cx);
        } else if event.click_count == 2 {
            self.is_selecting = false;
            let word = word_range_at(&self.content, index);
            self.move_to(word.start, window, cx);
            self.select_to(word.end, window, cx);
        } else if event.modifiers.shift {
            self.select_to(index, window, cx);
        } else {
            self.move_to(index, window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text(None, &text.replace("\n", " "), window, cx);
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
            self.replace_text(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.completing = false;
        self.menu_open = false;
        self.menu_index = None;
        window.notify_text_selection_changed(&self.focus_handle);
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

        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        line.closest_index_for_x(position.x - bounds.left())
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.completing = false;
        self.menu_open = false;
        self.menu_index = None;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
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

    /// Replaces `range_utf16` (or the marked text, or the selection) with `new_text`.
    fn replace_text(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        self.completing = false;
        self.typed = self.content.clone();
        self.menu_open = !self.content.trim().is_empty();
        self.menu_index = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    #[allow(dead_code)]
    fn reset(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.content = "".into();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.last_layout = None;
        self.last_bounds = None;
        self.is_selecting = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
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

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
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

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    /// Typing (and committed IME text): the edit, then an inline completion.
    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text(range_utf16, new_text, window, cx);
        if !new_text.is_empty() {
            self.autocomplete();
            if !self.typed.trim().is_empty() {
                cx.emit(NeedsCompletion(self.typed.to_string()));
            }
        }
        if self.completing {
            self.menu_index = Some(0);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;

        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.content {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + last_layout.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() + last_layout.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;

        if last_layout.text != self.content {
            return None;
        }
        let utf8_index = last_layout.closest_index_for_x(line_point.x);
        Some(self.offset_to_utf16(utf8_index))
    }
}

/// What to add after `typed` to reach the first of `candidates` it starts (ignoring ASCII
/// case), tried as written, without `scheme://` and without `www.` too. Trailing slashes
/// are left off. None for blank text or text with spaces, which is never an address.
fn completion_suffix<'a>(typed: &str, candidates: impl IntoIterator<Item = &'a SharedString>) -> Option<&'a str> {
    if typed.trim().is_empty() || typed.contains(char::is_whitespace) {
        return None;
    }
    candidates.into_iter().find_map(|c| completion_for(typed, c))
}

/// What to add after `typed` to reach `candidate`, as `completion_suffix` matches it.
fn completion_for<'a>(typed: &str, candidate: &'a str) -> Option<&'a str> {
    if typed.trim().is_empty() || typed.contains(char::is_whitespace) {
        return None;
    }
    let c = candidate.trim_end_matches('/');
    let bare = c.split_once("://").map_or(c, |(_, rest)| rest);
    [c, bare, bare.strip_prefix("www.").unwrap_or(bare)].into_iter().find_map(|form| {
        let head = form.get(..typed.len())?;
        (form.len() > typed.len() && head.eq_ignore_ascii_case(typed)).then(|| &form[typed.len()..])
    })
}

/// Start of the word before `offset`, skipping the spaces and punctuation in between.
fn previous_word_start(text: &str, offset: usize) -> usize {
    let before: Vec<(usize, char)> = text[..offset].char_indices().collect();
    let mut i = before.len();
    while i > 0 && char_class(before[i - 1].1) != 2 {
        i -= 1;
    }
    while i > 0 && char_class(before[i - 1].1) == 2 {
        i -= 1;
    }
    before.get(i).map_or(offset, |&(at, _)| at)
}

/// End of the word after `offset`, skipping the spaces and punctuation in between.
fn next_word_end(text: &str, offset: usize) -> usize {
    let mut chars = text[offset..].char_indices().peekable();
    while chars.next_if(|&(_, c)| char_class(c) != 2).is_some() {}
    while chars.next_if(|&(_, c)| char_class(c) == 2).is_some() {}
    chars.peek().map_or(text.len(), |&(at, _)| offset + at)
}

/// The run of same-class characters (a word, punctuation or spaces) at `offset`.
fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    if chars.is_empty() {
        return 0..0;
    }
    // At the end of the text or of a word, take the character before the click.
    let mut i = chars.iter().position(|&(at, _)| at >= offset).unwrap_or(chars.len());
    if i == chars.len() || (i > 0 && char_class(chars[i].1) != 2 && char_class(chars[i - 1].1) == 2) {
        i -= 1;
    }
    let class = char_class(chars[i].1);
    let mut start = i;
    while start > 0 && char_class(chars[start - 1].1) == class {
        start -= 1;
    }
    let mut end = i + 1;
    while end < chars.len() && char_class(chars[end].1) == class {
        end += 1;
    }
    chars[start].0..chars.get(end).map_or(text.len(), |&(at, _)| at)
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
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
        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let accent = input.accent;
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), style.color.opacity(0.4))
        } else {
            (content, style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = input.marked_range.as_ref() {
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
                    len: display_text.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let cursor_pos = line.x_for_index(cursor);
        let (selection, cursor) = if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_pos, bounds.top()),
                        size(px(2.), bounds.bottom() - bounds.top()),
                    ),
                    accent,
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected_range.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected_range.end),
                            bounds.bottom(),
                        ),
                    ),
                    accent.opacity(0.28),
                )),
                None,
            )
        };
        PrepaintState {
            line: Some(line),
            cursor,
            selection,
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
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection)
        }
        let line = prepaint.line.take().unwrap();
        line.paint(
            bounds.origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        )
        .unwrap();

        let focused = focus_handle.is_focused(window);
        let cursor_visible = self.input.update(cx, |input, cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            if focused {
                let state = (input.content.clone(), input.selected_range.clone());
                if input.painted_state.as_ref() != Some(&state) {
                    input.painted_state = Some(state);
                    input.restart_blink(cx);
                }
            } else if input.painted_state.take().is_some() {
                input.blink_task = Task::ready(());
            }
            input.cursor_visible
        });

        if focused
            && cursor_visible
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_to_home))
            .on_action(cx.listener(Self::select_to_end))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::delete_to_home))
            .on_action(cx.listener(Self::delete_to_end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::accept_completion))
            .on_action(cx.listener(Self::dismiss_completion))
            .on_action(cx.listener(Self::suggestion_up))
            .on_action(cx.listener(Self::suggestion_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .line_height(px(22.))
            .text_size(px(15.))
            .child(
                div()
                    .h(px(22.))
                    .w_full()
                    .overflow_hidden()
                    .child(TextElement { input: cx.entity() }),
            )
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
    fn completes_addresses() {
        let c: Vec<SharedString> = ["https://www.example.com/blog/", "instagram.com", "imdb.com"]
            .into_iter()
            .map(SharedString::from)
            .collect();
        assert_eq!(completion_suffix("inst", &c), Some("agram.com"));
        assert_eq!(completion_suffix("INST", &c), Some("agram.com"));
        assert_eq!(completion_suffix("i", &c), Some("nstagram.com"));
        assert_eq!(completion_suffix("im", &c), Some("db.com"));
        assert_eq!(completion_suffix("exa", &c), Some("mple.com/blog"));
        assert_eq!(completion_suffix("www.ex", &c), Some("ample.com/blog"));
        assert_eq!(completion_suffix("https://www.e", &c), Some("xample.com/blog"));
        assert_eq!(completion_suffix("instagram.com", &c), None);
        assert_eq!(completion_suffix("zzz", &c), None);
        assert_eq!(completion_suffix("in st", &c), None);
        assert_eq!(completion_suffix("", &c), None);
        assert_eq!(completion_suffix("é", &c), None);
    }

    #[test]
    fn words_in_urls() {
        let url = "https://www.example.com/path";
        assert_eq!(previous_word_start(url, url.len()), 24);
        assert_eq!(previous_word_start(url, 24), 20);
        assert_eq!(previous_word_start(url, 3), 0);
        assert_eq!(next_word_end(url, 0), 5);
        assert_eq!(next_word_end(url, 5), 11);
        assert_eq!(next_word_end(url, url.len()), url.len());
        assert_eq!(&url[word_range_at(url, 14)], "example");
        assert_eq!(&url[word_range_at(url, 19)], "example"); // just after the word
        assert_eq!(&url[word_range_at(url, url.len())], "path");
        assert_eq!(&url[word_range_at(url, 6)], "://");
        assert_eq!(word_range_at("", 0), 0..0);
    }
}

//! A selection after undo and redo lies within the text it selects in.

use gpui::{AppContext, Context, IntoElement, Render, TestAppContext, Window, div};
use gpui_ce_elements::editable_text::{
    EditableTextState, StringStorage,
    actions::{Copy, Cut, EditableTextActionHandler, Redo, Undo},
};

struct View;

impl Render for View {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Clearing a field with its text selected, then undoing and redoing that,
/// left the selection over text that was no longer there, and copying it
/// panicked ("byte index 7 is out of bounds for string of length 0").
#[gpui::test]
fn redoing_a_clear_leaves_nothing_selected_to_copy(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| View);
    window
        .update(cx, |_, window, cx| {
            let field = cx.new(|cx| EditableTextState::new(StringStorage::from("Season 7"), cx));
            field.update(cx, |field, cx| {
                field.select_document(cx);
                field.emplace("", cx);

                field.undo(&Undo, window, cx);
                assert_eq!(field.as_str(), "Season 7");
                assert_eq!(field.selected_byte_range(), 0..8);

                field.redo(&Redo, window, cx);
                assert_eq!(field.as_str(), "");
                assert_eq!(field.selected_byte_range(), 0..0);
                field.copy(&Copy, window, cx);
                field.cut(&Cut, window, cx);

                // And back again, with the selection the text had
                field.undo(&Undo, window, cx);
                assert_eq!(field.as_str(), "Season 7");
                assert_eq!(field.selected_byte_range(), 0..8);
            });
        })
        .unwrap();
}

/// A redone insertion leaves the caret after what it inserted, where typing
/// it had, not where the caret was before.
#[gpui::test]
fn redoing_an_insertion_puts_the_caret_after_it(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| View);
    window
        .update(cx, |_, window, cx| {
            let field = cx.new(|cx| EditableTextState::new(StringStorage::from(""), cx));
            field.update(cx, |field, cx| {
                field.emplace("Season 7", cx);
                field.undo(&Undo, window, cx);
                assert_eq!(field.as_str(), "");
                field.redo(&Redo, window, cx);
                assert_eq!(field.as_str(), "Season 7");
                assert_eq!(field.selected_byte_range(), 8..8);
            });
        })
        .unwrap();
}

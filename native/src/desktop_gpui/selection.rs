use std::ops::Range;

/// The anchor stays fixed while dragging or extending with Shift. Both offsets
/// are UTF-8 byte indices into the field value, as in GPUI's text layout.
#[derive(Clone, Copy, Default)]
pub(super) struct Selection {
    anchor: usize,
    head: usize,
}

impl Selection {
    pub fn range(self, text: &str) -> Range<usize> {
        // A runtime update can replace a field while it still has focus.
        let a = text.floor_char_boundary(self.anchor);
        let b = text.floor_char_boundary(self.head);
        a.min(b)..a.max(b)
    }

    pub fn move_to(&mut self, offset: usize, extend: bool) {
        if !extend {
            self.anchor = offset;
        }
        self.head = offset;
    }

    pub fn select_all(&mut self, text: &str) {
        self.anchor = 0;
        self.head = text.len();
    }

    pub fn navigate(&mut self, text: &str, key: &str, extend: bool) {
        let range = self.range(text);
        let head = text.floor_char_boundary(self.head);
        let next = match key {
            "home" => 0,
            "end" => text.len(),
            "left" if !extend && !range.is_empty() => range.start,
            "right" if !extend && !range.is_empty() => range.end,
            "left" => text.floor_char_boundary(head.saturating_sub(1)),
            "right" => text.ceil_char_boundary(head + 1),
            _ => return,
        };
        self.move_to(next, extend);
    }

    pub fn replace(&mut self, text: &mut String, value: &str) {
        let range = self.range(text);
        let end = range.start + value.len();
        text.replace_range(range, value);
        self.move_to(end, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backwards_drag_and_shift_select_whole_characters() {
        let mut text = String::from("aé🐈b");
        let mut selection = Selection::default();
        selection.move_to(7, false);
        selection.move_to(3, true);
        assert_eq!(&text[selection.range(&text)], "🐈");
        selection.navigate(&text, "left", true);
        assert_eq!(&text[selection.range(&text)], "é🐈");
        selection.replace(&mut text, "ø");
        assert_eq!(text, "aøb");
        assert_eq!(selection.range(&text), 3..3);
        selection.navigate(&text, "right", true);
        selection.replace(&mut text, "");
        assert_eq!(text, "aø");
    }

    #[test]
    fn selection_is_safe_when_field_is_replaced() {
        let mut selection = Selection::default();
        selection.select_all("previous");
        assert_eq!(selection.range("ø"), 0..2);
        selection.move_to(1, false);
        assert_eq!(selection.range("ø"), 0..0);
    }

    #[test]
    fn arrow_collapses_selection_and_typing_replaces_only_the_selected_range() {
        let mut text = String::from("sip:alice@example.test");
        let mut selection = Selection::default();
        selection.move_to(4, false);
        selection.move_to(9, true);
        selection.navigate(&text, "left", false);
        assert_eq!(selection.range(&text), 4..4);
        selection.move_to(9, true);
        selection.replace(&mut text, "bob");
        assert_eq!(text, "sip:bob@example.test");
        selection.navigate(&text, "end", false);
        selection.navigate(&text, "right", true);
        assert!(selection.range(&text).is_empty());
        selection.navigate(&text, "home", true);
        assert_eq!(selection.range(&text), 0..text.len());
    }
}

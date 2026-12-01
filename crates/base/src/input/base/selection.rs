use crate::input::InputModeKind;
use std::ops::Range;

use gpui::{Context, Window};
use ropey::Rope;
use sum_tree::Bias;

use super::{InputBaseState, RopeExt as _};
use crate::text_boundary::word_range_from_chars;

impl<M: InputModeKind> InputBaseState<M> {
    /// Select the word at the given offset on double-click.
    ///
    /// The offset is the UTF-8 offset.
    pub(super) fn select_word(&mut self, offset: usize, _: &mut Window, cx: &mut Context<Self>) {
        // A masked value renders as one unbroken run of mask characters, so it
        // has no word boundaries to select by. Take all of it instead, rather
        // than let the selection highlight reveal where the words are.
        let range = if self.masked {
            0..self.text.len()
        } else {
            let Some(range) = TextSelector::word_range(&self.text, offset) else {
                return;
            };
            range
        };

        self.undo_manager.break_transaction_coalescing();
        self.selected_range = (range.start..range.end).into();
        self.selected_word_range = Some(self.selected_range);
        cx.notify()
    }

    /// Where a double-click at `offset` selects a word. A double-click past
    /// the end of a visual line selects the last word of that line, as in
    /// the text fields of macOS and Windows: the press lands on the space
    /// that a soft wrap leaves at the line's end, on its line break or at
    /// the end of the text, and those select nothing useful. A double-click
    /// on the space between two words still selects that space, as there.
    pub(super) fn double_click_word_offset(&self, offset: usize) -> usize {
        if self.masked {
            return offset;
        }
        let offset = self.text.clip_offset(offset, Bias::Left);
        let lines = self.display_map.wrap_line_ranges();
        let line = lines
            .iter()
            .find(|line| line.start <= offset && offset < line.end)
            .or_else(|| lines.iter().find(|line| line.end == offset));
        match line {
            Some(line) => TextSelector::last_word_offset_past_line_end(
                &self.text,
                line.start..line.end,
                offset,
            ),
            None => offset,
        }
    }

    /// Select the line at the given offset on triple-click.
    ///
    /// The offset is the UTF-8 offset.
    pub(super) fn select_line(&mut self, offset: usize, _: &mut Window, cx: &mut Context<Self>) {
        let range = TextSelector::line_range(&self.text, offset);
        self.undo_manager.break_transaction_coalescing();
        self.selected_range = (range.start..range.end).into();
        self.selected_word_range = None;
        cx.notify()
    }
}

struct TextSelector;
impl TextSelector {
    /// Select a line in the given text at the specified offset.
    ///
    /// The offset is the UTF-8 offset.
    ///
    /// Returns the start and end offsets of the selected line.
    pub(crate) fn line_range(text: &Rope, offset: usize) -> Range<usize> {
        let offset = text.clip_offset(offset, Bias::Left);
        let row = text.offset_to_point(offset).row;
        let start = text.line_start_offset(row);
        let end = text.line_end_offset(row);

        start..end
    }

    /// The offset of the last character that is not white space in
    /// `line` before `offset`, when only white space follows `offset` in
    /// `line` (a press past the line's end); else `offset`.
    pub(crate) fn last_word_offset_past_line_end(
        text: &Rope,
        line: Range<usize>,
        offset: usize,
    ) -> usize {
        let end = line.end.min(text.len());
        if offset > end || offset < line.start {
            return offset;
        }
        let mut position = offset;
        for c in text.chars_at(offset) {
            if position >= end {
                break;
            }
            if !c.is_whitespace() {
                return offset;
            }
            position += c.len_utf8();
        }
        let mut position = offset;
        for c in text.chars_at(offset).reversed() {
            if position <= line.start {
                break;
            }
            if !c.is_whitespace() {
                return position - c.len_utf8();
            }
            position -= c.len_utf8();
        }
        offset
    }

    /// Select a word in the given text at the specified offset.
    ///
    /// The offset is the UTF-8 offset.
    ///
    /// Returns the start and end offsets of the selected word.
    pub(crate) fn word_range(text: &Rope, offset: usize) -> Option<Range<usize>> {
        let offset = text.clip_offset(offset, Bias::Left);
        let Some(char) = text.char_at(offset) else {
            return None;
        };

        let end = offset + char.len_utf8();
        let prev_chars = text.chars_at(offset).reversed().take(128);
        let next_chars = text.chars_at(end).take(128);
        Some(word_range_from_chars(offset, char, prev_chars, next_chars))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ropey::Rope;

    #[test]
    fn a_press_past_a_line_end_selects_the_last_word_of_the_line() {
        // Visual lines "The " and "contractor will" (a soft wrap after the
        // space), then a line break and "pour".
        let rope = Rope::from("The contractor will\npour");
        let first = 0..4;
        let second = 4..19;
        // On the space the soft wrap leaves: "The".
        assert_eq!(
            TextSelector::last_word_offset_past_line_end(&rope, first.clone(), 3),
            2
        );
        // At the line break: "will".
        assert_eq!(
            TextSelector::last_word_offset_past_line_end(&rope, second.clone(), 19),
            18
        );
        // At the end of the text: "pour".
        assert_eq!(
            TextSelector::last_word_offset_past_line_end(&rope, 20..24, 24),
            23
        );
        // On the space between two words, which stays the space.
        assert_eq!(
            TextSelector::last_word_offset_past_line_end(&rope, second, 14),
            14
        );
        // In a word.
        assert_eq!(
            TextSelector::last_word_offset_past_line_end(&rope, first, 1),
            1
        );
        let range = |offset| {
            TextSelector::word_range(
                &rope,
                TextSelector::last_word_offset_past_line_end(&rope, 0..4, offset),
            )
        };
        assert_eq!(range(3), Some(0..3));
    }

    #[test]
    fn test_word_range() {
        use indoc::indoc;

        let rope = Rope::from(indoc! {
            r#"
            test text:
            abcde 中文🎉 test
            hello[()]
            test_connector ____
            Rope
            rök
            grande île
            "#
        });

        let tests = vec![
            (0, 0, Some("test")),
            (0, 4, Some(" ")),
            (1, 0, Some("abcde")),
            (1, 4, Some("abcde")),
            (1, 5, Some(" ")),
            (1, 6, Some("中")),
            (1, 9, Some("文")),
            (1, 13, Some("🎉")),
            (1, 20, Some("test")),
            (2, 5, Some("[")),
            (2, 6, Some("(")),
            (2, 7, Some(")")),
            (2, 8, Some("]")),
            (3, 5, Some("test_connector")),
            (3, 14, Some(" ")),
            (3, 16, Some("____")),
            (4, 0, Some("Rope")),
            (5, 0, Some("rök")),
            (6, 8, Some("île")),
        ];

        for (line, column, expected) in tests {
            let line_start_offset = rope.line_start_offset(line);
            let offset = line_start_offset + column;
            let range = TextSelector::word_range(&rope, offset);

            let actual = range.map(|r| rope.slice(r).to_string());
            let expect = expected.map(|s| s.to_string());
            assert_eq!(actual, expect, "line {}, column {}", line, column);
        }
    }

    #[test]
    fn test_line_range() {
        let rope = Rope::from("first line\nsecond line\nthird");
        let tests = vec![
            (0, 0, "first line"),
            (0, 5, "first line"),
            (1, 3, "second line"),
            (2, 1, "third"),
        ];

        for (line, column, expected) in tests {
            let line_start_offset = rope.line_start_offset(line);
            let offset = line_start_offset + column;
            let range = TextSelector::line_range(&rope, offset);

            let actual = rope.slice(range).to_string();
            assert_eq!(actual, expected, "line {}, column {}", line, column);
        }
    }
}

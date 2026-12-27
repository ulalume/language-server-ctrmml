//! The lines of a document and its positions.
//!
//! Inside the crate a column is a UTF-8 byte offset in its line. [`Pos`]
//! and everything built from it counts UTF-16 code units, as LSP does.

use serde::{Deserialize, Serialize};

/// Zero-based document position. `character` is measured in UTF-16 code units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Pos {
    pub line: u32,
    pub character: u32,
}

/// A half-open range of a document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct EditRange {
    pub start: Pos,
    pub end: Pos,
}

impl EditRange {
    pub const fn new(start: Pos, end: Pos) -> Self {
        Self { start, end }
    }

    /// UTF-16 columns `start..end` of `line`.
    #[cfg(test)]
    pub(crate) fn at(line: u32, start: u32, end: u32) -> Self {
        let pos = |character| Pos { line, character };
        Self::new(pos(start), pos(end))
    }

    /// The byte columns `start..end` of `line`, whose number is `index`.
    pub fn in_line(line: &str, index: u32, start: usize, end: usize) -> Self {
        let pos = |column| Pos {
            line: index,
            character: byte_offset_to_utf16_character(line, column),
        };
        Self::new(pos(start), pos(end))
    }
}

/// A replacement of a document range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct CoreTextEdit {
    pub range: EditRange,
    pub new_text: String,
}

/// The lines of a text without their line endings, numbered from 0.
pub struct Doc<'a>(Vec<&'a str>);

impl<'a> Doc<'a> {
    pub fn new(text: &'a str) -> Self {
        let lines = text.split('\n');
        Self(
            lines
                .map(|line| line.strip_suffix('\r').unwrap_or(line))
                .collect(),
        )
    }

    pub fn line_count(&self) -> u32 {
        self.0.len() as u32
    }

    /// Line `index`; empty past the end.
    pub fn line(&self, index: u32) -> &'a str {
        self.0.get(index as usize).copied().unwrap_or("")
    }

    /// The byte column of `pos` in its line.
    pub fn column(&self, pos: Pos) -> usize {
        utf16_character_to_byte_offset(self.line(pos.line), pos.character)
    }

    /// The byte offset in the text of `column` of line `index`, which exists.
    pub(crate) fn offset(&self, index: u32, column: usize) -> usize {
        self.line(index).as_ptr() as usize - self.line(0).as_ptr() as usize + column
    }

    /// The byte columns `start..end` of line `index`.
    pub fn range(&self, index: u32, start: usize, end: usize) -> EditRange {
        EditRange::in_line(self.line(index), index, start, end)
    }
}

/// The byte offset of UTF-16 offset `character` within one line. Offsets
/// past the end clamp to it, offsets inside a character to its start.
pub fn utf16_character_to_byte_offset(line: &str, character: u32) -> usize {
    let mut utf16 = 0;
    for (byte, ch) in line.char_indices() {
        utf16 += ch.len_utf16() as u32;
        if character < utf16 {
            return byte;
        }
    }
    line.len()
}

/// The UTF-16 offset of `byte_offset` within one line, clamped like
/// [`utf16_character_to_byte_offset`].
pub fn byte_offset_to_utf16_character(line: &str, byte_offset: usize) -> u32 {
    let end = line.floor_char_boundary(byte_offset);
    line[..end].encode_utf16().count() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_have_no_endings_and_are_empty_past_the_end() {
        let doc = Doc::new("a\r\nb\n");
        assert_eq!(
            (doc.line_count(), doc.line(0), doc.line(1), doc.line(9)),
            (3, "a", "b", "")
        );
    }

    #[test]
    fn columns_convert_between_bytes_and_utf16_and_clamp() {
        let line = "aあ𝄞z";
        for (character, byte) in [(0, 0), (1, 1), (2, 4), (4, 8), (5, 9), (99, 9)] {
            assert_eq!(utf16_character_to_byte_offset(line, character), byte);
        }
        assert_eq!(utf16_character_to_byte_offset(line, 3), 4, "inside 𝄞");
        for (byte, character) in [(1, 1), (3, 1), (4, 2), (6, 2), (8, 4), (99, 5)] {
            assert_eq!(byte_offset_to_utf16_character(line, byte), character);
        }
    }
}

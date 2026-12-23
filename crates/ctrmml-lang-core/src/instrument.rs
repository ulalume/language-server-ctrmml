//! `@N <type>` instrument definitions: headers, blocks and previews.
//!
//! A header is `@N` at the start of a line followed by the type keyword,
//! either on the same line (`@1 fm`) or on the first non-blank,
//! non-comment line among the next three (`@1` / `fm`). Type keywords are
//! compared case-insensitively, as ctrmml does. The block ends before the
//! next `@`, `#` or track line, or before two blank lines in a row.

use serde::{Deserialize, Serialize};

use crate::doc::Doc;
use crate::text_scan::{ends_name, indent, leading_number};
use crate::track_selector::parse_leading_track_selector;

/// Lines after a bare `@N` that may hold its type keyword.
const KEYWORD_LOOKAHEAD: u32 = 3;

/// Instrument type of an `@N` definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "lowercase")]
pub enum InstrumentType {
    Fm,
    Psg,
    Pcm,
}

impl InstrumentType {
    pub const ALL: [Self; 3] = [Self::Fm, Self::Psg, Self::Pcm];

    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Fm => "fm",
            Self::Psg => "psg",
            Self::Pcm => "pcm",
        }
    }

    pub fn parse(keyword: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|ty| keyword.eq_ignore_ascii_case(ty.keyword()))
    }
}

/// A parsed `@N <type>` header. Columns are byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstrumentHeader<'a> {
    pub number: u32,
    /// Just past the digits of `@N`.
    pub number_end: usize,
    /// The type keyword as written; empty when there is none.
    pub keyword: &'a str,
    /// The line that holds the keyword (the `@N` line when there is none).
    pub keyword_line: u32,
    /// The keyword's column in `keyword_line`.
    pub keyword_start: usize,
}

impl InstrumentHeader<'_> {
    pub fn instrument_type(&self) -> Option<InstrumentType> {
        InstrumentType::parse(self.keyword)
    }

    pub fn is(&self, keyword: &str) -> bool {
        self.keyword.eq_ignore_ascii_case(keyword)
    }

    pub fn keyword_end(&self) -> usize {
        self.keyword_start + self.keyword.len()
    }
}

/// The lines of an instrument definition, both inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct InstrumentBlock {
    /// The line of the `@N` header.
    pub start_line: u32,
    /// The last line that is neither blank nor a comment.
    pub end_line: u32,
    pub instrument_number: u32,
}

/// The text of an instrument definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ExtractedBlock {
    pub instrument_number: u32,
    pub instrument_type: InstrumentType,
    pub mml_text: String,
    pub start_line: u32,
    pub end_line: u32,
}

/// Parses `@N` at the start of `line` (leading whitespace allowed) into the
/// number and the column just past it.
pub fn parse_at_number(line: &str) -> Option<(u32, usize)> {
    let start = indent(line);
    let rest = line[start..].strip_prefix('@')?;
    let (number, digits) = leading_number(rest)?;
    ends_name(&rest[digits..]).then_some((number, start + 1 + digits))
}

/// The comment on an `@N` line, trimmed: the name ym2612_format gives the
/// patch. `None` when it is empty.
pub fn instrument_name(line: &str) -> Option<&str> {
    let (_, comment) = line.split_once(';')?;
    Some(comment.trim()).filter(|name| !name.is_empty())
}

/// The header whose `@N` sits on `line`.
pub fn instrument_header_at<'a>(doc: &Doc<'a>, line: u32) -> Option<InstrumentHeader<'a>> {
    let text = doc.line(line);
    let (number, number_end) = parse_at_number(text)?;
    let header = |keyword_line, (keyword_start, keyword)| InstrumentHeader {
        number,
        number_end,
        keyword,
        keyword_line,
        keyword_start,
    };
    let token = first_token(text, number_end);
    if !token.1.is_empty() {
        return Some(header(line, token));
    }
    let next = (line + 1..doc.line_count())
        .take(KEYWORD_LOOKAHEAD as usize)
        .find(|&next| !is_blank_or_comment(doc.line(next)));
    Some(match next {
        Some(next) => header(next, first_token(doc.line(next), 0)),
        None => header(line, (text.len(), "")),
    })
}

/// The header whose type keyword sits alone on `line`, below a bare `@N`
/// line.
pub fn instrument_header_for_keyword_line<'a>(
    doc: &Doc<'a>,
    line: u32,
) -> Option<InstrumentHeader<'a>> {
    let previous = (line.saturating_sub(KEYWORD_LOOKAHEAD)..line)
        .rev()
        .find(|&previous| !is_blank_or_comment(doc.line(previous)))?;
    instrument_header_at(doc, previous)
        .filter(|header| header.keyword_line == line && !header.keyword.is_empty())
}

/// The block of type `ty` that covers `line`.
pub fn find_block_at(doc: &Doc, line: u32, ty: InstrumentType) -> Option<InstrumentBlock> {
    let start_line = (0..=line.min(doc.line_count()))
        .rev()
        .find(|&index| starts_section(doc.line(index)))?;
    let header = instrument_header_at(doc, start_line)?;
    if header.instrument_type() != Some(ty) {
        return None;
    }

    let mut end_line = start_line;
    let mut after_blank = false;
    for index in start_line + 1..doc.line_count() {
        let text = doc.line(index);
        let blank = text.trim().is_empty();
        if starts_section(text) || (blank && after_blank) {
            break;
        }
        // Comments between two blank lines do not separate them.
        after_blank = blank || (after_blank && is_blank_or_comment(text));
        if !is_blank_or_comment(text) {
            end_line = index;
        }
    }
    (line <= end_line).then_some(InstrumentBlock {
        start_line,
        end_line,
        instrument_number: header.number,
    })
}

/// The block of type `ty` that covers `line`, with its text.
pub fn extract_instrument_block(
    text: &str,
    line: u32,
    ty: InstrumentType,
) -> Option<ExtractedBlock> {
    let doc = Doc::new(text);
    let block = find_block_at(&doc, line, ty)?;
    let lines: Vec<&str> = (block.start_line..=block.end_line)
        .map(|index| doc.line(index))
        .collect();
    Some(ExtractedBlock {
        instrument_number: block.instrument_number,
        instrument_type: ty,
        mml_text: lines.join("\n"),
        start_line: block.start_line,
        end_line: block.end_line,
    })
}

/// A song for the platform of `text` that plays `block` on `channel`.
pub fn build_preview_mml(text: &str, block: &ExtractedBlock, channel: &str) -> String {
    let platform = text
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("#platform"))
        .and_then(|value| value.split_whitespace().next())
        .unwrap_or("megadrive");
    let notes = match block.instrument_type {
        // A note-off stops the sample, so hold the note long enough for it to play out.
        InstrumentType::Pcm => "o4 l1 c^1^1^1",
        _ => "o4 l8 c r d r e r f r g r a r b r >c r",
    };
    format!(
        "#platform {platform}\n\n{}\n\n{channel} @{} {notes}\n",
        block.mml_text, block.instrument_number
    )
}

/// Whether `line` starts a definition, a meta command or a track.
fn starts_section(line: &str) -> bool {
    line.trim_start().starts_with(['@', '#']) || parse_leading_track_selector(line).is_some()
}

fn is_blank_or_comment(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.is_empty() || trimmed.starts_with(';')
}

/// The first tag token at or after `from`, delimited as ctrmml splits tag
/// values: whitespace, `"`, `,` and `;` (which also ends the line).
fn first_token(line: &str, from: usize) -> (usize, &str) {
    let start = from + indent(&line[from..]);
    let token = &line[start..];
    let end = token.find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | ',' | ';'));
    (start, &token[..end.unwrap_or(token.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(text: &str, line: u32) -> Option<(u32, &str, u32, usize)> {
        instrument_header_at(&Doc::new(text), line)
            .map(|h| (h.number, h.keyword, h.keyword_line, h.keyword_start))
    }

    fn block(text: &str, line: u32, ty: InstrumentType) -> Option<(u32, u32)> {
        find_block_at(&Doc::new(text), line, ty).map(|b| (b.start_line, b.end_line))
    }

    #[test]
    fn at_number_needs_a_boundary_after_the_digits() {
        assert_eq!(parse_at_number("@12 fm"), Some((12, 3)));
        assert_eq!(parse_at_number("  @3"), Some((3, 4)));
        assert_eq!(parse_at_number("@3; lead"), Some((3, 2)));
        for line in ["@1fm", "@fm", "A @1 fm", "@99999999999 fm"] {
            assert_eq!(parse_at_number(line), None, "{line}");
        }
    }

    #[test]
    fn headers_hold_the_keyword_or_find_it_within_three_lines() {
        assert_eq!(header("@5 fm 1 1", 0), Some((5, "fm", 0, 3)));
        assert_eq!(header("@5\tPSG,15", 0), Some((5, "PSG", 0, 3)));
        assert_eq!(header("@5 pcm\"a.wav\"", 0), Some((5, "pcm", 0, 3)));
        assert_eq!(header("@5 fmt", 0), Some((5, "fmt", 0, 3)));
        assert_eq!(
            header("@1\n; comment\n\n  fm ; type\n\t1 2", 0),
            Some((1, "fm", 3, 2))
        );
        assert_eq!(header("@1\n\n\n\nfm", 0), Some((1, "", 0, 2)));
    }

    #[test]
    fn keyword_lines_map_back_to_their_header() {
        let doc = Doc::new("@1 ; lead\n; comment\nFM\n\t1 2");
        let found = instrument_header_for_keyword_line(&doc, 2).expect("header");
        assert_eq!(found.number, 1);
        assert_eq!(found.instrument_type(), Some(InstrumentType::Fm));
        assert!(instrument_header_for_keyword_line(&doc, 3).is_none());
    }

    #[test]
    fn blocks_end_at_sections_and_double_blanks() {
        use InstrumentType::{Fm, Psg};
        for (text, line, ty, expected) in [
            ("@1 fm\n\t1\n\t2\n\nA c", 1, Fm, Some((0, 2))),
            ("@1 FM\n\t1", 0, Fm, Some((0, 1))),
            ("@2\n; c\nfm\n\t1\n\nA c", 3, Fm, Some((0, 3))),
            ("@9 psg\n\t15>10:5\n\t1", 2, Fm, None),
            ("@9 psg\n\t15>10:5\n\nA c", 1, Psg, Some((0, 1))),
            ("A c\n\t1", 1, Fm, None),
            ("@1 fmt\n\t1", 1, Fm, None),
            ("@1 fm\n\t1\n\n\n\t2", 0, Fm, Some((0, 1))),
            ("@1 fm\n\t1\n\n; c\n\n\t2", 0, Fm, Some((0, 1))),
            ("@1 fm\n\t1\n\n\n; c", 4, Fm, None),
            ("@1 fm\n\t1\n; c\n; d", 0, Fm, Some((0, 1))),
        ] {
            assert_eq!(block(text, line, ty), expected, "{text:?}");
        }
    }

    #[test]
    fn previews_play_the_block_on_the_platform_of_the_song() {
        let fm = "#platform mdsdrv\n@1\r\n fm\r\n\t1 1\n\nA c\n";
        let block = extract_instrument_block(fm, 1, InstrumentType::Fm).expect("block");
        assert_eq!((block.start_line, block.end_line), (1, 3));
        assert_eq!(
            build_preview_mml(fm, &block, "J 'mode 1'"),
            "#platform mdsdrv\n\n@1\n fm\n\t1 1\n\n\
             J 'mode 1' @1 o4 l8 c r d r e r f r g r a r b r >c r\n"
        );
        let pcm = "@4 pcm \"snare.wav\"\n";
        let block = extract_instrument_block(pcm, 0, InstrumentType::Pcm).expect("block");
        assert_eq!(
            build_preview_mml(pcm, &block, "F"),
            "#platform megadrive\n\n@4 pcm \"snare.wav\"\n\nF @4 o4 l1 c^1^1^1\n"
        );
    }
}

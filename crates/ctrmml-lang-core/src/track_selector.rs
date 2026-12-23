//! Leading track selectors.
//!
//! A track line starts with the tracks its MML applies to: `A`..`Z` are
//! tracks 0..25, `0`..`9` are 26..35 and `*N` is track N. Whitespace or the
//! end of the line follows.

use serde::Serialize;

use crate::doc::Doc;
use crate::docs::CHANNEL_DESCRIPTIONS;
use crate::text_scan::leading_number;

/// One track name within a selector, as byte columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct LeadingTrackSpan {
    pub track_id: u32,
    pub start: usize,
    pub end: usize,
}

/// A selector at the start of a line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct LeadingTrackSelector {
    pub spans: Vec<LeadingTrackSpan>,
    /// Just past the last span.
    pub end: usize,
}

impl LeadingTrackSelector {
    /// The Mega Drive channels it selects, as `FM1, FM2`.
    pub(crate) fn channel_names(&self) -> Option<String> {
        let names: Vec<&str> = self
            .spans
            .iter()
            .filter_map(|span| CHANNEL_DESCRIPTIONS.get(span.track_id as usize).copied())
            .filter(|name| *name != "Dummy")
            .collect();
        (!names.is_empty()).then(|| names.join(", "))
    }
}

/// The selector `line` starts with.
pub fn parse_leading_track_selector(line: &str) -> Option<LeadingTrackSelector> {
    let bytes = line.as_bytes();
    let mut spans = Vec::new();
    let mut start = 0;
    while let Some(&byte) = bytes
        .get(start)
        .filter(|byte| !matches!(byte, b' ' | b'\t'))
    {
        let (track_id, len) = match byte {
            b'A'..=b'Z' => ((byte - b'A') as u32, 1),
            b'0'..=b'9' => (26 + (byte - b'0') as u32, 1),
            b'*' => {
                let (id, digits) = leading_number(&line[start + 1..])?;
                (id, 1 + digits)
            }
            _ => return None,
        };
        spans.push(LeadingTrackSpan {
            track_id,
            start,
            end: start + len,
        });
        start += len;
    }
    (!spans.is_empty()).then_some(LeadingTrackSelector { spans, end: start })
}

/// The nearest selector at or above `line`, and its line.
pub fn find_enclosing_track_selector(doc: &Doc, line: u32) -> Option<(LeadingTrackSelector, u32)> {
    (0..=line)
        .rev()
        .find_map(|index| Some((parse_leading_track_selector(doc.line(index))?, index)))
}

/// Whether `line` holds track MML: the nearest line at or above it that is
/// not indented or blank starts with a selector.
pub fn line_carries_track_mml(doc: &Doc, line: u32) -> bool {
    (0..=line)
        .rev()
        .map(|index| doc.line(index))
        .find(|text| text.bytes().next().is_some_and(|byte| byte > b' '))
        .is_some_and(|text| parse_leading_track_selector(text).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_letters_digits_and_numbers() {
        for (line, ids, end) in [
            ("A cdefg", &[0][..], 1),
            ("Z\tc", &[25], 1),
            ("09 c", &[26, 35], 2),
            ("*42 c", &[42], 3),
            ("ABCD", &[0, 1, 2, 3], 4),
            ("A0*5 c", &[0, 26, 5], 4),
        ] {
            let selector = parse_leading_track_selector(line).expect(line);
            let tracks: Vec<u32> = selector.spans.iter().map(|span| span.track_id).collect();
            assert_eq!((tracks.as_slice(), selector.end), (ids, end), "{line}");
        }
        let span = parse_leading_track_selector("A*42 c").unwrap().spans[1];
        assert_eq!((span.start, span.end), (1, 4));
    }

    #[test]
    fn rejects_other_lines() {
        for line in [
            "",
            " A",
            "\tA",
            ";c",
            "#title x",
            "@0 fm",
            "a cde",
            "Ab c",
            "* c",
            "*A",
            "*99999999999 c",
            "あ",
        ] {
            assert!(parse_leading_track_selector(line).is_none(), "{line:?}");
        }
    }

    #[test]
    fn finds_the_enclosing_selector() {
        let doc = Doc::new("; x\nAB o4\n c\n@1 fm\n\nC d");
        let at = |line| find_enclosing_track_selector(&doc, line).map(|(s, at)| (s.end, at));
        assert_eq!(at(0), None);
        assert_eq!(at(1), Some((2, 1)));
        assert_eq!(at(4), Some((2, 1)));
        assert_eq!(at(5), Some((1, 5)));
    }

    #[test]
    fn track_mml_includes_indented_continuations_only() {
        let doc = Doc::new("#title c\n c\nA c\n\n\td\n; c\n e\n@1 fm\n 1 2");
        let lines: Vec<u32> = (0..9)
            .filter(|&l| line_carries_track_mml(&doc, l))
            .collect();
        assert_eq!(lines, [2, 3, 4]);
    }
}

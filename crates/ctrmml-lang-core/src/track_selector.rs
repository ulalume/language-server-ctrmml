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
    pub(crate) fn tracks(&self) -> Vec<u32> {
        self.spans.iter().map(|span| span.track_id).collect()
    }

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

/// Whether the line leaves the selected tracks as they are.
pub(crate) fn continues_track(line: &str) -> bool {
    line.is_empty() || line.starts_with([' ', '\t', ';'])
}

/// The selector of the track that the MML on `line` belongs to, and the
/// selector's line. Blank and indented lines and comments continue the line
/// above them.
pub(crate) fn track_at(doc: &Doc, line: u32) -> Option<(LeadingTrackSelector, u32)> {
    let continues = |text: &str| text.is_empty() || text.starts_with([' ', '\t', ';']);
    let start = (0..=line)
        .rev()
        .find(|&index| !continues(doc.line(index)))?;
    Some((parse_leading_track_selector(doc.line(start))?, start))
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
            assert_eq!(
                (selector.tracks().as_slice(), selector.end),
                (ids, end),
                "{line}"
            );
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
    fn finds_the_track_of_a_line() {
        let doc = Doc::new("; x\nAB o4\n c\n\n; x\n\td\n#title x\n c\n@1 fm\nC d\nx\n");
        let lines = (0..doc.line_count()).map(|line| track_at(&doc, line).map(|(_, at)| at));
        let ab = Some(1);
        let expected = [
            None,
            ab,
            ab,
            ab,
            ab,
            ab,
            None,
            None,
            None,
            Some(9),
            None,
            None,
        ];
        assert!(lines.eq(expected));
    }
}

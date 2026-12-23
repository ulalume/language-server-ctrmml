//! The tokens of an `@N psg` definition, as ctrmml's `add_ins_psg` reads them.

use serde::Serialize;

use crate::completion::{byte_offset_to_utf16_character, EditRange, Pos};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PsgTokenKind {
    /// `value[>target][:length]`: volumes `0..=15` over `length` frames, which
    /// is at least 1. The driver counts frames in 8 bits; this does not wrap.
    Volume { value: u8, target: u8, length: u32 },
    /// `/`: the volume before it holds until the key is released.
    Sustain,
    /// `|`: the envelope repeats from here.
    Loop,
    /// `l:N`: the length of the volumes after it that have none.
    DefaultLength { length: u32 },
    /// Anything else. ctrmml may still read the start of it.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct PsgToken {
    #[serde(flatten)]
    pub kind: PsgTokenKind,
    pub range: EditRange,
}

/// The tokens after the `psg` keyword of a definition; `None` without one.
pub fn psg_tokens(text: &str) -> Option<Vec<PsgToken>> {
    let mut tokens: Option<Vec<PsgToken>> = None;
    let mut default_length = 1;
    for (line_index, line) in text.split('\n').enumerate() {
        let content = line.split(';').next().unwrap_or_default();
        for token in content.split(is_separator).filter(|t| !t.is_empty()) {
            let Some(tokens) = tokens.as_mut() else {
                if token.eq_ignore_ascii_case("psg") {
                    tokens = Some(Vec::new());
                }
                continue;
            };
            let kind = token_kind(token, default_length);
            if let PsgTokenKind::DefaultLength { length } = kind {
                default_length = length;
            }
            let start = token.as_ptr() as usize - line.as_ptr() as usize;
            let pos = |byte| Pos {
                line: line_index as u32,
                character: byte_offset_to_utf16_character(line, byte),
            };
            tokens.push(PsgToken {
                kind,
                range: EditRange {
                    start: pos(start),
                    end: pos(start + token.len()),
                },
            });
        }
    }
    tokens
}

fn is_separator(c: char) -> bool {
    c.is_ascii_whitespace() || c == ','
}

fn token_kind(token: &str, default_length: u32) -> PsgTokenKind {
    match token {
        "/" => PsgTokenKind::Sustain,
        "|" => PsgTokenKind::Loop,
        _ => default_length_of(token)
            .or_else(|| volume_of(token, default_length))
            .unwrap_or(PsgTokenKind::Unknown),
    }
}

fn default_length_of(token: &str) -> Option<PsgTokenKind> {
    let length = number(token.strip_prefix("l:")?)?.max(1);
    Some(PsgTokenKind::DefaultLength { length })
}

fn volume_of(token: &str, default_length: u32) -> Option<PsgTokenKind> {
    let (volumes, length) = match token.split_once(':') {
        Some((volumes, length)) => (volumes, Some(number(length)?)),
        None => (token, None),
    };
    let (value, target) = volumes.split_once('>').unwrap_or((volumes, volumes));
    let value = number(value)?.min(15) as u8;
    let target = number(target)?.min(15) as u8;
    let distance = u32::from(value.abs_diff(target));
    let length = length.unwrap_or(match distance {
        0 => default_length,
        _ => distance + 1,
    });
    Some(PsgTokenKind::Volume {
        value,
        target,
        length: length.max(1),
    })
}

/// Digits only, limited to `u32::MAX`.
fn number(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(text.parse().unwrap_or(u32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use PsgTokenKind::*;

    fn kinds(text: &str) -> Vec<PsgTokenKind> {
        let tokens = psg_tokens(text).expect("a psg definition");
        tokens.into_iter().map(|token| token.kind).collect()
    }

    fn volume(value: u8, target: u8, length: u32) -> PsgTokenKind {
        Volume {
            value,
            target,
            length,
        }
    }

    #[test]
    fn volumes_take_the_length_of_their_slide_or_the_default() {
        assert_eq!(
            kinds("@5 psg 15 10:5 15>0 5>10 0>15:20 7>7"),
            [
                volume(15, 15, 1),
                volume(10, 10, 5),
                volume(15, 0, 16),
                volume(5, 10, 6),
                volume(0, 15, 20),
                volume(7, 7, 1),
            ]
        );
    }

    #[test]
    fn the_default_length_counts_from_its_token() {
        assert_eq!(
            kinds("@1 psg 15 l:3 10 9:2 8>7 l:0 6"),
            [
                volume(15, 15, 1),
                DefaultLength { length: 3 },
                volume(10, 10, 3),
                volume(9, 9, 2),
                volume(8, 7, 2),
                DefaultLength { length: 1 },
                volume(6, 6, 1),
            ]
        );
    }

    #[test]
    fn values_are_limited() {
        assert_eq!(
            kinds("@1 psg 99 0>99 15:0 15:300 1:99999999999"),
            [
                volume(15, 15, 1),
                volume(0, 15, 16),
                volume(15, 15, 1),
                volume(15, 15, 300),
                volume(1, 1, u32::MAX),
            ]
        );
    }

    #[test]
    fn markers_and_separators() {
        assert_eq!(
            kinds("@1 PSG 15,10\t/ ; 1 2\r\n |,0\r\n"),
            [
                volume(15, 15, 1),
                volume(10, 10, 1),
                Sustain,
                Loop,
                volume(0, 0, 1),
            ]
        );
    }

    #[test]
    fn tokens_that_are_not_read_whole_are_unknown() {
        for token in [
            "x", "15/", "|0", "15>", "15:", "l:", "l:x", "L:3", "15>-1", "あ",
        ] {
            assert_eq!(kinds(&format!("@1 psg {token}")), [Unknown], "{token}");
        }
    }

    #[test]
    fn ranges_count_lines_and_utf16_units() {
        let tokens = psg_tokens("@1 psg ; 𝄞\n 𝄞 15>0:4").unwrap();
        let ranges: Vec<_> = tokens
            .iter()
            .map(|t| {
                (
                    t.range.start.line,
                    t.range.start.character,
                    t.range.end.character,
                )
            })
            .collect();
        assert_eq!(ranges, [(1, 1, 3), (1, 4, 10)]);
    }

    #[test]
    fn needs_the_keyword() {
        assert_eq!(psg_tokens("@1 fm 1 1 1 1"), None);
        assert_eq!(psg_tokens("@1 psg"), Some(Vec::new()));
    }
}

//! `ctrmml-cmd` check reports and playback positions as UTF-16 ranges.
//!
//! The compiler counts columns in UTF-8 bytes; editors count UTF-16 code
//! units. These conversions are the only place the two meet.

use serde::{Deserialize, Serialize};

use crate::doc::{Doc, EditRange};
use crate::lexer::command_at;
use crate::text_scan::whitespace_token_at;

/// The JSON report of `ctrmml-cmd check --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CheckReport {
    #[serde(default)]
    pub errors: Vec<CheckMessage>,
    #[serde(default)]
    pub warnings: Vec<CheckMessage>,
}

/// One check message: a 1-based line, a 1-based byte column and a byte
/// length, which is 0 or 1 if only the position is known.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CheckMessage {
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub line: u32,
    #[serde(default)]
    pub col: u32,
    #[serde(default)]
    pub length: u32,
    #[serde(default)]
    pub code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// A check message placed on the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct CheckDiagnostic {
    pub severity: Severity,
    pub message: String,
    pub code: Option<String>,
    pub range: EditRange,
}

/// Errors then warnings of `report`, with UTF-16 ranges in `text`.
/// Messages with empty text are dropped. A message without a length spans the
/// command or word at its position.
pub fn check_report_to_diagnostics(text: &str, report: &CheckReport) -> Vec<CheckDiagnostic> {
    let doc = Doc::new(text);
    let errors = report.errors.iter().map(|msg| (msg, Severity::Error));
    let warnings = report.warnings.iter().map(|msg| (msg, Severity::Warning));
    errors
        .chain(warnings)
        .filter(|(msg, _)| !msg.message.trim().is_empty())
        .map(|(msg, severity)| CheckDiagnostic {
            severity,
            message: msg.message.clone(),
            code: (!msg.code.trim().is_empty()).then(|| msg.code.clone()),
            range: message_range(&doc, msg),
        })
        .collect()
}

fn message_range(doc: &Doc, msg: &CheckMessage) -> EditRange {
    let index = msg.line.saturating_sub(1);
    let start = msg.col.saturating_sub(1) as usize;
    let command = || command_at(doc, index, start).map(|token| (token.start, token.end));
    let word = || whitespace_token_at(doc.line(index), start).map(|(_, start, end)| (start, end));
    match (msg.length <= 1).then(|| command().or_else(word)).flatten() {
        Some((start, end)) => doc.range(index, start, end),
        None => char_range(doc, index, start, msg.length),
    }
}

/// A sounding event's position: 0-based line and 0-based byte column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct PlaybackPosition {
    pub line: u32,
    pub col: u32,
}

/// One-character UTF-16 ranges for `positions`, without repeats. Positions
/// past the last line are dropped.
pub fn playback_ranges(text: &str, positions: &[PlaybackPosition]) -> Vec<EditRange> {
    let doc = Doc::new(text);
    let mut seen = Vec::new();
    for position in positions {
        if position.line < doc.line_count() && !seen.contains(position) {
            seen.push(*position);
        }
    }
    seen.iter()
        .map(|position| char_range(&doc, position.line, position.col as usize, 1))
        .collect()
}

/// `length` bytes from byte column `start`, widened to whole characters and
/// to at least one.
fn char_range(doc: &Doc, index: u32, start: usize, length: u32) -> EditRange {
    let line = doc.line(index);
    let start = line.floor_char_boundary(start);
    let end = line.ceil_char_boundary(start + length.max(1) as usize);
    doc.range(index, start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(line: u32, col: u32, length: u32) -> CheckMessage {
        CheckMessage {
            message: "unterminated '[]' loop".to_string(),
            line,
            col,
            length,
            code: "parse_error".to_string(),
        }
    }

    #[test]
    fn check_columns_after_japanese_text_count_utf16_units() {
        // ctrmml-cmd reports the `]` of `A 'あ' c ] e` at byte column 11.
        let report = CheckReport {
            errors: vec![message(1, 11, 0)],
            warnings: Vec::new(),
        };
        let diagnostics = check_report_to_diagnostics("A 'あ' c ] e\n", &report);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].range, EditRange::at(0, 8, 9));
        assert_eq!(diagnostics[0].severity, Severity::Error);
        assert_eq!(diagnostics[0].code.as_deref(), Some("parse_error"));
    }

    #[test]
    fn errors_come_before_warnings_and_empty_messages_are_dropped() {
        let mut warning = message(2, 1, 2);
        warning.message = "w".to_string();
        warning.code = " ".to_string();
        let mut empty = message(1, 1, 1);
        empty.message = "  ".to_string();
        let report = CheckReport {
            errors: vec![empty, message(1, 3, 1)],
            warnings: vec![warning],
        };
        let diagnostics = check_report_to_diagnostics("A c\nB d\n", &report);
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].severity, Severity::Error);
        assert_eq!(diagnostics[1].severity, Severity::Warning);
        assert_eq!(diagnostics[1].range, EditRange::at(1, 0, 2));
        assert_eq!(diagnostics[1].code, None);
    }

    #[test]
    fn a_position_widens_to_its_command_or_word() {
        let text = "@1 ; c\nAB o4 c+4.d 'lfo 1' ; e\n  'あ' o\n@2\t; c\n@3 fm 1";
        for (line, col, length, expected) in [
            (2, 7, 1, (6, 10)),
            (2, 8, 0, (6, 10)),
            (2, 11, 1, (10, 11)),
            (2, 13, 1, (12, 19)),
            (2, 7, 2, (6, 8)),
            (2, 1, 0, (0, 2)),
            (3, 4, 1, (2, 5)),
            (3, 9, 0, (6, 7)),
            (4, 0, 0, (0, 2)),
            (5, 4, 0, (3, 5)),
        ] {
            let report = CheckReport {
                errors: vec![message(line, col, length)],
                warnings: Vec::new(),
            };
            let (start, end) = expected;
            assert_eq!(
                check_report_to_diagnostics(text, &report)[0].range,
                EditRange::at(line - 1, start, end),
                "{line}:{col}"
            );
        }
    }

    #[test]
    fn a_length_inside_a_character_widens_to_the_whole_character() {
        let report = CheckReport {
            errors: vec![message(1, 3, 2)],
            warnings: Vec::new(),
        };
        let diagnostics = check_report_to_diagnostics("A 'あ'", &report);
        assert_eq!(diagnostics[0].range, EditRange::at(0, 2, 4));
    }

    #[test]
    fn messages_on_missing_or_empty_lines_stay_at_their_start() {
        let report = CheckReport {
            errors: vec![message(0, 0, 3), message(9, 4, 1)],
            warnings: Vec::new(),
        };
        let diagnostics = check_report_to_diagnostics("A c\n", &report);
        assert_eq!(diagnostics[0].range, EditRange::at(0, 0, 3));
        assert_eq!(diagnostics[1].range, EditRange::at(8, 0, 0));
    }

    #[test]
    fn playback_positions_after_japanese_text_count_utf16_units() {
        let positions = [
            PlaybackPosition { line: 0, col: 8 },
            PlaybackPosition { line: 0, col: 8 },
            PlaybackPosition { line: 3, col: 0 },
        ];
        assert_eq!(
            playback_ranges("A 'あ' c d\n", &positions),
            [EditRange::at(0, 6, 7)]
        );
    }
}

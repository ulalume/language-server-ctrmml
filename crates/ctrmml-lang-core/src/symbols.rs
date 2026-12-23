//! Definitions and the document outline.

use serde::Serialize;

use crate::doc::{Doc, EditRange, Pos};
use crate::instrument::{definition_end, instrument_header_at, instrument_name};
use crate::text_scan::{digits_len, ends_name, is_in_comment, strip_keyword, token_at};
use crate::track_selector::parse_leading_track_selector;

/// Definition prefixes, longest first: `@E1`, `@M1`, `@P1` tables, `@1`
/// instruments and `*1` tracks.
const DEFINITION_PREFIXES: [&str; 5] = ["@E", "@M", "@P", "@", "*"];

/// The definition of the `@N`, `@EN`, `@MN`, `@PN` or `*N` reference at the
/// position: the first line that starts with it, followed by whitespace,
/// `;` or the end of the line. Returns the defining name's range.
pub fn definition_at(text: &str, line: u32, character: u32) -> Option<EditRange> {
    let doc = Doc::new(text);
    let content = doc.line(line);
    let column = doc.column(Pos { line, character });
    if is_in_comment(content, column) {
        return None;
    }
    let (token, _, _) = token_at(content, column)?;
    let name = DEFINITION_PREFIXES.into_iter().find_map(|prefix| {
        let digits = digits_len(token.strip_prefix(prefix)?);
        (digits > 0).then(|| &token[..prefix.len() + digits])
    })?;

    (0..doc.line_count()).find_map(|index| {
        let after = strip_keyword(doc.line(index), name)?;
        ends_name(after).then(|| doc.range(index, 0, name.len()))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "lowercase")]
pub enum SymbolKind {
    /// `#title`, `#platform`, …
    Meta,
    /// `@N <type>`.
    Instrument,
    /// `@EN`, `@MN`, `@PN` tables.
    Envelope,
    /// The first line of each track selector (`A`, `GHI`, `*40`).
    Track,
}

/// One outline entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct DocumentSymbol {
    pub name: String,
    pub detail: Option<String>,
    pub kind: SymbolKind,
    /// The whole definition: an instrument's block, or the line.
    pub range: EditRange,
    /// The name as written.
    pub selection_range: EditRange,
}

/// The document's definitions in order: meta lines, instruments, envelope
/// tables and the first line of each distinct track selector.
pub fn document_symbols(text: &str) -> Vec<DocumentSymbol> {
    let doc = Doc::new(text);
    let mut tracks: Vec<&str> = Vec::new();
    (0..doc.line_count())
        .filter_map(|index| {
            let line = doc.line(index);
            let symbol = |kind, end, detail| DocumentSymbol {
                name: line[..end].to_string(),
                detail,
                kind,
                range: doc.range(index, 0, line.len()),
                selection_range: doc.range(index, 0, end),
            };

            if let Some(selector) = parse_leading_track_selector(line) {
                let name = &line[..selector.end];
                if tracks.contains(&name) {
                    return None;
                }
                tracks.push(name);
                let detail = selector.channel_names();
                return Some(symbol(SymbolKind::Track, selector.end, detail));
            }
            if line.starts_with('#') {
                let end = line.find(char::is_whitespace).unwrap_or(line.len());
                let value = line[end..].trim();
                let detail = (!value.is_empty()).then(|| value.to_string());
                return Some(symbol(SymbolKind::Meta, end, detail));
            }
            if let Some(header) = instrument_header_at(&doc, index) {
                let end_line = definition_end(&doc, index);
                let detail = [header.keyword, instrument_name(line).unwrap_or("")].join(" ");
                let detail = Some(detail.trim().to_string()).filter(|text| !text.is_empty());
                let mut symbol = symbol(SymbolKind::Instrument, header.number_end, detail);
                symbol.range.end = doc.range(end_line, 0, doc.line(end_line).len()).end;
                return Some(symbol);
            }
            let end = table_name_end(line)?;
            Some(symbol(SymbolKind::Envelope, end, None))
        })
        .collect()
}

/// The end of a leading `@EN` / `@MN` / `@PN` name.
fn table_name_end(line: &str) -> Option<usize> {
    let rest = ["@E", "@M", "@P"]
        .into_iter()
        .find_map(|prefix| strip_keyword(line, prefix))?;
    let digits = digits_len(rest);
    (digits > 0 && ends_name(&rest[digits..])).then_some(2 + digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_are_found_by_prefix_and_number() {
        let text = "@10 fm\n@1 psg 15\n@E1 1 2\n*3 c d\nA @1 @E1 *3\n";
        assert_eq!(definition_at(text, 4, 3), Some(EditRange::at(1, 0, 2)));
        assert_eq!(definition_at(text, 4, 6), Some(EditRange::at(2, 0, 3)));
        assert_eq!(definition_at(text, 4, 10), Some(EditRange::at(3, 0, 2)));
    }

    #[test]
    fn definition_positions_count_utf16_units() {
        // `あ` and the ideographic space are one UTF-16 unit and three bytes.
        let text = "@1 fm\nA 'あ\u{3000}' @1\n";
        assert_eq!(definition_at(text, 1, 9), Some(EditRange::at(0, 0, 2)));
    }

    #[test]
    fn a_definition_needs_a_boundary_after_its_number() {
        assert_eq!(definition_at("@1fm\nA @1\n", 1, 3), None);
        assert_eq!(definition_at("@12 fm\nA @1\n", 1, 3), None);
    }

    #[test]
    fn indented_names_are_not_definitions() {
        let text = "A c\n  @1 d\n  @M1 e\n  #title x\n@1 psg 15\n";
        assert_eq!(definition_at(text, 1, 3), Some(EditRange::at(4, 0, 2)));
        let symbols = document_symbols(text).into_iter();
        let names: Vec<String> = symbols.map(|symbol| symbol.name).collect();
        assert_eq!(names, ["A", "@1"]);
    }

    #[test]
    fn references_in_comments_have_no_definition() {
        assert_eq!(definition_at("@1 fm\nA c ; @1\n", 1, 7), None);
    }

    #[test]
    fn symbols_list_meta_instruments_tables_and_first_track_lines() {
        let text = concat!(
            "#title Song\n",
            "@1 fm ; Bass\n",
            " 3 4\n",
            " 31 0 0 0 0 0 0 0 0 0\n",
            "\n",
            "@2 psg 15 0\n",
            "@M1 0 12\n",
            "@3\n",
            "  2op 1 2 3 4 0\n",
            "A t120 @1 c\n",
            "B c\n",
            "A d\n",
            "*40 c\n",
        );
        let symbols = document_symbols(text);
        let summary: Vec<(&str, Option<&str>, SymbolKind)> = symbols
            .iter()
            .map(|symbol| (symbol.name.as_str(), symbol.detail.as_deref(), symbol.kind))
            .collect();
        assert_eq!(
            summary,
            [
                ("#title", Some("Song"), SymbolKind::Meta),
                ("@1", Some("fm Bass"), SymbolKind::Instrument),
                ("@2", Some("psg"), SymbolKind::Instrument),
                ("@M1", None, SymbolKind::Envelope),
                ("@3", Some("2op"), SymbolKind::Instrument),
                ("A", Some("FM1"), SymbolKind::Track),
                ("B", Some("FM2"), SymbolKind::Track),
                ("*40", None, SymbolKind::Track),
            ]
        );
        assert_eq!(
            symbols[1].range,
            EditRange::new(EditRange::at(1, 0, 0).start, EditRange::at(3, 21, 21).end)
        );
        assert_eq!(symbols[1].selection_range, EditRange::at(1, 0, 2));
        assert_eq!(symbols[4].range.end.line, 8);
        assert_eq!(symbols[0].selection_range, EditRange::at(0, 0, 6));
    }

    #[test]
    fn symbol_ranges_count_utf16_units() {
        let symbols = document_symbols("#title あい\n");
        assert_eq!(symbols[0].range, EditRange::at(0, 0, 9));
        assert_eq!(symbols[0].detail.as_deref(), Some("あい"));
    }
}

//! Hover help for the command, keyword or value under the cursor.

use std::ops::Range;

use serde::Serialize;

use crate::doc::{Doc, EditRange, Pos};
use crate::docs::{all_docs, command_entry, find_entry, DocEntry};
use crate::instrument::{instrument_header_at, instrument_header_for_keyword_line};
use crate::text_scan::{
    digits_len, is_at_number, is_in_comment, is_in_key_sig, quote_bounds, whitespace_token_at,
};
use crate::track_selector::parse_leading_track_selector;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct HoverInfo {
    pub markdown: String,
    pub line: u32,
    /// UTF-16 columns.
    pub start: u32,
    pub end: u32,
    /// The table of the docs that has the shown entry, or `"tracks"`. `None`
    /// for PCM paths and PSG envelopes.
    pub table: Option<&'static str>,
    /// The entry's key; `"letters"` or `"numeric"` for tracks.
    pub key: Option<&'static str>,
}

struct Hit {
    markdown: String,
    /// Byte columns.
    span: Range<usize>,
    source: Option<(&'static str, &'static str)>,
}

impl Hit {
    fn new(label: &str, doc: &str, span: Range<usize>) -> Self {
        let label = label.replace('`', "\\`");
        let markdown = format!("`{label}`\n\n{doc}");
        Self {
            markdown: markdown.trim_end().to_string(),
            span,
            source: None,
        }
    }

    fn entry(table: &'static str, entry: &'static DocEntry, span: Range<usize>) -> Self {
        let detail_only = entry.doc.is_empty() && table == "meta_keywords";
        let doc = if detail_only {
            &entry.detail
        } else {
            &entry.doc
        };
        Self {
            source: Some((table, &entry.key)),
            ..Self::new(&entry.label, doc, span)
        }
    }

    fn command(key: &str, span: Range<usize>) -> Option<Self> {
        let entry = find_entry(&all_docs().commands, key)?;
        Some(Self::entry("commands", entry, span))
    }
}

/// The help for what is at 0-based `line` and UTF-16 `character`.
pub fn hover_at(text: &str, line: u32, character: u32) -> Option<HoverInfo> {
    let doc = Doc::new(text);
    let content = doc.line(line);
    let column = doc.column(Pos { line, character });
    if is_in_comment(content, column) {
        return None;
    }
    let hit = two_op_hit(&doc, line, column)
        .or_else(|| fm_hit(&doc, line, column))
        .or_else(|| psg_hit(&doc, line, column))
        .or_else(|| track_hit(content, column))
        .or_else(|| quoted_command_hit(content, column))
        .or_else(|| token_hit(content, column))?;
    let EditRange { start, end } = doc.range(line, hit.span.start, hit.span.end);
    Some(HoverInfo {
        markdown: hit.markdown,
        line,
        start: start.character,
        end: end.character,
        table: hit.source.map(|(table, _)| table),
        key: hit.source.map(|(_, key)| key),
    })
}

/// `*N` anywhere, or track letters at the start of the line.
fn track_hit(line: &str, column: usize) -> Option<Hit> {
    let (token, start, end) = whitespace_token_at(line, column)?;
    let docs = all_docs();
    let (key, doc) = if token.strip_prefix('*').is_some_and(is_number) {
        ("numeric", docs.track_doc_numeric)
    } else if start == 0 && token.bytes().all(|byte| byte.is_ascii_uppercase()) {
        ("letters", docs.track_doc_letters)
    } else {
        return None;
    };
    Some(Hit {
        source: Some(("tracks", key)),
        ..Hit::new(docs.track_help_label, doc, start..end)
    })
}

/// A platform command, `'mode 1'`, with its quotes.
fn quoted_command_hit(line: &str, column: usize) -> Option<Hit> {
    let (open, close) = quote_bounds(line, column, '\'')?;
    let command = line[open + 1..close.max(open + 1)]
        .split_whitespace()
        .next()?;
    let entry = find_entry(&all_docs().platform_commands, command)?;
    Some(Hit::entry("platform_commands", entry, open..close + 1))
}

/// The path in `@N pcm "path"`, with its quotes.
fn pcm_path_hit(line: &str, column: usize) -> Option<Hit> {
    let (open, close) = quote_bounds(line, column, '"')?;
    let before: Vec<&str> = line[..open].split_whitespace().collect();
    let keyword = before
        .iter()
        .rposition(|token| token.eq_ignore_ascii_case("pcm"))?;
    let path = &line[open + 1..close];
    if path.is_empty() || !is_at_number(before.get(keyword.checked_sub(1)?)?) {
        return None;
    }
    let path = path.replace('`', "\\`");
    Some(Hit {
        markdown: format!("**PCM sample path**\n\nRelative to the MML file: `{path}`"),
        span: open..close + 1,
        source: None,
    })
}

fn token_hit(line: &str, column: usize) -> Option<Hit> {
    let docs = all_docs();
    let token = whitespace_token_at(line, column);
    let instrument = token.and_then(|(token, start, _)| at_number_hit(token, start, column));
    if let Some((hit, (_, start, end))) = instrument.as_ref().zip(token) {
        if hit.span == (start..end) {
            return instrument;
        }
    }
    if let Some(hit) = pcm_path_hit(line, column) {
        return Some(hit);
    }

    let keyword = line.trim_start().strip_prefix('#');
    let (before, after) = line.split_at(column);
    let is_key_sig =
        is_in_key_sig(line, column) || (before.ends_with('_') && after.starts_with('{'));
    let is_symbol = after.starts_with(['[', ']', '(', ')', '|', '/', '{', '}', '>', '<']);
    if keyword.is_none() && is_symbol && !is_key_sig {
        return Hit::command(&after[..1], column..column + 1);
    }

    let (token, start, end) = token?;
    let keyword = keyword.and_then(|keyword| keyword.split_whitespace().next());
    if keyword.is_some() && !line[..start].trim().is_empty() {
        let (table, entries) = match keyword? {
            "platform" => ("platform_values", &docs.platform_values),
            "option" => ("option_values", &docs.option_values),
            "timesig" => ("timesig_values", &docs.timesig_values),
            "group" => ("group_values", &docs.group_values),
            _ => return None,
        };
        return Some(Hit::entry(table, find_entry(entries, token)?, start..end));
    }
    if token.starts_with('#') {
        let entry = find_entry(&docs.meta_keywords, token)?;
        return Some(Hit::entry("meta_keywords", entry, start..end));
    }
    if instrument.is_some() {
        return instrument;
    }
    if after.starts_with("\\=") {
        return Hit::command("\\=", column..column + 2);
    }
    if after.starts_with('\\') {
        return Hit::command("\\", column..column + 1);
    }
    if after.starts_with('=') && before.ends_with('\\') {
        return Hit::command("\\=", column - 1..column + 1);
    }
    if let Some(entry) = find_entry(&docs.instrument_types, token) {
        return Some(Hit::entry("instrument_types", entry, start..end));
    }
    let is_parameter = |entry: &&DocEntry| token.starts_with(&entry.key);
    if let Some(entry) = docs.rate_offset.iter().find(is_parameter) {
        return Some(Hit::entry("rate_offset", entry, start..end));
    }
    command_hit(token, start, column)
}

/// `@N` or `@MN` around `column` in the `token` that begins at `start`.
fn at_number_hit(token: &str, start: usize, column: usize) -> Option<Hit> {
    let offset = (column - start).min(token.len() - 1);
    let at = token.get(..=offset)?.rfind('@')?;
    let rest = &token[at + 1..];
    let (number, key) = match rest.strip_prefix('M') {
        Some(number) => (number, "@M<num>"),
        None => (rest, "@<num>"),
    };
    let digits = digits_len(number);
    let end = token.len() - number.len() + digits;
    if digits == 0 || offset >= end {
        return None;
    }
    let entry = find_entry(&all_docs().at_meta, key)?;
    Some(Hit::entry("at_meta", entry, start + at..start + end))
}

/// The command around `column` in the `token` that begins at `start`.
fn command_hit(token: &str, start: usize, column: usize) -> Option<Hit> {
    let offset = (column - start).min(token.len() - 1);
    let mut at = 0;
    while at <= offset {
        let rest = &token[at..];
        let Some((key, length)) = command_at_start(rest) else {
            at += rest.chars().next()?.len_utf8();
            continue;
        };
        if offset < at + length {
            let is_accidental = offset == at + 1 && rest[1..].starts_with(['+', '-', '=']);
            if key == "notes" && is_accidental {
                return None;
            }
            let signed = rest[1..].starts_with(['+', '-']);
            let entry = command_entry(key, signed)?;
            return Some(Hit::entry(
                "commands",
                entry,
                start + at..start + at + length,
            ));
        }
        at += length;
    }
    None
}

/// The docs key and the length of the command `text` starts with.
fn command_at_start(text: &str) -> Option<(&str, usize)> {
    /// Where the number at `at` ends.
    fn number_end(text: &str, at: usize) -> usize {
        let sign = text[at..].starts_with(['+', '-']) as usize;
        at + sign + digits_len(&text[at + sign..])
    }
    let first = text.chars().next()?;
    match first {
        'a'..='h' => {
            let mut end = 1 + text[1..].starts_with(['+', '-', '=']) as usize;
            end += text[end..].starts_with(':') as usize;
            end += digits_len(&text[end..]);
            let dotted = text[end..].trim_start_matches('.');
            Some(("notes", text.len() - dotted.len()))
        }
        '_' => {
            let sign = 1 + text.starts_with("__") as usize;
            if text[sign..].starts_with('{') {
                let end = text.find('}').map_or(text.len(), |close| close + 1);
                Some(("_{", end))
            } else {
                Some((&text[..sign], number_end(text, sign)))
            }
        }
        '\\' if text.starts_with("\\=") => {
            let delay = number_end(text, 2);
            let comma = text[delay..].starts_with(',') as usize;
            Some(("\\=", number_end(text, delay + comma)))
        }
        '\\' => Some(("\\", 1 + digits_len(&text[1..]))),
        _ if "olQqCRLstTvVpkKMGDr^&".contains(first) => Some((&text[..1], number_end(text, 1))),
        _ => None,
    }
}

/// Whether `text` is digits only.
fn is_number(text: &str) -> bool {
    !text.is_empty() && digits_len(text) == text.len()
}

/// The column spans of the numbers in `text`, with their signs.
fn numbers(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(skipped) = text[at..].find(|ch: char| ch.is_ascii_digit()) {
        let digits = at + skipped;
        let sign = text[at..digits].ends_with(['+', '-']) as usize;
        at = digits + digits_len(&text[digits..]);
        spans.push(digits - sign..at);
    }
    spans
}

/// Line `line` up to its first `;`.
fn before_comment<'a>(doc: &Doc<'a>, line: u32) -> &'a str {
    doc.line(line).split(';').next().unwrap_or_default()
}

/// Where the type `keyword` of a definition ends on `line`.
fn keyword_end(doc: &Doc, line: u32, keyword: &str) -> Option<usize> {
    instrument_header_at(doc, line)
        .filter(|header| header.keyword_line == line)
        .or_else(|| instrument_header_for_keyword_line(doc, line))
        .filter(|header| header.is(keyword))
        .map(|header| header.keyword_end())
}

/// The line of the `@N` whose `keyword` definition goes on at `line`.
fn definition_above(doc: &Doc, line: u32, keyword: &str) -> Option<u32> {
    let start = (0..line).rev().find(|&index| {
        let text = doc.line(index);
        text.trim_start().starts_with(['@', '#']) || parse_leading_track_selector(text).is_some()
    })?;
    let header = instrument_header_at(doc, start)?;
    header.is(keyword).then_some(start)
}

fn fm_hit(doc: &Doc, line: u32, column: usize) -> Option<Hit> {
    let row = before_comment(doc, line);
    let mut operator = None;
    let (spans, keys): (_, &[&str]) = if let Some(start) = keyword_end(doc, line, "fm") {
        let mut spans = numbers(row);
        spans.retain(|span| span.start >= start);
        (spans, &["ALG", "FB"])
    } else {
        let is_row =
            |ch: char| ch.is_ascii_whitespace() || ch.is_ascii_digit() || "+-,".contains(ch);
        let start = definition_above(doc, line, "fm").filter(|_| row.chars().all(is_row))?;
        let count = |line| numbers(before_comment(doc, line)).len();
        let keys: &[&str] = match count(line) {
            1 => &["TRS"],
            2 => &["ALG", "FB"],
            10 => {
                operator = Some((start + 1..=line).filter(|&row| count(row) == 10).count());
                &["AR", "DR", "SR", "RR", "SL", "TL", "KS", "ML", "DT", "SSG"]
            }
            _ => return None,
        };
        (numbers(row), keys)
    };
    let index = parameter_at(row, &spans, column, keys.len())?;
    let entry = find_entry(&all_docs().fm_params, keys[index])?;
    let hit = Hit::entry("fm_params", entry, spans[index].clone());
    Some(match operator {
        Some(operator) => Hit {
            source: hit.source,
            ..Hit::new(
                &format!("OP{operator} {}", entry.label),
                &entry.doc,
                hit.span,
            )
        },
        None => hit,
    })
}

fn two_op_hit(doc: &Doc, line: u32, column: usize) -> Option<Hit> {
    let start = keyword_end(doc, line, "2op")?;
    let row = before_comment(doc, line);
    let mut spans = numbers(row);
    spans.retain(|span| span.start >= start);
    let params = &all_docs().two_op_params;
    let index = parameter_at(row, &spans, column, params.len())?;
    Some(Hit::entry(
        "two_op_params",
        &params[index],
        spans[index].clone(),
    ))
}

/// The index of the number at `column` when it is one of the first `count`
/// and `row` has that many.
fn parameter_at(row: &str, spans: &[Range<usize>], column: usize, count: usize) -> Option<usize> {
    if column >= row.len() || spans.len() < count {
        return None;
    }
    let touches = |span: &Range<usize>| (span.start..=span.end).contains(&column);
    spans[..count].iter().position(touches)
}

fn psg_hit(doc: &Doc, line: u32, column: usize) -> Option<Hit> {
    let row = before_comment(doc, line);
    let start = keyword_end(doc, line, "psg");
    let continues = || {
        let text = doc.line(line);
        !text.trim_start().starts_with('@')
            && parse_leading_track_selector(text).is_none()
            && definition_above(doc, line, "psg").is_some()
    };
    if column >= row.len() || start.map_or(!continues(), |start| column < start) {
        return None;
    }

    let (token, start, end) = whitespace_token_at(doc.line(line), column)?;
    let (values, length) = match token.split_once(':') {
        Some((values, length)) => (values, Some(length)),
        None => (token, None),
    };
    let key = match (values, length) {
        ("|" | "/", None) => token,
        (_, Some(length)) if !is_number(length) => "other",
        ("l", Some(_)) => "l:<length>",
        _ => match (values.split_once('>'), length) {
            (Some((from, to)), _) if is_number(from) && is_number(to) => "<value>><value>",
            (None, Some(_)) if is_number(values) => "<value>:<length>",
            (None, None) if is_number(values) => "<value>",
            _ => "other",
        },
    };
    let entry = find_entry(&all_docs().psg_values, key)?;
    Some(Hit::new(&entry.label, &entry.doc, start..end))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hovered text and the docs entry shown for it; the label when it
    /// is not in the docs.
    fn hover(text: &str, line: u32, column: u32) -> Option<(String, String)> {
        let info = hover_at(text, line, column)?;
        let content: Vec<u16> = Doc::new(text).line(line).encode_utf16().collect();
        let hovered = &content[info.start as usize..info.end as usize];
        let label = info.markdown.lines().next()?.to_string();
        let shown = info.table.zip(info.key);
        let shown = shown.map_or(label, |(table, key)| format!("{table} {key}"));
        Some((String::from_utf16(hovered).unwrap(), shown))
    }

    #[test]
    fn hovers_cover_the_whole_construct() {
        for (text, column, hovered, shown) in [
            (
                "#platform mdsdrv",
                2,
                "#platform",
                "meta_keywords #platform",
            ),
            ("#platform mdsdrv", 12, "mdsdrv", "platform_values mdsdrv"),
            ("#timesig 4/4", 10, "4/4", "timesig_values 4/4"),
            ("@1 fm", 0, "@1", "at_meta @<num>"),
            ("@1 fm", 3, "fm", "instrument_types fm"),
            ("@1 fm 3 4", 6, "3", "fm_params ALG"),
            ("@1 2op 1 2 3 4 5 0", 9, "2", "two_op_params ML1"),
            (
                "@1 pcm \"a b.wav\"",
                11,
                "\"a b.wav\"",
                "**PCM sample path**",
            ),
            (
                "@1 pcm \"a\" rate=8000",
                13,
                "rate=8000",
                "rate_offset rate=",
            ),
            ("AB c", 1, "AB", "tracks letters"),
            ("*33 d f", 1, "*33", "tracks numeric"),
            ("A *32 *33 | c", 7, "*33", "tracks numeric"),
            ("A o4", 3, "o4", "commands o"),
            ("A V-8 c", 4, "V-8", "commands V"),
            ("A c+4..d", 4, "c+4..", "commands notes"),
            ("A c:12d", 5, "c:12", "commands notes"),
            ("A c@M1d", 4, "@M1", "at_meta @M<num>"),
            ("A _{+fc} c", 2, "_{+fc}", "commands _{"),
            ("A _{+fc} c", 7, "_{+fc}", "commands _{"),
            ("A __-12", 4, "__-12", "commands __"),
            ("A \\=2,5", 5, "\\=2,5", "commands \\="),
            ("A [c]2", 2, "[", "commands ["),
            ("A {a/b}", 4, "/", "commands /"),
            ("A 'lfo 0 5'", 8, "'lfo 0 5'", "platform_commands lfo"),
            ("A 'あ' @1 c", 8, "@1", "at_meta @<num>"),
        ] {
            let expected = Some((hovered.to_string(), shown.to_string()));
            let column = text[..column].encode_utf16().count() as u32;
            assert_eq!(hover(text, 0, column), expected, "{text}");
        }
    }

    #[test]
    fn other_text_has_no_hover() {
        for (text, column) in [
            ("#timesig 7/8", 10),
            ("#title a/b [c]", 11),
            ("A c ; o4", 7),
            ("A E5 c", 2),
            ("A @E1", 3),
        ] {
            assert_eq!(hover(text, 0, column), None, "{text}");
        }
    }

    #[test]
    fn a_signed_number_shows_the_relative_command() {
        let label = |text| hover_at(text, 0, 2).unwrap().markdown;
        assert!(label("A V8").starts_with("`V<0..127>`\n\n"));
        assert!(label("A V+8").starts_with("`V<-128..+127>`\n\n"));
    }

    #[test]
    fn fm_rows_name_their_operator() {
        let row = " 31 0 19 5 0 23 0 0 0 0\n";
        let text = format!("@1\n; comment\n FM\n 3 4\n{row}{row} -12\n");
        let label = |line, column| hover(&text, line, column).unwrap().1;
        assert_eq!(label(3, 3), "fm_params FB");
        assert_eq!(label(6, 1), "fm_params TRS");
        let second_operator = hover_at(&text, 5, 1).unwrap().markdown;
        assert_eq!(second_operator, "`OP2 Attack Rate (0..31)`");
    }

    #[test]
    fn psg_values_are_named_by_their_form() {
        let text = "@1 PSG 15 9>0:7 | 5:2\n l:2 / 3 x";
        for (line, column, hovered, label) in [
            (0, 7, "15", "volume"),
            (0, 11, "9>0:7", "slide"),
            (0, 16, "|", "loop position"),
            (0, 18, "5:2", "hold"),
            (1, 1, "l:2", "default step length"),
            (1, 5, "/", "sustain position"),
        ] {
            let expected = (hovered.to_string(), format!("`PSG envelope {label}`"));
            assert_eq!(hover(text, line, column), Some(expected));
        }
        assert_eq!(hover(text, 1, 9).unwrap().1, "`PSG envelope`");
        assert_eq!(hover(text, 0, 0).unwrap().1, "at_meta @<num>");
    }
}

//! Completion in two steps: [`completion_plan`] either answers or names the
//! data it needs, and [`completion_resolve`] answers with that data.

mod fm;
mod notes;
mod types;

use std::collections::HashSet;

pub use types::{
    ArpeggioPattern, ChordStackMode, CompletionPlan, CompletionSettings, CoreCommand,
    CoreCompletionList, CoreItem, CoreItemKind, CursorTickData, DataPayload, DataRequest,
    FmPatchData, InsertFormat, InsertSpec,
};

use crate::doc::{Doc, EditRange, Pos};
use crate::docs::{all_docs, DocEntry};
use crate::fill_measure::{fill_measure_edit, fill_measure_plan};
use crate::instrument::parse_at_number;
use crate::text_scan::{
    is_at_number, is_in_comment, is_in_key_sig, split_outside_double_quotes, strip_keyword,
};
use crate::track_selector::parse_leading_track_selector;

/// Completes at `pos`, or asks for what the host has to provide.
pub fn completion_plan(text: &str, pos: Pos, settings: &CompletionSettings) -> CompletionPlan {
    let request = match context(text, &Cursor::new(text, pos), settings) {
        Context::Done(list) => return CompletionPlan::Done(list),
        Context::MeasureFill => DataRequest::CursorTick,
        Context::PcmPath => DataRequest::PcmPaths,
        Context::PcmFile { .. } => DataRequest::PcmFiles,
        Context::FmPatch { fragment, .. } => DataRequest::FmPatches { fragment },
    };
    CompletionPlan::NeedsData(request)
}

/// Completes at `pos` with the data the plan asked for. Data of another
/// kind gives an empty list.
pub fn completion_resolve(
    text: &str,
    pos: Pos,
    settings: &CompletionSettings,
    data: DataPayload,
) -> CoreCompletionList {
    let cursor = Cursor::new(text, pos);
    let items = match (context(text, &cursor, settings), data) {
        (Context::Done(list), _) => return list,
        (Context::MeasureFill, DataPayload::CursorTick(Some(timing))) => {
            measure_fill(text, &cursor, timing)
        }
        (Context::PcmPath, DataPayload::PcmPaths(paths)) => pcm_paths(&cursor, paths),
        (Context::PcmFile { start }, DataPayload::PcmFiles(paths)) => {
            pcm_files(&cursor, start, paths)
        }
        (Context::FmPatch { start, fragment }, DataPayload::FmPatches(patches)) => fm::items(
            &cursor,
            start,
            fragment.as_deref(),
            settings.fm_picker_hierarchy,
            &patches,
        ),
        _ => Vec::new(),
    };
    items.into()
}

/// The cursor and its line. Columns are byte offsets.
struct Cursor<'a> {
    doc: Doc<'a>,
    line_index: u32,
    line: &'a str,
    column: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str, pos: Pos) -> Self {
        let doc = Doc::new(text);
        Self {
            line_index: pos.line,
            line: doc.line(pos.line),
            column: doc.column(pos),
            doc,
        }
    }

    fn before(&self) -> &'a str {
        &self.line[..self.column]
    }

    fn after(&self) -> &'a str {
        &self.line[self.column..]
    }

    /// From column `start` to the cursor.
    fn range_from(&self, start: usize) -> EditRange {
        self.doc.range(self.line_index, start, self.column)
    }

    /// From column `start` to the end of the line.
    fn range_to_end(&self, start: usize) -> EditRange {
        self.doc.range(self.line_index, start, self.line.len())
    }

    /// The `[A-Za-z0-9_]` run before the cursor.
    fn word_range(&self) -> EditRange {
        self.range_after(|ch| !ch.is_ascii_alphanumeric() && ch != '_')
    }

    /// From after the last character before the cursor that `is_boundary`.
    fn range_after(&self, is_boundary: fn(char) -> bool) -> EditRange {
        self.range_from(self.before().trim_end_matches(|ch| !is_boundary(ch)).len())
    }
}

enum Context {
    Done(CoreCompletionList),
    /// After a typed `|`.
    MeasureFill,
    /// In the open quote of a `pcm` definition.
    PcmPath,
    /// `start` is the end of the type keyword.
    PcmFile {
        start: usize,
    },
    /// `start` is the end of the type keyword.
    FmPatch {
        start: usize,
        fragment: Option<String>,
    },
}

/// The first context that applies. The order matters: `rate=` comes before
/// the instrument files, and notes come before the plain commands.
fn context(text: &str, cursor: &Cursor, settings: &CompletionSettings) -> Context {
    let empty = || Context::Done(CoreCompletionList::default());
    let (line, column, prefix) = (cursor.line, cursor.column, cursor.before());
    let trimmed = prefix.trim_start();

    if cursor.line_index >= cursor.doc.line_count()
        || is_in_comment(line, column)
        || is_in_key_sig(line, column)
        || parse_leading_track_selector(line).is_some_and(|selector| column <= selector.end)
    {
        return empty();
    }
    if prefix.ends_with('|') {
        let bar = cursor.range_from(column - 1).start.character;
        return match fill_measure_plan(text, cursor.line_index, bar) {
            Some(_) => Context::MeasureFill,
            None => empty(),
        };
    }
    if is_in_platform_command(prefix) {
        let range = cursor.range_after(|ch| ch == '\'' || ch.is_whitespace());
        let entries = all_docs().platform_commands.iter();
        let entries = entries.filter(|entry| !entry.key.starts_with('_'));
        return Context::Done(table(entries, CoreItemKind::Function, range).into());
    }
    if is_in_pcm_path(prefix) {
        return Context::PcmPath;
    }
    if let Some(values) = meta_values(trimmed) {
        let range = cursor.range_after(char::is_whitespace);
        return Context::Done(table(values, CoreItemKind::Value, range).into());
    }
    if let Some(keyword) = trimmed.strip_prefix('#') {
        if keyword.contains(|ch: char| ch == '#' || ch.is_whitespace()) {
            return empty();
        }
        return Context::Done(meta_keywords(cursor.range_from(column - keyword.len())).into());
    }
    if is_after_pcm_file(trimmed) {
        let items = table(
            &all_docs().rate_offset,
            CoreItemKind::Property,
            cursor.word_range(),
        );
        return Context::Done(items.into());
    }
    if let Some(start) = instrument_keyword_end(prefix, "fm") {
        let typed = prefix[start..].trim_start();
        let file = typed.rfind('/').filter(|_| settings.fm_picker_hierarchy);
        return Context::FmPatch {
            start,
            fragment: file.map(|slash| typed[..slash].to_string()),
        };
    }
    if let Some(start) = instrument_keyword_end(prefix, "pcm") {
        return Context::PcmFile { start };
    }
    if is_instrument_type(prefix) {
        return Context::Done(CoreCompletionList {
            items: instrument_types(cursor.word_range()),
            is_incomplete: true,
        });
    }
    if let Some(name) = trimmed.strip_prefix('@') {
        if name.contains(|ch: char| ch.is_whitespace() || ch.is_ascii_digit()) {
            return empty();
        }
        let docs = all_docs();
        let labels = docs.at_meta_completion_labels.iter();
        let entries =
            labels.filter_map(|label| docs.at_meta.iter().find(|entry| entry.label == *label));
        let range = cursor.range_after(|ch| ch == '@');
        return Context::Done(table(entries, CoreItemKind::Struct, range).into());
    }
    if let Some(items) = notes::chords(cursor, settings) {
        return Context::Done(items.into());
    }
    if let Some(items) = notes::arpeggios(cursor, settings) {
        return Context::Done(items.into());
    }
    if is_at_note(cursor) {
        return empty();
    }
    let range = cursor.word_range();
    Context::Done(CoreCompletionList {
        items: table(&all_docs().commands, CoreItemKind::Function, range),
        is_incomplete: true,
    })
}

/// Whether the text ends inside `'...'`.
fn is_in_platform_command(prefix: &str) -> bool {
    let mut quote = None;
    for ch in prefix.chars().filter(|ch| matches!(ch, '"' | '\'')) {
        match quote {
            None => quote = Some(ch),
            Some(open) if open == ch => quote = None,
            Some(_) => {}
        }
    }
    quote == Some('\'')
}

fn is_in_pcm_path(prefix: &str) -> bool {
    prefix.matches('"').count() % 2 == 1
        && prefix
            .split_whitespace()
            .any(|token| token.eq_ignore_ascii_case("pcm"))
}

/// The values of the `#keyword` the text starts with.
fn meta_values(text: &str) -> Option<&'static [DocEntry]> {
    let keyword = &text[..text.find(char::is_whitespace)?];
    Some(match keyword {
        "#platform" => &all_docs().platform_values,
        "#option" => &all_docs().option_values,
        "#timesig" => &all_docs().timesig_values,
        "#group" => &all_docs().group_values,
        _ => return None,
    })
}

/// Whether the text is `@N pcm "..."` with a space after it.
fn is_after_pcm_file(text: &str) -> bool {
    let tokens: Vec<&str> = split_outside_double_quotes(text).collect();
    text.ends_with(char::is_whitespace)
        && matches!(tokens[..], [number, keyword, file, ..]
            if is_at_number(number)
                && keyword.eq_ignore_ascii_case("pcm")
                && file.starts_with('"'))
}

/// The end of the type `keyword` after a leading `@N`.
fn instrument_keyword_end(prefix: &str, keyword: &str) -> Option<usize> {
    let (_, number_end) = parse_at_number(prefix)?;
    let after_number = &prefix[number_end..];
    let rest = strip_keyword(after_number.trim_start(), keyword)?;
    let is_word = |rest: &str| rest.is_empty() || rest.starts_with(char::is_whitespace);
    (is_word(after_number) && is_word(rest)).then(|| prefix.len() - rest.len())
}

/// Whether the text ends in the start of a type after `@N `.
fn is_instrument_type(prefix: &str) -> bool {
    let after_number = parse_at_number(prefix).map(|(_, end)| &prefix[end..]);
    after_number
        .and_then(|rest| rest.strip_prefix(' '))
        .is_some_and(|rest| {
            let typed = rest.trim_start();
            all_docs()
                .instrument_types
                .iter()
                .any(|entry| entry.key.starts_with(typed))
        })
}

/// Whether the cursor is in or right after a note or a rest.
fn is_at_note(cursor: &Cursor) -> bool {
    let word_end = cursor.after().find(char::is_whitespace);
    let end = word_end.map_or(cursor.line.len(), |end| cursor.column + end);
    let word_start = cursor
        .before()
        .rfind(char::is_whitespace)
        .map_or(0, |space| cursor.line.ceil_char_boundary(space + 1));
    let word = &cursor.line[word_start..end];
    strip_note(cursor.before()).is_some()
        || strip_note(word) == Some("")
        || strip_length(word) == Some("r")
}

/// Strips a note with its accidental and length from the end of `text`.
fn strip_note(text: &str) -> Option<&str> {
    let note = strip_length(text)?;
    let letter = note.strip_suffix(['+', '-', '=']).unwrap_or(note);
    letter.strip_suffix(|ch| matches!(ch, 'a'..='h'))
}

/// Strips a length such as `4`, `:12` or `8..` from the end of `text`.
/// `None` when it has more than three dots.
fn strip_length(text: &str) -> Option<&str> {
    let undotted = text.trim_end_matches('.');
    let number = undotted.trim_end_matches(|ch: char| ch.is_ascii_digit());
    (text.len() - undotted.len() <= 3).then(|| number.strip_suffix(':').unwrap_or(number))
}

fn table<'a>(
    entries: impl IntoIterator<Item = &'a DocEntry>,
    kind: CoreItemKind,
    range: EditRange,
) -> Vec<CoreItem> {
    let entries = entries.into_iter().enumerate();
    entries
        .map(|(index, entry)| {
            let mut item = CoreItem::new(&entry.label, kind, &entry.insert, range);
            if entry.insert.contains('$') {
                item.insert.format = InsertFormat::Snippet;
            }
            item.detail = Some(entry.detail.to_string());
            item.documentation = (!entry.doc.is_empty()).then(|| entry.doc.to_string());
            item.filter_text = Some(entry.key.to_string());
            item.sort_text = Some(format!("{index:03}"));
            item
        })
        .collect()
}

/// Makes the items of `labels` open the suggestions again.
fn trigger_suggest(items: &mut [CoreItem], labels: &[&str]) {
    for item in items {
        if labels.contains(&item.label.as_str()) {
            item.command = Some(CoreCommand::TriggerSuggest);
        }
    }
}

/// `range` starts after the `#`.
fn meta_keywords(range: EditRange) -> Vec<CoreItem> {
    let docs = all_docs();
    let mut items = table(&docs.meta_keywords, CoreItemKind::Keyword, range);
    for (item, entry) in items.iter_mut().zip(&docs.meta_keywords) {
        item.insert.text = entry.key.trim_start_matches('#').to_string();
    }
    trigger_suggest(&mut items, docs.meta_keywords_trigger_suggest);
    items
}

fn instrument_types(range: EditRange) -> Vec<CoreItem> {
    let docs = all_docs();
    let mut items = table(&docs.instrument_types, CoreItemKind::TypeParameter, range);
    trigger_suggest(&mut items, docs.instrument_types_trigger_suggest);
    items
}

/// The fill replaces the typed `|`.
fn measure_fill(text: &str, cursor: &Cursor, timing: CursorTickData) -> Vec<CoreItem> {
    let range = cursor.range_from(cursor.column - 1);
    let bar = range.start.character;
    let fill = fill_measure_edit(text, cursor.line_index, bar, timing.tick, timing.ppqn);
    fill.filter(|fill| !fill.rests.is_empty())
        .map(|fill| {
            let fill = fill.edit.new_text;
            let label = format!("Fill measure ({fill})");
            CoreItem {
                sort_text: Some("0".to_string()),
                ..CoreItem::new(label, CoreItemKind::Snippet, fill, range)
            }
        })
        .into_iter()
        .collect()
}

fn pcm_paths(cursor: &Cursor, paths: Vec<String>) -> Vec<CoreItem> {
    let range = cursor.range_after(|ch| ch == '"');
    let typed = &cursor.before()[cursor.before().rfind('"').map_or(0, |quote| quote + 1)..];
    let close = if cursor.after().starts_with('"') {
        ""
    } else {
        "\""
    };
    unique(paths)
        .filter(|path| path.starts_with(typed))
        .map(|path| path_item(&path, format!("{path}{close}"), range))
        .collect()
}

fn pcm_files(cursor: &Cursor, start: usize, paths: Vec<String>) -> Vec<CoreItem> {
    let range = cursor.range_to_end(start);
    let mut items: Vec<CoreItem> = unique(paths)
        .map(|path| CoreItem {
            detail: Some(kind_of_file(&path, "sample")),
            ..path_item(&path, format!(" \"{path}\""), range)
        })
        .collect();
    if items.is_empty() {
        let label = "PCM files (.wav) are suggested when present.";
        let current = &cursor.line[start..];
        let filter = if current.is_empty() { "pcm" } else { current };
        items.push(CoreItem {
            detail: Some("Import a PCM file to see path suggestions here.".to_string()),
            filter_text: Some(filter.to_string()),
            sort_text: Some("zzzz".to_string()),
            ..CoreItem::new(label, CoreItemKind::Text, current, range)
        });
    }
    items
}

fn unique(paths: Vec<String>) -> impl Iterator<Item = String> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(move |path| seen.insert(path.clone()))
}

fn path_item(path: &str, text: String, range: EditRange) -> CoreItem {
    CoreItem {
        filter_text: Some(path.to_string()),
        sort_text: Some(path.to_string()),
        ..CoreItem::new(path, CoreItemKind::File, text, range)
    }
}

/// `what` with the file extension before it: `WAV sample`.
fn kind_of_file(path: &str, what: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((_, extension)) if !extension.is_empty() => {
            format!("{} {what}", extension.to_ascii_uppercase())
        }
        _ => what.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the plan is with the cursor at the end of `text`: the request,
    /// or the first item, the number of items and what they replace.
    fn plan(text: &str) -> String {
        let last = text.rsplit('\n').next().unwrap();
        let pos = Pos {
            line: text.matches('\n').count() as u32,
            character: last.encode_utf16().count() as u32,
        };
        match completion_plan(text, pos, &CompletionSettings::default()) {
            CompletionPlan::NeedsData(request) => format!("{request:?}"),
            CompletionPlan::Done(list) => match list.items.first() {
                None => "nothing".to_string(),
                Some(item) => {
                    let doc = Doc::new(text);
                    let replaced = &last[doc.column(item.edit_range.start)..];
                    format!("{}/{} {replaced:?}", item.label, list.items.len())
                }
            },
        }
    }

    #[test]
    fn the_first_context_that_applies_wins() {
        for (text, expected) in [
            // Nothing completes in comments, key signatures and selectors.
            ("A c ; r", "nothing"),
            ("A _{+", "nothing"),
            ("AB", "nothing"),
            // Notes and rests are no commands.
            ("A c", "nothing"),
            ("A o4 b-4..", "nothing"),
            ("A c:12", "nothing"),
            ("A r8.", "nothing"),
            ("A r8....", "cdefgabh/37 \"\""),
            ("A o4 l", "cdefgabh/37 \"l\""),
            ("A あ l", "cdefgabh/37 \"l\""),
            // Values follow their own keyword only.
            ("#pl", "#title/13 \"pl\""),
            ("  #", "#title/13 \"\""),
            ("#platform ", "megadrive/2 \"\""),
            ("#platform mdsdrv x", "megadrive/2 \"x\""),
            ("#platforms ", "nothing"),
            ("#title a", "nothing"),
            ("##", "nothing"),
            // Instruments.
            ("@", "@<num>/2 \"\""),
            ("@M", "@<num>/2 \"M\""),
            ("@M1", "nothing"),
            ("@1 ", "pcm/4 \"\""),
            ("@1 p", "pcm/4 \"p\""),
            ("@1 fmx", "nothing"),
            ("@1\tp", "nothing"),
            ("@1 fm", "FmPatches { fragment: None }"),
            ("@1 FM a/b", "FmPatches { fragment: None }"),
            ("@1 pcm", "PcmFiles"),
            ("@1 pcm \"a", "PcmPaths"),
            ("@1 pcm \"a b.wav\"", "PcmFiles"),
            ("@1 pcm \"a b.wav\" ", "rate=<num>/2 \"\""),
            ("@1 PCM \"a.wav\" ", "rate=<num>/2 \"\""),
            ("@1 pcm \"a.wav\" rate=1 ", "rate=<num>/2 \"\""),
            ("@1 pcm \"a.wav\" r", "PcmFiles"),
            // Platform commands, in single quotes only.
            ("A 'tl1 1 p", "fm3 <mask>/37 \"p\""),
            ("A \"it's\" l", "cdefgabh/37 \"l\""),
            // A chord needs a brace, a root and a track line.
            ("A {c", "C5/23 \"c\""),
            ("ABC {b-", "Chord (3 notes)/7 \"b-\""),
            ("A _{c", "nothing"),
            ("@1 psg\n{c", "nothing"),
            // A measure is filled in tracks only.
            ("A c4 |", "CursorTick"),
            ("@1 psg 15 |", "nothing"),
        ] {
            assert_eq!(plan(text), expected, "{text:?}");
        }
    }

    #[test]
    fn a_line_past_the_end_completes_nothing() {
        let pos = Pos {
            line: 5,
            character: 0,
        };
        let plan = completion_plan("A c", pos, &CompletionSettings::default());
        assert_eq!(plan, CompletionPlan::Done(CoreCompletionList::default()));
    }

    #[test]
    fn data_of_another_kind_completes_nothing() {
        let pos = Pos {
            line: 0,
            character: 6,
        };
        let settings = CompletionSettings::default();
        let paths = || vec!["a.wav".to_string()];
        let resolve = |data| {
            completion_resolve("@1 pcm", pos, &settings, data)
                .items
                .len()
        };
        assert_eq!(resolve(DataPayload::PcmFiles(paths())), 1);
        assert_eq!(resolve(DataPayload::PcmPaths(paths())), 0);
        assert_eq!(resolve(DataPayload::CursorTick(None)), 0);
    }
}

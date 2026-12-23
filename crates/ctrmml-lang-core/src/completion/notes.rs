//! Chords after `{c` and arpeggios after a note.

use super::{ChordStackMode, CompletionSettings, CoreItem, CoreItemKind, Cursor};
use crate::chord::{
    render_arpeggio, render_chord, Chord, Root, Stack, DIATONIC_CHORDS, DYADS, NAMED_CHORDS,
};
use crate::doc::EditRange;
use crate::instrument::{find_block_at, InstrumentType};
use crate::key_sig::scan_key_sig_at;
use crate::octave_scan::scan_channel_context_at;
use crate::text_scan::is_in_key_sig;
use crate::track_selector::find_enclosing_track_selector;

/// Chords for as many notes as the track line has channels, or of every size
/// when that is not 2, 3 or 4. `None` when the cursor is not after `{` and a
/// root.
pub(super) fn chords(cursor: &Cursor, settings: &CompletionSettings) -> Option<Vec<CoreItem>> {
    let (before, root) = split_root(cursor.before())?;
    if !before.ends_with('{') || before.ends_with("_{") {
        return None;
    }
    let (doc, line) = (&cursor.doc, cursor.line_index);
    let is_in_block = |ty| find_block_at(doc, line, ty).is_some();
    if is_in_key_sig(cursor.line, before.len())
        || is_in_block(InstrumentType::Fm)
        || is_in_block(InstrumentType::Psg)
    {
        return Some(Vec::new());
    }

    let selector = find_enclosing_track_selector(doc, line);
    let channels = selector.map_or(0, |(selector, _)| selector.spans.len());
    let fits = |size: usize| size == channels || !matches!(channels, 2..=4);
    let key_sig = scan_key_sig_at(doc, line + 1, cursor.column as u32 + 1);
    let column = before.len() as u32;
    let context = scan_channel_context_at(doc, line + 1, column, channels.max(3), None);

    let (close, after) = match cursor.after().strip_prefix('}') {
        Some(after) => ("", after.trim_start()),
        None => ("}", cursor.after().trim_start()),
    };
    let stack = Stack {
        octaves: &context.octaves,
        restore: !after.is_empty() && !after.starts_with(';'),
    };
    let stack = (settings.chord_stack_mode == ChordStackMode::StackUp).then_some(&stack);

    let range = cursor.range_from(before.len());
    let typed = root_name(root);
    let mut items = Vec::new();
    let mut push = |label: Option<String>, suffix: &str, chord, size, detail: Option<String>| {
        if fits(size) {
            let notes = render_chord(root, chord, &key_sig, stack);
            let detail = detail.unwrap_or_else(|| format!("{typed}: {notes}"));
            let mut item = item(
                root,
                label,
                suffix,
                format!("{notes}{close}"),
                detail,
                range,
            );
            item.documentation = Some(format!(
                "Inserts the ctrmml branch expression `{notes}` for this chord."
            ));
            item.preselect = suffix.is_empty() || (channels == 2 && suffix == "5");
            items.push(item);
        }
    };
    for (steps, detail) in DYADS {
        let interval = (steps[1] + 1).to_string();
        let detail = format!("2-note dyad · {detail}");
        push(None, &interval, Chord::Diatonic(steps), 2, Some(detail));
    }
    for steps in DIATONIC_CHORDS {
        let size = steps.len();
        let label = format!("Chord ({size} notes)");
        push(Some(label), "", Chord::Diatonic(steps), size, None);
    }
    for named in NAMED_CHORDS {
        let size = named.tones.len();
        if !named.suffix.is_empty() {
            let detail = format!("{size}-note chord · {}", named.detail);
            push(
                None,
                named.suffix,
                Chord::Named(named.tones),
                size,
                Some(detail),
            );
        }
    }
    Some(numbered(items))
}

/// Arpeggios from the note before the cursor. `None` in `{...}`, where notes
/// belong to one channel each.
pub(super) fn arpeggios(cursor: &Cursor, settings: &CompletionSettings) -> Option<Vec<CoreItem>> {
    let (before, root) = split_root(cursor.before())?;
    if !settings.arpeggio_enabled || root.letter == 'h' || is_in_braces(before) {
        return None;
    }
    let key_sig = scan_key_sig_at(&cursor.doc, cursor.line_index + 1, cursor.column as u32 + 1);
    let pattern = settings.arpeggio_pattern;
    let range = cursor.range_from(before.len());
    let typed = root_name(root);
    let render = |chord| render_arpeggio(root, chord, &key_sig, pattern);
    let item = |label, suffix, notes: String, detail| CoreItem {
        documentation: Some(format!(
            "Inserts the ctrmml note sequence `{notes}` for this arpeggio."
        )),
        ..item(root, label, suffix, notes, detail, range)
    };

    let mut items = Vec::new();
    for steps in DIATONIC_CHORDS {
        let notes = render(Chord::Diatonic(steps));
        let label = format!("Arpeggio ({} notes)", steps.len());
        let detail = format!("{typed}: {notes} · {}", pattern.name());
        items.push(CoreItem {
            preselect: items.is_empty(),
            ..item(Some(label), "", notes, detail)
        });
    }
    for named in NAMED_CHORDS {
        let notes = render(Chord::Named(named.tones));
        let (size, name) = (named.tones.len(), pattern.name());
        let detail = format!("{size}-note arpeggio · {} · {name}", named.detail);
        items.push(item(None, named.suffix, notes, detail));
    }
    Some(numbered(items))
}

/// Splits a note letter and its accidental from the end of `text`.
fn split_root(text: &str) -> Option<(&str, Root)> {
    let accidental = text.chars().next_back();
    let accidental = accidental.filter(|ch| matches!(ch, '+' | '-' | '='));
    let note = &text[..text.len() - accidental.map_or(0, char::len_utf8)];
    let letter = note.chars().next_back()?.to_ascii_lowercase();
    let root = Root { letter, accidental };
    matches!(letter, 'a'..='h').then(|| (&note[..note.len() - 1], root))
}

/// Whether `text` ends inside `{...}`.
fn is_in_braces(text: &str) -> bool {
    let mut closed = 0;
    for ch in text.chars().rev() {
        match ch {
            '}' => closed += 1,
            '{' if closed == 0 => return true,
            '{' => closed -= 1,
            _ => {}
        }
    }
    false
}

/// `C+` for `c+`.
fn root_name(root: Root) -> String {
    let letter = root.letter.to_ascii_uppercase();
    letter.to_string() + &root.accidental.map(String::from).unwrap_or_default()
}

/// The label defaults to the root letter and `suffix`.
fn item(
    root: Root,
    label: Option<String>,
    suffix: &str,
    notes: String,
    detail: String,
    range: EditRange,
) -> CoreItem {
    let letter = root.letter.to_ascii_uppercase();
    let label = label.unwrap_or_else(|| format!("{letter}{suffix}"));
    CoreItem {
        detail: Some(detail),
        filter_text: Some(root_name(root) + suffix),
        ..CoreItem::new(label, CoreItemKind::Snippet, notes, range)
    }
}

/// Keeps the list in this order.
fn numbered(mut items: Vec<CoreItem>) -> Vec<CoreItem> {
    for (index, item) in items.iter_mut().enumerate() {
        item.sort_text = Some(format!("{index:03}"));
    }
    items
}

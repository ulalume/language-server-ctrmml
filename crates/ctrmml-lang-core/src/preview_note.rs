//! The settings at the cursor, and the note entered there.

use serde::Serialize;

use crate::doc::{Doc, Pos};
use crate::lexer::Command;
use crate::note_song::Voice;
use crate::track_selector::track_at;
use crate::tracks::Tracks;

/// What the commands before the cursor set for its track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct CursorContext {
    /// The line of the track selector.
    pub track_line: u32,
    /// The selected track ids: `A` is 0, `*32` is 32.
    pub tracks: Vec<u32>,
    /// The index in `tracks` of the branch the cursor is in.
    pub active_channel: Option<u32>,
    /// The octaves of `tracks`, as `o` has them. The other settings are
    /// those of the active or else the first track.
    pub octaves: Vec<i32>,
    /// The accidentals of `c d e f g a b`.
    pub key_sig: [i8; 7],
    /// Beats per minute.
    pub tempo: u32,
    /// The ticks of a note without a length; a quarter note has 24.
    pub length: u32,
    /// How many of them it sounds.
    pub gate: u32,
    /// `v`, or the attenuation `V` when `fine_volume` is set.
    pub volume: i32,
    pub fine_volume: bool,
    pub drum_mode: bool,
    /// The PSG noise `'mode N'`, 0..=2.
    pub noise_mode: u8,
}

/// The note at the cursor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct PreviewNoteHit {
    /// MIDI pitch. In drum mode the note is a drum instead.
    pub midi: u8,
    /// A song that plays the drum. A macro needs a track that calls it.
    pub drum_song: Option<String>,
    /// UTF-16 columns of the note up to the typed character.
    pub pulse_start: u32,
    pub pulse_end: u32,
    pub context: CursorContext,
}

/// The settings before 0-based `line` and UTF-16 `character`. `None` outside
/// the track lines.
pub fn cursor_context(text: &str, line: u32, character: u32) -> Option<CursorContext> {
    let doc = Doc::new(text);
    let column = doc.column(Pos { line, character });
    context_before(&doc, line, column)
}

fn context_before(doc: &Doc, line: u32, column: usize) -> Option<CursorContext> {
    let (selector, track_line) = track_at(doc, line)?;
    // In the selector itself the cursor is before the first command.
    let start = if line == track_line { selector.end } else { 0 };
    let tracks = Tracks::before(doc, line, column.max(start));
    let state = tracks.current();
    Some(CursorContext {
        track_line,
        active_channel: tracks.branch.map(|branch| branch as u32),
        octaves: tracks.octaves(),
        key_sig: ['c', 'd', 'e', 'f', 'g', 'a', 'b'].map(|letter| state.key_sig.get(letter) as i8),
        tempo: tracks.tempo,
        length: state.length,
        gate: state.gate(),
        volume: state.volume,
        fine_volume: state.fine_volume,
        drum_mode: state.drum_mode,
        noise_mode: state.noise_mode,
        tracks: tracks.selected,
    })
}

/// The note that `typed`, the character at 0-based `line` and UTF-16
/// `character`, is the letter or the accidental of.
pub fn preview_note_at(
    text: &str,
    line: u32,
    character: u32,
    typed: char,
) -> Option<PreviewNoteHit> {
    let doc = Doc::new(text);
    let column = doc.column(Pos { line, character });
    let is_accidental = matches!(typed, '+' | '-' | '=');
    let start = column.checked_sub(is_accidental as usize)?;

    let mut note = None;
    let mut tracks = Tracks::before(&doc, line, 0);
    tracks.read(doc.line(line), |token, tracks| {
        if let Command::Note { letter, accidental } = token.command {
            let is_typed = typed == letter || accidental == Some(typed);
            if token.start == start && is_typed {
                let pitch = tracks.current().pitch(letter, accidental);
                let end = start + 1 + accidental.is_some() as usize;
                note = tracks.active().map(|track| (track, pitch, end));
            }
        }
    });
    let (track, pitch, end) = note?;
    let context = context_before(&doc, line, start)?;
    let drum_song = || {
        let voice = Voice::before(&doc, track, line, start)?;
        let CursorContext { tempo, length, .. } = context;
        let release = length.saturating_sub(context.gate);
        let note = &doc.line(line)[start..end];
        Some(voice.song(&doc, &format!("t{tempo} l:{length} q{release} {note}")))
    };
    let drum_song = context.drum_mode.then(drum_song).flatten();
    let pulse = doc.range(line, start, column + 1);
    Some(PreviewNoteHit {
        midi: pitch.clamp(0, 127) as u8,
        drum_song,
        pulse_start: pulse.start.character,
        pulse_end: pulse.end.character,
        context,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The preview of the character before `|`.
    fn hit(marked: &str) -> Option<PreviewNoteHit> {
        let end = marked.find('|').unwrap();
        let text = marked.replace('|', "");
        let typed = text[..end].chars().next_back().unwrap();
        let line_start = text[..end].rfind('\n').map_or(0, |newline| newline + 1);
        let line = text[..end].matches('\n').count() as u32;
        let column = text[line_start..end].encode_utf16().count() as u32 - 1;
        preview_note_at(&text, line, column, typed)
    }

    fn preview(marked: &str) -> Option<(u8, u32, u32)> {
        hit(marked).map(|hit| (hit.midi, hit.pulse_start, hit.pulse_end))
    }

    #[test]
    fn a_typed_letter_or_accidental_previews_its_note() {
        for (marked, expected) in [
            ("A o4 c|", Some((36, 5, 6))),
            ("A o4 c+|", Some((37, 5, 7))),
            ("A o4 _{+f} f|", Some((42, 11, 12))),
            ("A o4 _{+f} f=|", Some((41, 11, 13))),
            ("A o4 c\n; c\n  d|", Some((38, 2, 3))),
            ("A o2\nB o3\nA c|", Some((12, 2, 3))),
            ("AB o4 {c/>c|}", Some((48, 10, 11))),
            ("A 'あ' c|", Some((60, 6, 7))),
        ] {
            assert_eq!(preview(marked), expected, "{marked}");
        }
    }

    #[test]
    fn other_characters_preview_nothing() {
        for marked in [
            "A r|",
            "A C|",
            "A K+|",
            "A 'c|'",
            "A _{+f|}",
            "A ; c|",
            "#title c|",
            "@1 fm\n  c|",
            "c|",
        ] {
            assert_eq!(preview(marked), None, "{marked}");
        }
    }

    #[test]
    fn a_drum_has_a_song() {
        let song = |marked| hit(marked).unwrap().drum_song;
        assert_eq!(
            song("*32 @1 o4c\nA l8 D32 t90 Q4 c|+4 d").unwrap(),
            "*32 @1 o4c\nA D32 t90 l:12 q6 c+ r1"
        );
        assert_eq!(
            song("*40 D32 c|\nB v9 *40").unwrap(),
            "*40 D32 c\nB v9 D32 t120 l:24 q0 c r1"
        );
        for marked in ["A D32 c D0 c|", "*40 D32 c|", "*40 c|\nB D32 *40"] {
            assert_eq!(song(marked), None, "{marked}");
        }
    }

    #[test]
    fn the_context_is_that_of_the_branch_at_the_cursor() {
        let context = cursor_context("A o2\nABC o4 {>c/ o3 l8 Q4", 1, 20).unwrap();
        assert_eq!((context.track_line, context.tracks), (1, vec![0, 1, 2]));
        assert_eq!(context.active_channel, Some(1));
        assert_eq!(context.octaves, [5, 3, 4]);
        assert_eq!((context.length, context.gate), (12, 6));
        assert_eq!(cursor_context("AB o4", 0, 1).unwrap().tracks, [0, 1]);
        assert_eq!(cursor_context("#title x", 0, 8), None);
    }
}

//! Moves the notes of a selection by one semitone.

use crate::chord::octave_signs;
use crate::doc::{CoreTextEdit, Doc, EditRange};
use crate::key_sig::{natural_semitone, KeySig};
use crate::lexer::Command;
use crate::track_selector::parse_leading_track_selector;
use crate::tracks::Tracks;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

/// Moves the notes in `range` one semitone up or down. Octave signs go where
/// the new notes need them, and what follows keeps its pitch. The edit covers
/// `range` and the rest of a note that it ends in. `None` when the range has
/// no notes.
pub fn transpose_selection(
    text: &str,
    range: EditRange,
    direction: Direction,
) -> Option<CoreTextEdit> {
    let doc = Doc::new(text);
    let (first, last) = (range.start.line, range.end.line);
    let mut tracks = Tracks::before(&doc, first, 0);
    let mut out = Output::default();
    let mut outside_block = 0;
    let mut has_notes = false;
    let mut end = 0;
    for index in first..=last {
        let line = doc.line(index);
        let mut copied = 0;
        if index == first {
            copied = doc.column(range.start);
        } else {
            out.text.push('\n');
        }
        end = line.len();
        if index == last {
            end = doc.column(range.end).max(copied);
        }
        let selector = parse_leading_track_selector(line);
        if selector.is_some_and(|selector| selector.tracks() != tracks.selected) {
            out.settle();
        }

        tracks.read(line, |token, tracks| {
            if token.start < copied || token.start >= end {
                return;
            }
            let state = tracks.current();
            out.text += &line[copied..token.start];
            copied = token.start;
            let position = out.text.len();
            let grace = out.grace.take();
            out.settle_at.get_or_insert(position);
            match token.command {
                Command::Note { letter, accidental } if !state.drum_mode => {
                    let pitch = state.pitch(letter, accidental);
                    let (note, octave) = spell(pitch, &state.key_sig, direction);
                    out.shift_to(octave - state.octave, grace.unwrap_or(position));
                    let length = token.start + 1 + accidental.is_some() as usize;
                    out.text += &note;
                    out.text += &line[length..token.end];
                    out.settle_at = Some(out.text.len());
                    copied = token.end;
                    end = end.max(token.end);
                    has_notes = true;
                }
                Command::OctaveShift(shift) => {
                    out.drift -= shift;
                    copied = token.end;
                }
                Command::Number('o', _) => {
                    copied = token.end.min(end);
                    out.text += &line[token.start..copied];
                    out.settle_at = Some(out.text.len());
                    out.drift = 0;
                }
                Command::Open => {
                    if !line[token.start..end].contains('}') {
                        out.settle();
                    }
                    outside_block = out.drift;
                    out.settle_at = None;
                }
                Command::NextBranch => {
                    out.settle();
                    out.drift = outside_block;
                }
                Command::Close => out.settle(),
                Command::Grace => out.grace = Some(position),
                _ => {}
            }
        });
        out.text += &line[copied..end];
    }
    out.settle();
    has_notes.then(|| CoreTextEdit {
        range: EditRange::new(range.start, doc.range(last, end, end).end),
        new_text: out.text,
    })
}

#[derive(Default)]
struct Output {
    text: String,
    /// How many octaves the text is above the original here.
    drift: i32,
    /// Where signs that end the drift go: after the last note or `o` of the
    /// track or branch.
    settle_at: Option<usize>,
    /// The `~` right before the current command.
    grace: Option<usize>,
}

impl Output {
    fn shift_to(&mut self, drift: i32, position: usize) {
        let signs = octave_signs(drift - self.drift);
        self.text.insert_str(position, &signs);
        self.drift = drift;
    }

    /// Ends a track or branch in the octave of the original.
    fn settle(&mut self) {
        let position = self.settle_at.take().unwrap_or(self.text.len());
        self.shift_to(0, position);
    }
}

/// The note one semitone from `pitch`, and its octave: a letter without an
/// accidental if there is one, then a natural, then `+` for up and `-` for
/// down.
fn spell(pitch: i32, key_sig: &KeySig, direction: Direction) -> (String, i32) {
    let (step, glyph) = match direction {
        Direction::Up => (1, "+"),
        Direction::Down => (-1, "-"),
    };
    let pitch = pitch + step;
    let by_accidental = |accidental: &dyn Fn(char) -> i32, glyph: &str| {
        "cdefgab".chars().find_map(|letter| {
            let above_c = natural_semitone(letter) + accidental(letter);
            let is_same = (pitch - above_c) % 12 == 0;
            is_same.then(|| (format!("{letter}{glyph}"), (pitch - above_c) / 12 + 1))
        })
    };
    by_accidental(&|letter| key_sig.get(letter), "")
        .or_else(|| by_accidental(&|_| 0, "="))
        .or_else(|| by_accidental(&|_| step, glyph))
        .expect("every semitone is a natural or next to one")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `input` with the part in `[...]` transposed.
    fn transpose(input: &str, direction: Direction) -> String {
        let (before, rest) = input.split_once('[').unwrap();
        let (selected, after) = rest.split_once(']').unwrap();
        let text = [before, selected, after].concat();
        let doc = Doc::new(&text);
        let position = |offset: usize| {
            let line = text[..offset].matches('\n').count() as u32;
            let start = text[..offset].rfind('\n').map_or(0, |newline| newline + 1);
            doc.range(line, offset - start, offset - start).start
        };
        let end = before.len() + selected.len();
        let range = EditRange::new(position(before.len()), position(end));
        let Some(edit) = transpose_selection(&text, range, direction) else {
            return text;
        };
        assert_eq!(edit.range.start, range.start);
        let last = doc.line(edit.range.end.line);
        let replaced =
            text.len() - after.len() + doc.column(edit.range.end) - doc.column(range.end);
        assert!(doc.column(edit.range.end) <= last.len());
        [before, &edit.new_text, &text[replaced..]].concat()
    }

    fn up(input: &str) -> String {
        transpose(input, Direction::Up)
    }

    fn down(input: &str) -> String {
        transpose(input, Direction::Down)
    }

    #[test]
    fn notes_move_and_what_follows_keeps_its_pitch() {
        for (input, moved_up, moved_down) in [
            ("A o4 [c e4 a] d", "A o4 c+ f4 a+ d", "A o4 <b >e-4 a- d"),
            ("A o4 [c] d", "A o4 c+ d", "A o4 <b> d"),
            ("A o4 [b4.] d", "A o4 >c4.< d", "A o4 b-4. d"),
            ("A o4 [b]8 d", "A o4 >c8< d", "A o4 b-8 d"),
            ("A o4 [b o3 b] d", "A o4 >c o3 >c< d", "A o4 b- o3 b- d"),
            ("A o4 [b>] c", "A o4 >c c", "A o4 b-> c"),
            ("A o4 [c~b16] d", "A o4 c+>~c16< d", "A o4 <b>~b-16 d"),
            ("A o4 [r8 l4] d", "A o4 r8 l4 d", "A o4 r8 l4 d"),
            ("A o4 [c+]+ d", "A o4 d+ d", "A o4 c+ d"),
        ] {
            assert_eq!(up(input), moved_up);
            assert_eq!(down(input), moved_down);
        }
    }

    #[test]
    fn only_notes_change() {
        for text in [
            "#title Bad face\n",
            "@1 fm\n 3 4\n",
            "; abc\n",
            "B D32 abc\n",
            "A 'fm3 0001' @3 _{+f} k3 'carry' ; c\n",
        ] {
            assert_eq!(up(&format!("[{text}A o4 c]")), format!("{text}A o4 c+"));
        }
        assert_eq!(up("A 'f[m3 0001'] c"), "A 'fm3 0001' c");
        assert_eq!(up("#title あ[い\nA c]"), "#title あい\nA c+");
    }

    #[test]
    fn the_key_signature_chooses_the_spelling() {
        assert_eq!(up("A o4 _{+f}\n  [e f g]"), "A o4 _{+f}\n  f= g g+");
        assert_eq!(down("A o4 _{-b} [c b h]"), "A o4 _{-b} <b= >a b");
        assert_eq!(up("A o4 _{C+} [b=] c"), "A o4 _{C+} b c");
        assert_eq!(up("A o4 [b _{+f} b]"), "A o4 >c _{+f} c<");
    }

    #[test]
    fn branches_end_in_their_octave() {
        for (input, expected) in [
            (
                "ABC o4 [{g/b/>d<}] {f/a/>c}",
                "ABC o4 {g+/>c</>d+<} {f/a/>c}",
            ),
            ("ABC o6 {e/[a/>c<]}", "ABC o6 {e/a+/>c+<}"),
            ("ABC o6 {e/a/>c<[} {e/g/b}]", "ABC o6 {e/a/>c<} {f/g+/>c<}"),
            ("ABC o6 [{e/g]/b}", "ABC o6 {f/g+/b}"),
            ("AB o4 [b {c/r} d]", "AB o4 >c {<c+/<r} d+"),
            ("ABC o4 [b {c/d]/e}", "ABC o4 >c< {c+/d+/e}"),
            ("AB {o3c/o4c} [b {e/e}]", "AB {o3c/o4c} >c {<f/<f}"),
        ] {
            assert_eq!(up(input), expected);
        }
    }

    #[test]
    fn lines_of_a_track_continue_and_other_tracks_do_not() {
        for (input, expected) in [
            ("[A o4 a b\n\n; c\n  b a]", "A o4 a+ >c\n\n; c\n  c <a+"),
            ("[A o4 b\nA c]", "A o4 >c\nA <c+"),
            ("[A o4 b\nB o4 c]\nA c", "A o4 >c<\nB o4 c+\nA c"),
            (
                "[A o4 b\nB c\n@1 fm 3\n]A c",
                "A o4 >c<\nB c+\n@1 fm 3\nA c",
            ),
        ] {
            assert_eq!(up(input), expected);
        }
    }
}

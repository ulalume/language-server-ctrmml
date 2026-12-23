//! Semitone transposition for MML selections — ported from
//! `web-ctrmml/src/mml/transpose.ts`.
//!
//! Algorithm — Lift → Transform → Lower:
//!  1. Forward-scan the selection, tracking octave state per channel.
//!     Compute the absolute MIDI pitch for every note token.
//!  2. Shift all MIDI values by ±1.
//!  3. Rebuild the selection text: replace note letters/accidentals,
//!     regenerate `>` / `<` for octave boundary crossings, keep
//!     everything else (lengths, rests, commands) untouched.

use std::collections::{HashMap, HashSet};

use crate::brace_state::BraceState;
use crate::chord::chord_natural_semitones;
use crate::doc::{CoreTextEdit, Doc, EditRange};
use crate::key_sig::{parse_key_sig, scan_key_sig_at, KeySig};
use crate::octave_scan::scan_brace_state_at;
use crate::text_scan::comment_start;
use crate::track_selector::{find_enclosing_track_selector, line_carries_track_mml};

// ---------------------------------------------------------------------------
// Shared constants
// ---------------------------------------------------------------------------

/// Preferred sharp spellings for semitones 0..=11: `(letter, accidental)`.
const SPELL_SHARP: [(char, &str); 12] = [
    ('c', ""),
    ('c', "+"),
    ('d', ""),
    ('d', "+"),
    ('e', ""),
    ('f', ""),
    ('f', "+"),
    ('g', ""),
    ('g', "+"),
    ('a', ""),
    ('a', "+"),
    ('b', ""),
];

/// Preferred flat spellings.
const SPELL_FLAT: [(char, &str); 12] = [
    ('c', ""),
    ('d', "-"),
    ('d', ""),
    ('e', "-"),
    ('e', ""),
    ('f', ""),
    ('g', "-"),
    ('g', ""),
    ('a', "-"),
    ('a', ""),
    ('b', "-"),
    ('b', ""),
];

const NOTE_LETTERS: [char; 7] = ['c', 'd', 'e', 'f', 'g', 'a', 'b'];

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Transposition direction. The TS uses the literal type `1 | -1`; we use
/// an enum so callers can't pass invalid values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

impl Direction {
    #[inline]
    fn as_i32(self) -> i32 {
        match self {
            Direction::Up => 1,
            Direction::Down => -1,
        }
    }
}

// ---------------------------------------------------------------------------
// Spell helper
// ---------------------------------------------------------------------------

/// Choose the best MML spelling (letter + accidental string) for a semitone
/// given the ambient key signature and the transposition direction.
///
/// Priority:
///  1. A letter whose key-sig-adjusted pitch matches → no accidental.
///  2. A letter whose natural pitch matches → emit `=` to neutralise key sig.
///  3. Direction-preferred table (sharp for up, flat for down).
fn spell_semitone(semi: i32, key_sig: &KeySig, direction: Direction) -> (char, &'static str) {
    let semi = semi.rem_euclid(12);

    // 1. Natural match via key sig (no explicit accidental needed).
    for &letter in &NOTE_LETTERS {
        let adjusted = (chord_natural_semitones(letter).unwrap()
            + key_sig.get_or_zero(letter) as i32)
            .rem_euclid(12);
        if adjusted == semi {
            return (letter, "");
        }
    }

    // 2. Natural pitch matches but key sig shifts it away → use `=`.
    for &letter in &NOTE_LETTERS {
        if chord_natural_semitones(letter).unwrap() == semi && key_sig.get_or_zero(letter) != 0 {
            return (letter, "=");
        }
    }

    // 3. Direction-preferred table.
    let table = match direction {
        Direction::Up => &SPELL_SHARP,
        Direction::Down => &SPELL_FLAT,
    };
    let (letter, base_acc) = table[semi as usize];
    let sig_val = key_sig.get_or_zero(letter) as i32;
    let needed_acc = match base_acc {
        "+" => 1,
        "-" => -1,
        _ => 0,
    };
    if sig_val == needed_acc {
        return (letter, "");
    }
    if needed_acc == 0 && sig_val != 0 {
        return (letter, "=");
    }
    (letter, base_acc)
}

/// What every column of one line is inside of.
struct LineContext {
    /// First `;` outside quotes.
    comment_start: Option<usize>,
    /// Per byte: inside or on a quote.
    string: Vec<bool>,
    /// Per byte `i`: [`is_in_key_sig`] for `col = i + 1`.
    key_sig: Vec<bool>,
}

impl LineContext {
    fn new(line: &str) -> Self {
        let bytes = line.as_bytes();

        let mut string = vec![false; bytes.len()];
        let (mut in_double, mut in_single) = (false, false);
        for (i, &ch) in bytes.iter().enumerate() {
            match ch {
                b'"' if !in_single => {
                    in_double = !in_double;
                    string[i] = true;
                }
                b'\'' if !in_double => {
                    in_single = !in_single;
                    string[i] = true;
                }
                b';' if !in_double && !in_single => break,
                _ => string[i] = in_double || in_single,
            }
        }

        let mut key_sig = vec![false; bytes.len()];
        for i in 1..bytes.len() {
            key_sig[i] = match bytes[i] {
                b'}' => false,
                b'{' if bytes[i - 1] == b'_' => true,
                _ => key_sig[i - 1],
            };
        }

        Self {
            comment_start: comment_start(line),
            string,
            key_sig,
        }
    }

    fn in_comment(&self, col: usize) -> bool {
        self.comment_start.is_some_and(|start| start < col)
    }

    fn in_string(&self, col: usize) -> bool {
        self.string.get(col).copied().unwrap_or(false)
    }

    fn in_key_sig(&self, col: usize) -> bool {
        if col == 0 || self.key_sig.is_empty() {
            return false;
        }
        self.key_sig[(col - 1).min(self.key_sig.len() - 1)]
    }
}

// ---------------------------------------------------------------------------
// Core: transpose_selection
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct NoteToken {
    /// Offset within the flattened selection text where this note starts.
    offset: usize,
    /// Length in bytes of the original note text (letter + optional acc).
    length: usize,
    /// Absolute MIDI pitch computed during Lift.
    midi: i32,
}

#[derive(Debug)]
struct OctaveShiftToken {
    offset: usize,
}

/// Per-channel state snapshot at a `/` or `}` that closes a branch inside
/// `{...}`.
#[derive(Debug, Clone, Copy)]
struct BranchEnd {
    channel: usize,
    orig_octave: i32,
}

#[derive(Debug)]
struct Replacement {
    offset: usize,
    length: usize,
    text: String,
}

/// The replacement of `range` with its notes one semitone up or down.
/// `None` when it holds no note.
pub fn transpose_selection(
    text: &str,
    range: EditRange,
    direction: Direction,
) -> Option<CoreTextEdit> {
    let model = &Doc::new(text);
    // -- Pre-selection context ---------------------------------------------
    let start_line = range.start.line + 1;
    let start_col = model.column(range.start) as u32 + 1;
    let end_line = range.end.line + 1;

    // Key sig — initialized from pre-selection context, then updated when
    // `_{...}` blocks are encountered during the forward scan.
    let mut key_sig = scan_key_sig_at(model, start_line, start_col);

    let selector = find_enclosing_track_selector(model, start_line - 1);
    let num_channels = selector.map(|(s, _)| s.spans.len()).unwrap_or(1).max(1);

    // Brace/branch/channel/octave state at the selection start, in a
    // single forward walk from the enclosing track selector.
    let start_ctx = scan_brace_state_at(model, start_line, start_col, num_channels, None);

    // -- Extract selection text + full lines -------------------------------
    let mut full_lines: Vec<String> = Vec::new();
    let mut sel_lines: Vec<String> = Vec::new();
    for ln in start_line..=end_line {
        let full = model.line(ln - 1).to_string();
        // Columns are 1-based UTF-8 byte offsets. Defensive: a caller that
        // conflates a UTF-16 column (e.g. Monaco) with a byte offset could
        // land mid-codepoint; clamp to a char boundary so `full[from..to]`
        // never panics on non-ASCII lines (`#title あ…`, comments, paths).
        let from = if ln == start_line {
            full.floor_char_boundary(start_col as usize - 1)
        } else {
            0
        };
        let to = if ln == end_line {
            full.floor_char_boundary(model.column(range.end))
        } else {
            full.len()
        };
        sel_lines.push(full[from..to].to_string());
        full_lines.push(full);
    }
    let sel_text = sel_lines.join("\n");
    // Byte offset of the selection start within its full line. Matches the
    // clamped `from` above so per-byte `abs_col` lookups into the full line
    // contexts stay aligned.
    let col_offset = full_lines
        .first()
        .map(|full| full.floor_char_boundary(start_col as usize - 1))
        .unwrap_or(0);
    let bytes = sel_text.as_bytes();
    let contexts: Vec<LineContext> = full_lines
        .iter()
        .map(|line| LineContext::new(line))
        .collect();
    let in_comment =
        |line: usize, col: usize| contexts.get(line).is_some_and(|c| c.in_comment(col));
    let in_string = |line: usize, col: usize| contexts.get(line).is_some_and(|c| c.in_string(col));
    let in_key_sig =
        |line: usize, col: usize| contexts.get(line).is_some_and(|c| c.in_key_sig(col));

    // Per-line track classification. Non-MML lines (`#title`, `@N`
    // instrument definitions and their indented bodies, `;` comments) must
    // be skipped entirely — otherwise letters in directive values like
    // `#title Advanced` get misread as notes. Crucially this is NOT a plain
    // "starts with a selector" test: a whitespace-indented continuation of
    // a *track* carries real notes and must be transposed, while an equally
    // indented `@N` instrument-body line must not. `line_carries_track_mml`
    // resolves that by walking back to each line's context head.
    let line_is_track: Vec<bool> = (start_line..=end_line)
        .map(|ln| line_carries_track_mml(model, ln - 1))
        .collect();

    // -- Phase 1: Lift -----------------------------------------------------
    let mut notes: Vec<NoteToken> = Vec::new();
    let mut octave_shifts: Vec<OctaveShiftToken> = Vec::new();
    let mut branch_ends: Vec<(usize, BranchEnd)> = Vec::new();

    let mut state = start_ctx.clone();

    let mut i: usize = 0;
    let mut line_idx: usize = 0;
    let mut col_in_line: usize = 0;

    while i < bytes.len() {
        let ch = bytes[i];

        if ch == b'\n' {
            i += 1;
            line_idx += 1;
            col_in_line = 0;
            continue;
        }

        let abs_col = if line_idx == 0 {
            col_in_line + col_offset
        } else {
            col_in_line
        };
        // Non-track lines (`#title …`, `@N …`, instrument-body
        // continuations, blank lines, etc.) and `;` line-comments are
        // skipped wholesale — their text is not MML and must never
        // feed the note detector.
        if !line_is_track[line_idx] || in_comment(line_idx, abs_col) {
            let remain = sel_lines[line_idx].len() - col_in_line;
            i += remain;
            col_in_line += remain;
            continue;
        }

        // `"…"` (PCM sample paths) and `'…'` (platform commands like
        // `'fm3 0001'`) are opaque strings — skip every byte the
        // line-level scan flags as inside one. This also covers the
        // case where the selection itself begins inside a string.
        if in_string(line_idx, abs_col) {
            i += 1;
            col_in_line += 1;
            continue;
        }

        if in_key_sig(line_idx, abs_col) {
            i += 1;
            col_in_line += 1;
            continue;
        }

        // `_{...}` key-sig block: parse content and update key_sig.
        if ch == b'_' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            let open_idx = i + 2;
            if let Some(rel) = bytes[open_idx..].iter().position(|&b| b == b'}') {
                let close_idx = open_idx + rel;
                let content = &sel_text[open_idx..close_idx];
                key_sig = parse_key_sig(content, &key_sig);
                let skip = close_idx + 1 - i;
                i += skip;
                col_in_line += skip;
                continue;
            }
        }

        if (ch == b'o' || ch == b'O') && i + 1 < bytes.len() {
            if let Some((oct, len)) = parse_leading_u32(&bytes[i + 1..]) {
                state.on_octave_set(oct as i32);
                let total = 1 + len;
                i += total;
                col_in_line += total;
                continue;
            }
        }

        if ch == b'>' || ch == b'<' {
            let delta: i32 = if ch == b'>' { 1 } else { -1 };
            state.on_octave_shift(delta);
            octave_shifts.push(OctaveShiftToken { offset: i });
            i += 1;
            col_in_line += 1;
            continue;
        }

        if ch == b'{' {
            let prev = if i > 0 { bytes[i - 1] } else { 0 };
            state.on_open_brace(prev);
            i += 1;
            col_in_line += 1;
            continue;
        }

        if ch == b'/' && state.brace_depth() > 0 {
            if let Some((channel, orig_octave)) = state.on_slash() {
                branch_ends.push((
                    i,
                    BranchEnd {
                        channel,
                        orig_octave,
                    },
                ));
            }
            i += 1;
            col_in_line += 1;
            continue;
        }

        if ch == b'}' {
            if state.brace_depth() > 0 {
                if let Some((channel, orig_octave)) = state.on_close_brace() {
                    branch_ends.push((
                        i,
                        BranchEnd {
                            channel,
                            orig_octave,
                        },
                    ));
                }
            }
            i += 1;
            col_in_line += 1;
            continue;
        }

        // Note detection. Guards mirror transpose.ts:374-401 precisely.
        let lower = ch.to_ascii_lowercase();
        let prev_ch = if i > 0 { bytes[i - 1] } else { 0 };
        let preceded_by_non_note = is_ascii_letter(prev_ch) && !is_note_letter_byte(prev_ch);
        let mut inside_keyword = false;
        if preceded_by_non_note {
            let prev2 = if i > 1 { bytes[i - 2] } else { 0 };
            if is_ascii_letter(prev2) && !is_note_letter_byte(prev2) {
                inside_keyword = true;
            } else {
                let mut look = i + 1;
                if look < bytes.len() && is_accidental_byte(bytes[look]) {
                    look += 1;
                }
                let after = if look < bytes.len() { bytes[look] } else { 0 };
                if is_ascii_letter(after) && !is_note_letter_byte(after) {
                    inside_keyword = true;
                }
            }
        }

        // `is_note_letter` already gates the eight lowercase letters
        // a..=h; the 'h' alias is normalized to 'b' below so chord.rs's
        // semitone table is sufficient at the call site.
        let is_note_letter = (b'a'..=b'h').contains(&ch);
        if is_note_letter && !inside_keyword {
            let note_start = i;
            let letter = if lower == b'h' { 'b' } else { lower as char };
            i += 1;
            col_in_line += 1;
            let mut explicit_acc: Option<i32> = None;
            if i < bytes.len() {
                match bytes[i] {
                    b'+' => {
                        explicit_acc = Some(1);
                        i += 1;
                        col_in_line += 1;
                    }
                    b'-' => {
                        explicit_acc = Some(-1);
                        i += 1;
                        col_in_line += 1;
                    }
                    b'=' => {
                        explicit_acc = Some(0);
                        i += 1;
                        col_in_line += 1;
                    }
                    _ => {}
                }
            }
            // Guard 3: bare `f` starting the `fm` instrument keyword.
            //
            // The TS source readjusts `i` and `colInLine` here, but since
            // `explicit_acc` is `None` they were never advanced past the
            // letter — the rewind is a no-op and we can just continue.
            if letter == 'f'
                && explicit_acc.is_none()
                && i < bytes.len()
                && bytes[i] == b'm'
                && !bytes
                    .get(i + 1)
                    .copied()
                    .map(|c| c.is_ascii_alphanumeric())
                    .unwrap_or(false)
            {
                continue;
            }
            let effective_acc = explicit_acc.unwrap_or_else(|| key_sig.get_or_zero(letter) as i32);
            let oct = state.current_octave();
            let midi = (oct - 1) * 12 + chord_natural_semitones(letter).unwrap() + effective_acc;
            notes.push(NoteToken {
                offset: note_start,
                length: i - note_start,
                midi,
            });
            continue;
        }

        i += 1;
        col_in_line += 1;
    }

    if notes.is_empty() {
        return None;
    }

    // Snapshot Lift's end-of-selection state. Compensation in the Lower
    // phase targets this state so notes after the selection keep their
    // original pitch.
    let lift_end_state = state;

    // -- Phase 2: Transform -------------------------------------------------
    let delta = direction.as_i32();
    for note in notes.iter_mut() {
        note.midi += delta;
    }

    // -- Phase 3: Lower — rebuild selection text ----------------------------
    let mut replacements: Vec<Replacement> = Vec::new();

    // Remove all original `>` / `<` (will be regenerated).
    for shift in &octave_shifts {
        replacements.push(Replacement {
            offset: shift.offset,
            length: 1,
            text: String::new(),
        });
    }

    let mut lower = start_ctx.clone();
    let mut j: usize = 0;

    let shift_set: HashSet<usize> = octave_shifts.iter().map(|s| s.offset).collect();
    let branch_end_by_offset: HashMap<usize, BranchEnd> = branch_ends.into_iter().collect();

    // Forward cursor for `advance_lower_state`. `j` only moves forward
    // across the (potentially many) calls, so we can replay newline
    // counting in lockstep instead of allocating `bytes.len()`-sized
    // index/column tables up front.
    let mut low_j: usize = 0;
    let mut low_line: usize = 0;
    let mut low_col_in_sel: usize = 0;

    let mut advance_lower_state =
        |j: &mut usize,
         until: usize,
         lower: &mut BraceState,
         replacements: &mut Vec<Replacement>| {
            // Catch the cursor up to `*j` — between calls `*j` jumps past
            // the bytes of the previous note (1–2 bytes typically).
            while low_j < *j {
                if bytes[low_j] == b'\n' {
                    low_line += 1;
                    low_col_in_sel = 0;
                } else {
                    low_col_in_sel += 1;
                }
                low_j += 1;
            }
            while *j < until {
                let c = bytes[*j];
                if c == b'\n' {
                    low_line += 1;
                    low_col_in_sel = 0;
                    low_j += 1;
                    *j += 1;
                    continue;
                }
                let abs_col = if low_line == 0 {
                    low_col_in_sel + col_offset
                } else {
                    low_col_in_sel
                };
                // Mirror lift: non-track lines and `;` line-comments are
                // skipped wholesale; `'…'`/`"…"` strings are skipped byte
                // by byte (interleaved MML may follow on the same line).
                if !line_is_track[low_line] || in_comment(low_line, abs_col) {
                    let line_end = bytes[*j..]
                        .iter()
                        .position(|&b| b == b'\n')
                        .map_or(bytes.len(), |off| *j + off);
                    let advance = line_end - *j;
                    low_col_in_sel += advance;
                    low_j += advance;
                    *j = line_end;
                    continue;
                }
                // `'…'`/`"…"` strings, `_{…}` key-sig blocks, and the original
                // `>`/`<` shifts (already queued for removal) carry no brace or
                // octave state for the lower walk — skip them, mirroring Lift.
                if in_string(low_line, abs_col)
                    || in_key_sig(low_line, abs_col)
                    || shift_set.contains(j)
                {
                    low_col_in_sel += 1;
                    low_j += 1;
                    *j += 1;
                    continue;
                }
                if (c == b'o' || c == b'O') && *j + 1 < bytes.len() {
                    if let Some((oct, len)) = parse_leading_u32(&bytes[*j + 1..]) {
                        lower.on_octave_set(oct as i32);
                        let total = 1 + len;
                        low_col_in_sel += total;
                        low_j += total;
                        *j += total;
                        continue;
                    }
                }
                if c == b'{' {
                    let prev = if *j > 0 { bytes[*j - 1] } else { 0 };
                    lower.on_open_brace(prev);
                } else if c == b'/' && lower.brace_depth() > 0 {
                    apply_branch_end_comp(*j, &branch_end_by_offset, lower, replacements);
                    lower.on_slash();
                } else if c == b'}' && lower.brace_depth() > 0 {
                    apply_branch_end_comp(*j, &branch_end_by_offset, lower, replacements);
                    lower.on_close_brace();
                }
                low_col_in_sel += 1;
                low_j += 1;
                *j += 1;
            }
        };

    let mut last_note_rep: Option<usize> = None;
    for note in &notes {
        advance_lower_state(&mut j, note.offset, &mut lower, &mut replacements);

        let new_semi = note.midi.rem_euclid(12);
        let new_oct = note.midi.div_euclid(12) + 1;
        let (letter, acc_str) = spell_semitone(new_semi, &key_sig, direction);

        let cur_oct = lower.current_octave();
        let mut text = String::new();
        if new_oct > cur_oct {
            for _ in 0..(new_oct - cur_oct) {
                text.push('>');
            }
        } else if new_oct < cur_oct {
            for _ in 0..(cur_oct - new_oct) {
                text.push('<');
            }
        }
        lower.on_octave_set(new_oct);

        text.push(letter);
        text.push_str(acc_str);
        replacements.push(Replacement {
            offset: note.offset,
            length: note.length,
            text,
        });
        last_note_rep = Some(replacements.len() - 1);
        j = note.offset + note.length;
    }

    advance_lower_state(&mut j, bytes.len(), &mut lower, &mut replacements);

    // Compensate for any net octave drift between original and rewritten.
    if let Some(idx) = last_note_rep {
        let shift_count = compute_end_drift(&lift_end_state, &lower);
        if shift_count > 0 {
            for _ in 0..shift_count {
                replacements[idx].text.push('>');
            }
        } else if shift_count < 0 {
            for _ in 0..(-shift_count) {
                replacements[idx].text.push('<');
            }
        }
    }

    replacements.sort_by_key(|r| r.offset);

    let mut result = String::with_capacity(bytes.len());
    let mut pos = 0usize;
    for rep in &replacements {
        result.push_str(&sel_text[pos..rep.offset]);
        result.push_str(&rep.text);
        pos = rep.offset + rep.length;
    }
    result.push_str(&sel_text[pos..]);

    if result == sel_text {
        return None;
    }

    Some(CoreTextEdit {
        range,
        new_text: result,
    })
}

/// Per-branch compensation helper. When the Lower phase reaches a `/` or
/// `}` whose original Lift-side branch ended at a different octave, emit
/// `>` / `<` glyphs before the boundary so the next chord's branches
/// resume from the original position.
fn apply_branch_end_comp(
    offset: usize,
    branch_end_by_offset: &HashMap<usize, BranchEnd>,
    lower: &mut BraceState,
    replacements: &mut Vec<Replacement>,
) {
    let be = match branch_end_by_offset.get(&offset) {
        Some(b) => *b,
        None => return,
    };
    if lower.active_channel() != Some(be.channel) {
        return;
    }
    let diff = be.orig_octave - lower.channel_octave()[be.channel];
    if diff == 0 {
        return;
    }
    let text = if diff > 0 {
        ">".repeat(diff as usize)
    } else {
        "<".repeat((-diff) as usize)
    };
    replacements.push(Replacement {
        offset,
        length: 0,
        text,
    });
    // Restore the channel's original octave so subsequent state stays
    // aligned with the Lift snapshot.
    lower.on_octave_set(be.orig_octave);
}

/// End-of-selection compensation amount: positive emits trailing `>`,
/// negative emits trailing `<`. Returns 0 when no compensation is needed
/// (either the channels don't match up or the octaves already agree).
fn compute_end_drift(lift_end: &BraceState, lower: &BraceState) -> i32 {
    match (lift_end.active_channel(), lower.active_channel()) {
        (None, None) => lift_end.shared_octave() - lower.shared_octave(),
        (Some(a), Some(b)) if a == b => lift_end.channel_octave()[a] - lower.channel_octave()[a],
        _ => 0,
    }
}

// (scan_octave_at and scan_brace_context_at retired — see
// `octave_scan::scan_brace_state_at`, which subsumes both with a single
// forward walk from the enclosing track selector to the cursor.)

// ---------------------------------------------------------------------------
// Small byte-classification helpers — avoid pulling in `regex`.
// ---------------------------------------------------------------------------

#[inline]
fn is_ascii_letter(b: u8) -> bool {
    b.is_ascii_alphabetic()
}

#[inline]
fn is_note_letter_byte(b: u8) -> bool {
    matches!(b, b'a'..=b'h' | b'A'..=b'H')
}

#[inline]
fn is_accidental_byte(b: u8) -> bool {
    matches!(b, b'+' | b'-' | b'=')
}

/// Parse a leading run of ASCII digits as a `u32`. Returns
/// `(value, byte_length)` or `None` if the slice doesn't start with a digit.
fn parse_leading_u32(bytes: &[u8]) -> Option<(u32, usize)> {
    let mut end = 0;
    let mut value: u32 = 0;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        value = value
            .checked_mul(10)?
            .checked_add((bytes[end] - b'0') as u32)?;
        end += 1;
    }
    if end == 0 {
        None
    } else {
        Some((value, end))
    }
}

// ---------------------------------------------------------------------------
// Tests — ported from `web-ctrmml/src/mml/transpose.test.ts`.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Apply `transpose_selection` to every occurrence of `[...]` in
    /// `input` in turn, returning the resulting text. The brackets mark
    /// the selection; they are stripped before the edit is applied.
    /// Mirrors the TS test helper `apply`.
    fn apply(input: &str, direction: Direction) -> String {
        let start = input.find('[').expect("selection [ required");
        let end = input.find(']').expect("selection ] required");
        let stripped: String = {
            let mut s = String::with_capacity(input.len() - 2);
            s.push_str(&input[..start]);
            s.push_str(&input[start + 1..end]);
            s.push_str(&input[end + 1..]);
            s
        };
        let position = |end: usize| {
            let line = stripped[..end].matches('\n').count();
            let start = stripped[..end].rfind('\n').map_or(0, |at| at + 1);
            EditRange::in_line(&stripped[start..], line as u32, end - start, end - start).start
        };
        let range = EditRange::new(position(start), position(end - 1));
        match transpose_selection(&stripped, range, direction) {
            Some(edit) => {
                assert_eq!(edit.range, range);
                [&stripped[..start], &edit.new_text, &stripped[end - 1..]].concat()
            }
            None => stripped,
        }
    }

    #[test]
    fn c_up_to_c_sharp() {
        assert_eq!(apply("A o4 [c] d", Direction::Up), "A o4 c+ d");
    }

    #[test]
    fn c_down_crosses_octave() {
        assert_eq!(apply("A o4 [c] d", Direction::Down), "A o4 <b> d");
    }

    #[test]
    fn consecutive_notes_all_shift() {
        assert_eq!(apply("A o4 [c c c] d", Direction::Up), "A o4 c+ c+ c+ d");
    }

    // ---------- octave-cross compensation ------------------------------------

    #[test]
    fn b_up_crosses_octave_compensates() {
        assert_eq!(apply("A o4 [b] d", Direction::Up), "A o4 >c< d");
    }

    #[test]
    fn b_sharp_up_inside_braces() {
        assert_eq!(apply("A o4 {[b+]} {c}", Direction::Up), "A o4 {>c+<} {c}");
    }

    #[test]
    fn selection_with_embedded_gt_restored_as_suffix() {
        assert_eq!(apply("A o4 {[b>]} {c}", Direction::Down), "A o4 {b->} {c}");
    }

    #[test]
    fn per_branch_compensation_in_multi_channel_chord() {
        assert_eq!(
            apply("ABC o4 l8 {e/g/b} [{g/b/>d<}] {f/a/>c}", Direction::Up),
            "ABC o4 l8 {e/g/b} {g+/>c</>d+<} {f/a/>c}"
        );
    }

    #[test]
    fn non_crossing_shift_no_compensation() {
        assert_eq!(apply("A o4 [c d e] f", Direction::Up), "A o4 c+ d+ f f");
    }

    // ---------- keyword guards -----------------------------------------------

    #[test]
    fn r_after_note_does_not_block_preceding() {
        assert_eq!(apply("A o4 [er] c", Direction::Up), "A o4 fr c");
    }

    #[test]
    fn l_after_note_does_not_block_preceding() {
        assert_eq!(apply("A o4 [el4] c", Direction::Up), "A o4 fl4 c");
    }

    #[test]
    fn note_after_r_is_transposed() {
        assert_eq!(apply("A o4 [rc] d", Direction::Up), "A o4 rc+ d");
    }

    #[test]
    fn three_letters_independently() {
        assert_eq!(apply("A o4 [erf] c", Direction::Up), "A o4 frf+ c");
    }

    #[test]
    fn fm_keyword_f_is_not_a_note() {
        assert_eq!(apply("[@1 fm]\nA c", Direction::Up), "@1 fm\nA c");
    }

    #[test]
    fn psg_keyword_g_is_not_a_note() {
        assert_eq!(apply("A o4 [psg] d", Direction::Up), "A o4 psg d");
    }

    #[test]
    fn pcm_keyword_c_is_not_a_note() {
        assert_eq!(apply("A o4 [pcm] d", Direction::Up), "A o4 pcm d");
    }

    // ---------- return value -------------------------------------------------

    #[test]
    fn returns_none_when_no_notes_in_selection() {
        let text = "A o4 r4 d";
        let edit = transpose_selection(
            text,
            EditRange::new(EditRange::at(0, 5, 0).start, EditRange::at(0, 8, 0).start),
            Direction::Up,
        );
        assert!(edit.is_none());
    }

    // ---------- selection starting inside a multi-channel chord --------------

    #[test]
    fn three_channel_mid_chord_selection_up() {
        assert_eq!(
            apply("ABC o6 {c/e/a} {e/a/[>c<} {e/g/b} ]", Direction::Up),
            "ABC o6 {c/e/a} {e/a/>c+<} {f/g+/>c<} "
        );
    }

    #[test]
    fn three_channel_mid_chord_selection_down() {
        assert_eq!(
            apply("ABC o6 {c/e/a} {e/a/[>c<} {e/g/b} ]", Direction::Down),
            "ABC o6 {c/e/a} {e/a/b} {e-/g-/b-} "
        );
    }

    #[test]
    fn selection_covers_only_tail_branch() {
        assert_eq!(
            apply("ABC o6 {c/e/a} {e/a/[>c<]}", Direction::Up),
            "ABC o6 {c/e/a} {e/a/>c+<}"
        );
    }

    #[test]
    fn selection_starts_in_middle_branch() {
        assert_eq!(
            apply("ABC o6 {c/e/a} {e/[a/>c<]}", Direction::Up),
            "ABC o6 {c/e/a} {e/a+/>c+<}"
        );
    }

    #[test]
    fn selection_begins_at_closing_brace() {
        assert_eq!(
            apply("ABC o6 {c/e/a} {e/a/>c<[} {e/g/b}]", Direction::Up),
            "ABC o6 {c/e/a} {e/a/>c<} {f/g+/>c<}"
        );
    }

    #[test]
    fn two_channel_mid_chord_selection() {
        assert_eq!(
            apply("AB o6 {c/e} {e/[>g<} {c/e}]", Direction::Up),
            "AB o6 {c/e} {e/>g+<} {c+/f}"
        );
    }

    #[test]
    fn single_channel_chord_notation() {
        assert_eq!(
            apply("A o6 {c e [>g<} {c e}]", Direction::Up),
            "A o6 {c e >g+} {<c+ f}"
        );
    }

    // ---------- selection ending inside a multi-channel chord ----------------

    #[test]
    fn selection_ends_mid_chord_before_brace() {
        assert_eq!(
            apply("ABC o6 {c/e/a} [{e/g]/b}", Direction::Up),
            "ABC o6 {c/e/a} {f/g+/b}"
        );
    }

    #[test]
    fn selection_ends_mid_tail_branch_after_gt() {
        assert_eq!(
            apply("ABC o6 {c/e/a} {e/a/[>c]<}", Direction::Up),
            "ABC o6 {c/e/a} {e/a/>c+<}"
        );
    }

    // ---------- octave context across multi-channel boundaries ---------------

    #[test]
    fn explicit_octave_before_brace_propagates() {
        assert_eq!(apply("ABC o3 [{c/e/g}]", Direction::Up), "ABC o3 {c+/f/g+}");
    }

    #[test]
    fn gt_between_chords_lifts_shared_only() {
        assert_eq!(
            apply("ABC o4 {c/e/g} > [{c/e/g}]", Direction::Up),
            "ABC o4 {c/e/g} > {c+/f/g+}"
        );
    }

    #[test]
    fn balanced_shift_in_earlier_branch_does_not_leak() {
        assert_eq!(
            apply("ABC o4 {c/e/>g<} [{c/e/g}]", Direction::Up),
            "ABC o4 {c/e/>g<} {c+/f/g+}"
        );
    }

    // ---------- regression: mid-chord selection with leading `<` -------------

    #[test]
    fn selecting_lt_c_gt_inside_branch() {
        assert_eq!(
            apply("ABC o6 {c/e/a} {e/a/[<c>]}", Direction::Up),
            "ABC o6 {c/e/a} {e/a/<c+>}"
        );
    }

    // ---------- regression: '...' platform commands stay opaque --------------

    #[test]
    fn single_quoted_fm3_is_not_transposed() {
        // `'fm3 0001'` is a platform-exclusive command; nothing inside the
        // apostrophes should be touched. Reported by the web-ctrmml editor
        // when Option+Down turned `'fm3 0001'` into `'em3 0001'`.
        assert_eq!(
            apply("A o4 [c 'fm3 0001' d]", Direction::Down),
            "A o4 <b 'fm3 0001' >d-"
        );
    }

    #[test]
    fn single_quoted_carry_is_not_transposed() {
        // `'carry'` exposes a different breakage pattern: the bare `a`
        // would otherwise leak through the lookahead-only keyword guard.
        assert_eq!(
            apply("A o4 [c 'carry' d]", Direction::Up),
            "A o4 c+ 'carry' d+"
        );
    }

    #[test]
    fn adjacent_single_quoted_runs() {
        // Real-world MML places strings back-to-back without spaces.
        assert_eq!(
            apply("A o4 [c 'tl1 -2''tl3 -2' d]", Direction::Up),
            "A o4 c+ 'tl1 -2''tl3 -2' d+"
        );
    }

    #[test]
    fn selection_begins_inside_single_quote() {
        // Cursor lands mid-string: the line-level `is_in_string` scan
        // re-seeds quote state so the `f`/`m` inside still gets skipped.
        assert_eq!(
            apply("A o4 c 'f[m3 0001'] d", Direction::Up),
            "A o4 c 'fm3 0001' d"
        );
    }

    #[test]
    fn double_quoted_pcm_path_is_not_transposed() {
        // `"…"` was already guarded but now goes through `is_in_string`;
        // re-assert to lock in the equivalence.
        assert_eq!(
            apply("A o4 [@30 pcm \"a.wav\" c]", Direction::Up),
            "A o4 @30 pcm \"a.wav\" c+"
        );
    }

    // ---------- regression: non-track lines are skipped wholesale ------------

    #[test]
    fn title_directive_line_is_not_transposed() {
        // Reported: selecting across `#title Advanced …` produced
        // `#title Ad-van<b>e-d- …` because letters in the title were
        // misread as notes.
        let input = "[#title Advanced 06 - FM3 Four Operator Grid\nA o4 c d]";
        let expected = "#title Advanced 06 - FM3 Four Operator Grid\nA o4 <b >d-";
        assert_eq!(apply(input, Direction::Down), expected);
    }

    #[test]
    fn full_header_block_with_no_track_returns_none() {
        let text = "#title Foo Bar\n#composer Baz\n#date 2026-03-16";
        let edit = transpose_selection(
            text,
            EditRange::new(EditRange::at(0, 0, 0).start, EditRange::at(2, 13, 0).start),
            Direction::Up,
        );
        assert!(edit.is_none());
    }

    #[test]
    fn header_block_above_track_does_not_leak() {
        // Selection spans header lines and a real track line below; only
        // the track line's notes get transposed.
        let input = concat!(
            "[#title Advanced 06\n",
            "#composer megamml\n",
            "#date 2026-03-16\n",
            "#comment Driving FM3 one operator at a time\n",
            "#platform megadrive\n",
            "A o4 c d e f]",
        );
        let expected = concat!(
            "#title Advanced 06\n",
            "#composer megamml\n",
            "#date 2026-03-16\n",
            "#comment Driving FM3 one operator at a time\n",
            "#platform megadrive\n",
            "A o4 c+ d+ f f+",
        );
        assert_eq!(apply(input, Direction::Up), expected);
    }

    #[test]
    fn instrument_definition_line_is_not_transposed() {
        // `@N ...` lines should also be skipped.
        assert_eq!(
            apply("[@1 fm 5 4 6 4\nA o4 c d]", Direction::Up),
            "@1 fm 5 4 6 4\nA o4 c+ d+"
        );
    }

    #[test]
    fn instrument_body_continuation_line_is_skipped() {
        // An indented continuation of an `@N` instrument definition holds
        // patch parameters, not notes. Its context head is the `@1 fm`
        // line, so it must be skipped even though it starts with whitespace
        // (contrast `track_continuation_line_is_transposed`).
        let input = concat!("[@1 fm\n", "  31 7 1 5 ; bass\n", "A o4 c d]",);
        let expected = concat!("@1 fm\n", "  31 7 1 5 ; bass\n", "A o4 c+ d+",);
        assert_eq!(apply(input, Direction::Up), expected);
    }

    #[test]
    fn mid_codepoint_column_does_not_panic() {
        // Defensive: a column that lands inside a multi-byte char (e.g. a
        // UTF-16 column mis-used as a byte offset against a Japanese title)
        // must clamp to a char boundary instead of panicking on the slice.
        let text = "#title あいう\nA o4 c d";
        for start_col in 8..=12u32 {
            // Should never panic regardless of where the column lands.
            let _ = transpose_selection(
                text,
                EditRange::new(
                    EditRange::at(0, start_col - 1, 0).start,
                    EditRange::at(1, 8, 0).start,
                ),
                Direction::Up,
            );
        }
        // The header line is skipped, so only the track notes shift.
        let edit = transpose_selection(
            text,
            EditRange::new(EditRange::at(0, 0, 0).start, EditRange::at(1, 8, 0).start),
            Direction::Up,
        )
        .unwrap();
        assert!(edit.new_text.contains("c+ d+"));
        assert!(edit.new_text.contains("あいう"));
    }

    #[test]
    fn comment_only_line_is_skipped() {
        assert_eq!(
            apply(
                "[; comment with c d e f letters\nA o4 c d]",
                Direction::Down
            ),
            "; comment with c d e f letters\nA o4 <b >d-"
        );
    }

    // ---------- regression: whitespace-indented TRACK continuation lines ------
    //
    // ctrmml lets a track span multiple lines; an indented line with no
    // selector reuses the previous track's channels and carries real notes.
    // These must be transposed — the original non-track skip wrongly dropped
    // them (reported: only the first line of a multi-line track shifted).

    #[test]
    fn track_continuation_line_is_transposed() {
        // The canonical mml_ref example, whole region selected. Every note
        // on BOTH lines shifts up a semitone (c→c+ … b→>c on line 1;
        // b→c a→a+ g→g+ f→f+ e→f d→d+ c→c+ on the continuation line).
        assert_eq!(
            apply("[A o4 cdefgab\n        bagfedc]", Direction::Up),
            "A o4 c+d+ff+g+a+>c\n        c<a+g+f+fd+c+"
        );
    }

    #[test]
    fn track_continuation_only_selection_is_transposed() {
        // Selection covers ONLY the continuation line; the enclosing track
        // selector (and its octave) is reconstructed from the line above.
        assert_eq!(
            apply("A o4 cdefgab\n        [bagfedc]", Direction::Up),
            "A o4 cdefgab\n        >c<a+g+f+fd+c+"
        );
    }

    #[test]
    fn track_continuation_across_blank_line_is_transposed() {
        // A blank line between the track head and its continuation is
        // transparent — the continuation is still track A.
        assert_eq!(
            apply("[A o4 c d\n\n  e f]", Direction::Up),
            "A o4 c+ d+\n\n  f f+"
        );
    }

    #[test]
    fn keysig_block_mid_selection_does_not_perturb_octave_state() {
        // A `_{…}` key-sig block between notes must not feed brace/octave
        // state into either Lift or Lower. With key sig `+f`, an `f` spells
        // as `f+` (no accidental needed), so transposing the surrounding
        // notes up must leave the key sig untouched and the octave glyphs
        // correct on both sides of it.
        assert_eq!(apply("A o4 [b _{+f} b]", Direction::Up), "A o4 >c _{+f} c<");
    }

    #[test]
    fn instrument_body_between_tracks_does_not_capture_following_track() {
        // `@N` body lines stay non-MML; the later track's notes still shift.
        let input = concat!("[A o4 c\n", "@1 fm 4 0\n", "\t31 15 0 8\n", "A o4 d]",);
        let expected = concat!("A o4 c+\n", "@1 fm 4 0\n", "\t31 15 0 8\n", "A o4 d+",);
        assert_eq!(apply(input, Direction::Up), expected);
    }
}

//! What the commands before a position leave behind for each track.
//!
//! ctrmml reads a document from the top and keeps octave, key signature,
//! length and so on for each track across its lines. Tempo is the last `t`
//! of any track.

use std::collections::BTreeMap;

use crate::doc::Doc;
use crate::key_sig::{natural_semitone, KeySig};
use crate::lexer::{read_length, Command, Lexer, Token};
use crate::track_selector::{continues_track, parse_leading_track_selector};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackState {
    /// As `o` has it.
    pub(crate) octave: i32,
    pub(crate) key_sig: KeySig,
    /// In drum mode the note letters are drums.
    pub(crate) drum_mode: bool,
    /// The ticks of a note without a length.
    pub(crate) length: u32,
    whole_note: u32,
    /// `Q`, in eighths of the length.
    quantize: u32,
    /// `q`, in ticks. It wins over `quantize` unless it is 0.
    early_release: u32,
    pub(crate) volume: i32,
    /// `volume` is from `V`, an attenuation, and not from `v`.
    pub(crate) fine_volume: bool,
    /// The last `'mode N'`, 0..=2.
    pub(crate) noise_mode: u8,
}

impl Default for TrackState {
    fn default() -> Self {
        Self {
            octave: 6,
            key_sig: KeySig::default(),
            drum_mode: false,
            length: 24,
            whole_note: 96,
            quantize: 8,
            early_release: 0,
            volume: 15,
            fine_volume: false,
            noise_mode: 0,
        }
    }
}

impl TrackState {
    fn apply(&mut self, command: &Command) {
        match *command {
            Command::OctaveShift(shift) => self.octave = self.octave.saturating_add(shift),
            Command::Length(text) => {
                self.length = read_length(text, self.whole_note, self.length).0;
            }
            Command::KeySig(text) => self.key_sig.apply(text),
            Command::VolumeShift(shift) => self.volume = self.volume.saturating_add(shift),
            Command::Platform(text) => {
                let mut words = text.split_whitespace();
                if words
                    .next()
                    .is_some_and(|word| word.eq_ignore_ascii_case("mode"))
                {
                    let mode = words.next().and_then(|mode| mode.parse().ok());
                    self.noise_mode = mode.filter(|mode| *mode <= 2).unwrap_or(0);
                }
            }
            Command::Number(command, value) => {
                let count = value.max(0) as u32;
                match command {
                    'o' => self.octave = value,
                    'C' => self.whole_note = count,
                    'D' => self.drum_mode = value != 0,
                    'Q' if count <= 8 => {
                        self.quantize = if count == 0 { 8 } else { count };
                        self.early_release = 0;
                    }
                    'q' => (self.quantize, self.early_release) = (8, count),
                    'v' | 'V' => (self.volume, self.fine_volume) = (value, command == 'V'),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// The ticks a note of `length` sounds.
    pub(crate) fn gate(&self) -> u32 {
        match self.early_release {
            0 => self.length.saturating_mul(self.quantize) / 8,
            release => self.length.saturating_sub(release).max(1),
        }
    }

    /// The MIDI pitch of a note.
    pub(crate) fn pitch(&self, letter: char, accidental: Option<char>) -> i32 {
        let accidental = match accidental {
            Some('+') => 1,
            Some('-') => -1,
            Some(_) => 0,
            None => self.key_sig.get(letter),
        };
        let octave = self.octave.saturating_sub(1).saturating_mul(12);
        octave.saturating_add(natural_semitone(letter) + accidental)
    }
}

/// The state of every track after the lines read so far.
pub(crate) struct Tracks {
    states: BTreeMap<u32, TrackState>,
    /// The tracks that the last line and its continuations belong to.
    pub(crate) selected: Vec<u32>,
    /// The branch of `{.../...}` that the last line ends in.
    pub(crate) branch: Option<usize>,
    pub(crate) tempo: u32,
}

impl Tracks {
    /// The state before the first line.
    pub(crate) fn new() -> Self {
        Self {
            states: BTreeMap::new(),
            selected: Vec::new(),
            branch: None,
            tempo: 120,
        }
    }

    /// The state before byte column `column` of line `line`.
    pub(crate) fn before(doc: &Doc, line: u32, column: usize) -> Self {
        let mut tracks = Self::new();
        for index in 0..line {
            tracks.read(doc.line(index), |_, _| {});
        }
        tracks.read(&doc.line(line)[..column], |_, _| {});
        tracks
    }

    /// Reads the next line. `visit` gets each command and the state before
    /// it.
    pub(crate) fn read<'a>(&mut self, line: &'a str, mut visit: impl FnMut(&Token<'a>, &Self)) {
        self.branch = None;
        let start = match parse_leading_track_selector(line) {
            Some(selector) => {
                self.selected = selector.tracks();
                selector.end
            }
            None if continues_track(line) => 0,
            None => {
                self.selected.clear();
                return;
            }
        };
        if self.selected.is_empty() {
            return;
        }
        for token in Lexer::new(line, start) {
            visit(&token, self);
            match token.command {
                Command::Open => self.branch = Some(0),
                Command::NextBranch => self.branch = self.branch.map(|branch| branch + 1),
                Command::Close => self.branch = None,
                Command::Number('t', tempo) => self.tempo = tempo.max(1) as u32,
                _ => {
                    for (index, track) in self.selected.iter().enumerate() {
                        if self.branch.is_none_or(|branch| branch == index) {
                            let state = self.states.entry(*track).or_default();
                            state.apply(&token.command);
                        }
                    }
                }
            }
        }
    }

    /// The track whose branch the position is in, or else the first selected
    /// one.
    pub(crate) fn active(&self) -> Option<u32> {
        let last = self.selected.len().saturating_sub(1);
        let index = self.branch.unwrap_or(0).min(last);
        self.selected.get(index).copied()
    }

    /// Whether the position is in no branch or in that of `track`.
    pub(crate) fn plays(&self, track: u32) -> bool {
        let index = self.selected.iter().position(|&id| id == track);
        index.is_some_and(|index| self.branch.is_none_or(|branch| branch == index))
    }

    /// The state of the active track.
    pub(crate) fn current(&self) -> TrackState {
        self.active()
            .map(|track| self.state(track))
            .unwrap_or_default()
    }

    pub(crate) fn state(&self, track: u32) -> TrackState {
        self.states.get(&track).cloned().unwrap_or_default()
    }

    /// The octaves of the selected tracks.
    pub(crate) fn octaves(&self) -> Vec<i32> {
        let tracks = self.selected.iter();
        tracks.map(|&track| self.state(track).octave).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(text: &str) -> Tracks {
        let doc = Doc::new(text);
        let last = doc.line_count() - 1;
        Tracks::before(&doc, last, doc.line(last).len())
    }

    #[test]
    fn tracks_keep_their_state_across_lines() {
        let tracks = at_end("AB o4 _{+f}\n\n; o1\n  >\nB o3\n#title x\n  o1\n@1 fm\n o2\nA c");
        assert_eq!(tracks.selected, [0]);
        assert_eq!(tracks.octaves(), [5]);
        assert_eq!(tracks.current().key_sig.get('f'), 1);
        assert_eq!(tracks.state(1).octave, 3);
        assert_eq!(tracks.state(2), TrackState::default());
    }

    #[test]
    fn each_track_reads_its_branch() {
        let tracks = at_end("ABC o4 {>c/o2 l8/<<} >\nBC {/");
        assert_eq!(tracks.octaves(), [3, 3]);
        assert_eq!(tracks.state(0).octave, 6);
        assert_eq!(tracks.branch, Some(1));
        assert_eq!(at_end("BC {/c").current(), TrackState::default());
        assert_eq!((tracks.state(1).length, tracks.state(2).length), (12, 24));
    }

    #[test]
    fn numbers_in_other_commands_are_not_settings() {
        let state = at_end("A 'tl1 20' 'o2' v9 V3 @4 M5 p3").current();
        assert_eq!((state.octave, state.length), (6, 24));
        assert_eq!((state.volume, state.fine_volume), (3, true));
        assert_eq!(at_end("A v9 (( )3 V+1").current().volume, 11);
    }

    #[test]
    fn a_note_sounds_for_its_gate() {
        for (text, length, gate) in [
            ("A", 24, 24),
            ("A l8.", 18, 18),
            ("A C192 l8 Q4", 24, 12),
            ("A l:10 Q2 q3", 10, 7),
            ("A l:10 q30", 10, 1),
            ("A q3 Q0", 24, 24),
        ] {
            let state = at_end(text).current();
            assert_eq!((state.length, state.gate()), (length, gate), "{text}");
        }
    }

    #[test]
    fn tempo_and_modes() {
        let tracks = at_end("A t90 T200\nJ 'mode 2' D32\nA");
        assert_eq!(tracks.tempo, 90);
        assert!(!tracks.current().drum_mode && tracks.state(9).drum_mode);
        assert_eq!(tracks.state(9).noise_mode, 2);
    }

    #[test]
    fn pitches_use_the_key_signature() {
        let state = at_end("A o4 _{-b}").current();
        assert_eq!(state.pitch('c', None), 36);
        assert_eq!(state.pitch('b', None), 46);
        assert_eq!(state.pitch('b', Some('=')), 47);
        assert_eq!(state.pitch('h', None), 47);
    }
}

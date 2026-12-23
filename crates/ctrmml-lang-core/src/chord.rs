//! Chords as ctrmml branches (`c/e-/g`) and as arpeggios (`ce-g`).
//!
//! A tone has a pitch in semitones and a position that counts letters from
//! `c` of octave 0. Its accidental is the distance between the two.

use crate::completion::ArpeggioPattern;
use crate::key_sig::KeySig;

const LETTERS: [char; 7] = ['c', 'd', 'e', 'f', 'g', 'a', 'b'];

/// Letter steps above the root of the triad and the seventh chord.
pub(crate) const DIATONIC_CHORDS: [&[i32]; 2] = [&[0, 2, 4], &[0, 2, 4, 6]];

/// Dyads as letter steps above the root, with their descriptions.
pub(crate) const DYADS: [(&[i32], &str); 6] = [
    (&[0, 4], "Diatonic 5th (power chord)"),
    (&[0, 1], "Diatonic 2nd"),
    (&[0, 2], "Diatonic 3rd"),
    (&[0, 3], "Diatonic 4th"),
    (&[0, 5], "Diatonic 6th"),
    (&[0, 6], "Diatonic 7th"),
];

pub(crate) struct NamedChord {
    /// What follows the root letter in the name.
    pub(crate) suffix: &'static str,
    /// Letter steps and semitones above the root.
    pub(crate) tones: &'static [(i32, i32)],
    pub(crate) detail: &'static str,
}

const fn named(
    suffix: &'static str,
    tones: &'static [(i32, i32)],
    detail: &'static str,
) -> NamedChord {
    NamedChord {
        suffix,
        tones,
        detail,
    }
}

pub(crate) const NAMED_CHORDS: &[NamedChord] = &[
    named("", &[(0, 0), (2, 4), (4, 7)], "Major triad"),
    named("m", &[(0, 0), (2, 3), (4, 7)], "Minor triad"),
    named("dim", &[(0, 0), (2, 3), (4, 6)], "Diminished triad"),
    named("aug", &[(0, 0), (2, 4), (4, 8)], "Augmented triad"),
    named("sus2", &[(0, 0), (1, 2), (4, 7)], "Suspended 2nd"),
    named("sus4", &[(0, 0), (3, 5), (4, 7)], "Suspended 4th"),
    named("4th", &[(0, 0), (3, 5), (6, 10)], "Quartal triad"),
    named("M7", &[(0, 0), (2, 4), (4, 7), (6, 11)], "Major 7th"),
    named("7", &[(0, 0), (2, 4), (4, 7), (6, 10)], "Dominant 7th"),
    named("m7", &[(0, 0), (2, 3), (4, 7), (6, 10)], "Minor 7th"),
    named("mM7", &[(0, 0), (2, 3), (4, 7), (6, 11)], "Minor-major 7th"),
    named(
        "m7b5",
        &[(0, 0), (2, 3), (4, 6), (6, 10)],
        "Half-diminished 7th",
    ),
    named("dim7", &[(0, 0), (2, 3), (4, 6), (5, 9)], "Diminished 7th"),
    named("6", &[(0, 0), (2, 4), (4, 7), (5, 9)], "Major 6th"),
    named("add9", &[(0, 0), (2, 4), (4, 7), (1, 2)], "Major add9"),
    named("4th", &[(0, 0), (3, 5), (6, 10), (2, 3)], "Quartal 7th"),
];

#[derive(Clone, Copy)]
pub(crate) enum Chord {
    /// Letter steps above the root; accidentals come from the key signature.
    Diatonic(&'static [i32]),
    /// As [`NamedChord::tones`].
    Named(&'static [(i32, i32)]),
}

/// The root as typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Root {
    /// `a`..=`h`, where `h` is `b`.
    pub(crate) letter: char,
    /// `+`, `-` or `=`.
    pub(crate) accidental: Option<char>,
}

/// Branch octaves for a chord whose every tone sounds above the one before.
pub(crate) struct Stack<'a> {
    /// The octave of each channel before the chord; the last one repeats.
    pub(crate) octaves: &'a [i32],
    /// Return every branch to its octave at the end.
    pub(crate) restore: bool,
}

#[derive(Clone, Copy)]
struct Tone {
    position: i32,
    pitch: i32,
}

impl Tone {
    fn natural_pitch(position: i32) -> i32 {
        const SEMITONES: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
        position.div_euclid(7) * 12 + SEMITONES[position.rem_euclid(7) as usize]
    }

    fn octave(self) -> i32 {
        self.position.div_euclid(7)
    }

    /// The same pitch with at most one accidental.
    fn respelled(mut self) -> Self {
        while self.pitch - Self::natural_pitch(self.position) >= 2 {
            self.position += 1;
        }
        while self.pitch - Self::natural_pitch(self.position) <= -2 {
            self.position -= 1;
        }
        self
    }

    /// The note, with an accidental where the key signature has another.
    fn write(self, key_sig: &KeySig) -> String {
        let letter = letter_at(self.position);
        let accidental = self.pitch - Self::natural_pitch(self.position);
        let glyph = match accidental {
            _ if accidental == key_accidental(key_sig, self.position) => "",
            0 => "=",
            1.. => "+",
            _ => "-",
        };
        format!("{letter}{glyph}")
    }
}

fn letter_at(position: i32) -> char {
    LETTERS[position.rem_euclid(7) as usize]
}

fn key_accidental(key_sig: &KeySig, position: i32) -> i32 {
    key_sig.get(letter_at(position))
}

/// The tones of `chord` from `octave` up. With `rising`, each is in the
/// lowest octave where it is not below the one before. The root keeps its
/// spelling.
fn tones(root: Root, chord: Chord, key_sig: &KeySig, octave: i32, rising: bool) -> Vec<Tone> {
    let letter = if root.letter == 'h' { 'b' } else { root.letter };
    let index = LETTERS.iter().position(|&known| known == letter);
    let position = octave * 7 + index.expect("a root is a note letter") as i32;
    let accidental = match root.accidental {
        Some('+') => 1,
        Some('-') => -1,
        Some(_) => 0,
        None => key_accidental(key_sig, position),
    };
    let root = Tone {
        position,
        pitch: Tone::natural_pitch(position) + accidental,
    };
    let upper: Vec<Tone> = match chord {
        Chord::Diatonic(steps) => steps[1..]
            .iter()
            .map(|step| Tone {
                position: position + step,
                pitch: Tone::natural_pitch(position + step)
                    + key_accidental(key_sig, position + step),
            })
            .collect(),
        Chord::Named(tones) => tones[1..]
            .iter()
            .map(|(step, semitones)| Tone {
                position: position + step,
                pitch: root.pitch + semitones,
            })
            .collect(),
    };

    let mut out = vec![root];
    let mut below = root.pitch;
    for mut tone in upper {
        if rising {
            let pitch = below + (tone.pitch - below).rem_euclid(12);
            tone.position += (pitch - tone.pitch) / 12 * 7;
            tone.pitch = pitch;
            below = pitch;
        }
        out.push(tone.respelled());
    }
    out
}

/// `chord` as branches. Without a `stack` they have no octave signs. A typed
/// root accidental is kept even where the key signature has the same.
pub(crate) fn render_chord(
    root: Root,
    chord: Chord,
    key_sig: &KeySig,
    stack: Option<&Stack>,
) -> String {
    let channel_octave = |stack: &Stack, channel: usize| {
        let octaves = stack.octaves;
        *octaves.get(channel).or(octaves.last()).unwrap_or(&6)
    };
    let base = stack.map_or(0, |stack| channel_octave(stack, 0));
    let branches: Vec<String> = tones(root, chord, key_sig, base, true)
        .into_iter()
        .enumerate()
        .map(|(channel, tone)| {
            let note = match root.accidental {
                Some(glyph) if channel == 0 => format!("{}{glyph}", letter_at(tone.position)),
                _ => tone.write(key_sig),
            };
            let Some(stack) = stack else {
                return note;
            };
            let up = tone.octave() - channel_octave(stack, channel);
            let back = if stack.restore { -up } else { 0 };
            format!("{}{note}{}", octave_signs(up), octave_signs(back))
        })
        .collect();
    branches.join("/")
}

/// `chord` as notes in the order of `pattern`, ending in the octave it
/// starts from.
pub(crate) fn render_arpeggio(
    root: Root,
    chord: Chord,
    key_sig: &KeySig,
    pattern: ArpeggioPattern,
) -> String {
    let rising = matches!(chord, Chord::Diatonic(_));
    let tones = tones(root, chord, key_sig, 0, rising);
    let mut octave = 0;
    let mut out = String::new();
    for index in pattern.indices(tones.len()) {
        let tone = tones[index];
        out += &octave_signs(tone.octave() - octave);
        out += &tone.write(key_sig);
        octave = tone.octave();
    }
    out + &octave_signs(-octave)
}

/// The signs that move `up` octaves.
pub(crate) fn octave_signs(up: i32) -> String {
    let sign = if up > 0 { ">" } else { "<" };
    sign.repeat(up.unsigned_abs() as usize)
}

impl ArpeggioPattern {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Up => "Up",
            Self::Down => "Down",
            Self::UpDown => "UpDown",
            Self::DownUp => "DownUp",
            Self::Alberti => "Alberti",
        }
    }

    /// The order of `size` tones, 3 or 4. Neither end repeats.
    fn indices(self, size: usize) -> Vec<usize> {
        match self {
            Self::Up => (0..size).collect(),
            Self::Down => (0..size).rev().collect(),
            Self::UpDown => (0..size).chain((1..size - 1).rev()).collect(),
            Self::DownUp => (0..size).rev().chain(1..size - 1).collect(),
            Self::Alberti if size == 4 => vec![0, 3, 1, 2],
            Self::Alberti => vec![0, 2, 1, 2],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_sig(text: &str) -> KeySig {
        let mut key_sig = KeySig::default();
        key_sig.apply(text);
        key_sig
    }

    fn root(text: &str) -> Root {
        let mut chars = text.chars();
        Root {
            letter: chars.next().expect("letter"),
            accidental: chars.next(),
        }
    }

    fn chord(suffix: &str, size: usize) -> Chord {
        let found = NAMED_CHORDS
            .iter()
            .find(|chord| chord.suffix == suffix && chord.tones.len() == size);
        Chord::Named(found.expect(suffix).tones)
    }

    fn plain(text: &str, chord: Chord, key_sig: &KeySig) -> String {
        render_chord(root(text), chord, key_sig, None)
    }

    fn stacked(text: &str, chord: Chord, octaves: &[i32], restore: bool) -> String {
        let stack = Stack { octaves, restore };
        render_chord(root(text), chord, &KeySig::default(), Some(&stack))
    }

    #[test]
    fn plain_chords_have_letters_and_accidentals() {
        for (root, suffix, size, expected) in [
            ("c", "", 3, "c/e/g"),
            ("f", "", 3, "f/a/c"),
            ("a", "", 3, "a/c+/e"),
            ("c", "add9", 4, "c/e/g/d"),
            ("c", "4th", 4, "c/f/b-/e-"),
            ("b+", "", 3, "b+/e/g"),
            ("c-", "m", 3, "c-/d/g-"),
            ("c-", "dim", 3, "c-/d/f"),
            ("h", "m", 3, "b/d/f+"),
        ] {
            assert_eq!(
                plain(root, chord(suffix, size), &KeySig::default()),
                expected
            );
        }
    }

    #[test]
    fn diatonic_chords_leave_accidentals_to_the_key_signature() {
        let [triad, seventh] = DIATONIC_CHORDS.map(Chord::Diatonic);
        let key = key_sig("-e+f");
        assert_eq!(plain("c", triad, &key), "c/e/g");
        assert_eq!(plain("d=", seventh, &key), "d=/f/a/c");
        assert_eq!(
            plain("h", Chord::Diatonic(&[0, 4]), &KeySig::default()),
            "b/f"
        );
    }

    #[test]
    fn accidentals_of_the_key_signature_are_not_repeated() {
        let key = key_sig("-e");
        assert_eq!(plain("c", chord("m", 3), &key), "c/e/g");
        assert_eq!(plain("c", chord("", 3), &key), "c/e=/g");
        // F double sharp becomes g; the signature applies to that letter.
        let key = key_sig("+g");
        assert_eq!(plain("b+", chord("", 3), &key), "b+/e/g=");
    }

    #[test]
    fn stacked_tones_rise_from_the_octave_of_their_channel() {
        for (root, suffix, size, octaves, expected) in [
            ("c", "", 3, &[4, 4, 4][..], "c/e/g"),
            ("f", "", 3, &[4, 4, 4], "f/a/>c"),
            ("f", "m7", 4, &[4, 4, 4], "f/a-/>c/>e-"),
            ("c", "add9", 4, &[4], "c/e/g/>d"),
            ("c", "", 3, &[4, 5, 6], "c/<e/<<g"),
            ("g", "", 3, &[4, 4, 5], "g/b/d"),
            ("c", "", 3, &[], "c/e/g"),
        ] {
            let text = stacked(root, chord(suffix, size), octaves, false);
            assert_eq!(text, expected, "{root}{suffix}");
        }
    }

    #[test]
    fn restoring_returns_each_branch_to_its_octave() {
        assert_eq!(stacked("f", chord("", 3), &[4, 4, 4], true), "f/a/>c<");
        assert_eq!(stacked("c", chord("", 3), &[4, 5, 4], true), "c/<e>/g");
    }

    #[test]
    fn a_stacked_unison_stays_in_the_octave_of_the_root() {
        // `b+` of octave 4 is `c` of octave 5.
        let second = Chord::Diatonic(&[0, 1]);
        assert_eq!(stacked("b+", second, &[4, 4], false), "b+/>c");
        assert_eq!(stacked("b", second, &[4, 4], false), "b/>c");
    }

    #[test]
    fn arpeggios_follow_the_pattern_and_end_in_their_octave() {
        use ArpeggioPattern::*;
        let render =
            |text, chord, pattern| render_arpeggio(root(text), chord, &KeySig::default(), pattern);
        let f = chord("", 3);
        assert_eq!(render("f", f, Up), "fa>c<");
        assert_eq!(render("f", f, Down), ">c<af");
        assert_eq!(render("f", f, UpDown), "fa>c<a");
        assert_eq!(render("f", f, DownUp), ">c<afa");
        assert_eq!(render("f", f, Alberti), "f>c<a>c<");
        assert_eq!(render("c", chord("M7", 4), Alberti), "cbeg");
        assert_eq!(render("c", chord("add9", 4), Up), "cegd");
        assert_eq!(render("b+", f, Up), "b+>eg<");
        assert_eq!(render("f", Chord::Diatonic(&[0, 2, 4, 6]), Up), "fa>ce<");
    }

    #[test]
    fn a_typed_root_accidental_is_dropped_from_arpeggios_when_redundant() {
        let key = key_sig("+f");
        let chord = Chord::Diatonic(&[0, 2, 4]);
        let render = |text| render_arpeggio(root(text), chord, &key, ArpeggioPattern::Up);
        assert_eq!(render("f+"), "fa>c<");
        assert_eq!(render("f="), "f=a>c<");
    }
}

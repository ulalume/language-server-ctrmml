//! Key signatures, `_{...}`.

/// The major and minor key names from seven flats to seven sharps.
const SCALES: [[&str; 2]; 15] = [
    ["C-", "a-"],
    ["G-", "e-"],
    ["D-", "b-"],
    ["A-", "f"],
    ["E-", "c"],
    ["B-", "g"],
    ["F", "d"],
    ["C", "a"],
    ["G", "e"],
    ["D", "b"],
    ["A", "f+"],
    ["E", "c+"],
    ["B", "g+"],
    ["F+", "d+"],
    ["C+", "a+"],
];

/// The accidentals of the notes `a`..=`h` in semitones. ctrmml keeps `h`
/// apart from `b`: scales leave it natural.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct KeySig([i8; 8]);

impl KeySig {
    /// The accidental of the note `letter`, `a`..=`h`.
    pub(crate) fn get(&self, letter: char) -> i32 {
        self.0[index(letter)] as i32
    }

    /// Reads the text of `_{...}`: a key name replaces the signature, and
    /// `+`, `-` and `=` change the letters after them.
    pub(crate) fn apply(&mut self, text: &str) {
        let text: String = text.split_whitespace().collect();
        if text.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
            if let Some(scale) = SCALES.iter().position(|names| names.contains(&&text[..])) {
                *self = Self::default();
                for (order, letter) in "fcgdaeb".chars().enumerate() {
                    self.0[index(letter)] = (order + 7 < scale) as i8 - (order >= scale) as i8;
                }
            }
            return;
        }
        let mut accidental = 0;
        for ch in text.chars() {
            match ch.to_ascii_lowercase() {
                '+' => accidental = 1,
                '-' => accidental = -1,
                '=' => accidental = 0,
                letter @ 'a'..='h' => self.0[index(letter)] = accidental,
                _ => return,
            }
        }
    }
}

fn index(letter: char) -> usize {
    letter as usize - 'a' as usize
}

/// Semitones above `c` of the note `letter`, `a`..=`h`.
pub(crate) fn natural_semitone(letter: char) -> i32 {
    [9, 11, 0, 2, 4, 5, 7, 11][index(letter)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The accidentals of `abcdefgh` after the blocks.
    fn after(blocks: &[&str]) -> String {
        let mut key_sig = KeySig::default();
        for block in blocks {
            key_sig.apply(block);
        }
        let glyphs = ('a'..='h').map(|letter| match key_sig.get(letter) {
            1 => '+',
            -1 => '-',
            _ => letter,
        });
        glyphs.collect()
    }

    #[test]
    fn key_names_replace_the_signature() {
        for (name, expected) in [
            ("C", "abcdefgh"),
            ("G", "abcde+gh"),
            ("D", "ab+de+gh"),
            ("f+", "ab+de++h"),
            ("C+", "+++++++h"),
            ("F", "a-cdefgh"),
            ("c", "--cd-fgh"),
            ("C-", "-------h"),
        ] {
            assert_eq!(after(&["+gh", name]), expected, "{name}");
        }
        assert_eq!(after(&["+f", "X"]), "abcde+gh");
    }

    #[test]
    fn modifiers_change_single_letters() {
        assert_eq!(after(&["+f c", "-b", "=f"]), "a-+defgh");
        assert_eq!(after(&["-bH+a"]), "+-cdefg-");
    }
}

//! The values of `@N 2op` definitions, chords of two notes made from an FM
//! instrument.

use serde::{Deserialize, Serialize};

use crate::instrument::{words_from_type, InstrumentType};
use crate::text_scan::{leading_integer, Word};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct TwoOpDefinition {
    /// The number of the FM instrument.
    pub base: i32,
    /// ML of OP1 to OP4; 0 is a half.
    pub multiples: [i32; 4],
    /// In semitones.
    pub transpose: i32,
}

/// The values of a definition; `None` when one is missing or not a number.
pub fn read_two_op(definition: &str) -> Option<TwoOpDefinition> {
    let (_, [base, ml1, ml2, ml3, ml4, transpose]) = values(definition)?;
    Some(TwoOpDefinition {
        base,
        multiples: [ml1, ml2, ml3, ml4],
        transpose,
    })
}

/// The definition with the values of `chord`, which end in the columns of
/// the old ones where there is space. One that `read_two_op` cannot read
/// stays as it is.
pub fn write_two_op(definition: &str, chord: &TwoOpDefinition) -> String {
    let mut text = definition.to_string();
    let Some((words, old)) = values(definition) else {
        return text;
    };
    let [ml1, ml2, ml3, ml4] = chord.multiples;
    let new = [chord.base, ml1, ml2, ml3, ml4, chord.transpose];
    for ((word, old), new) in words.iter().zip(old).zip(new).rev() {
        if new != old {
            replace_aligned(&mut text, word, &new.to_string());
        }
    }
    text
}

fn values(definition: &str) -> Option<(Vec<Word>, [i32; 6])> {
    let mut words = words_from_type(definition, InstrumentType::TwoOp)?;
    words.remove(0);
    words.truncate(6);
    let numbers = words.iter().map_while(|word| leading_integer(&word.text));
    let numbers = numbers.collect::<Vec<_>>().try_into().ok()?;
    Some((words, numbers))
}

/// Replaces `word`. Of the spaces before it, one stays.
fn replace_aligned(text: &mut String, word: &Word, new: &str) {
    let before = &text[..word.start];
    let spaces = before.len() - before.trim_end_matches(' ').len();
    let old_width = word.end - word.start;
    let width = match spaces {
        0 | 1 => 0,
        _ => new.len().clamp(old_width, old_width + spaces - 1),
    };
    let start = word.end - width.max(old_width);
    text.replace_range(start..word.end, &format!("{new:>width$}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(base: i32, multiples: [i32; 4], transpose: i32) -> TwoOpDefinition {
        TwoOpDefinition {
            base,
            multiples,
            transpose,
        }
    }

    #[test]
    fn reads_six_numbers() {
        assert_eq!(
            read_two_op("@24 2op   2   5   5   4   4   0 ; n+4"),
            Some(chord(2, [5, 5, 4, 4], 0))
        );
        assert_eq!(
            read_two_op("@6\n 2OP ; 9\n 5,2,2,1,1,-4 7"),
            Some(chord(5, [2, 2, 1, 1], -4))
        );
        for text in [
            "@6 2op 1 2 2 3 3",
            "@6 2op 1 2 2 3 x 0",
            "@6 fm 1 2 2 3 3 0",
        ] {
            assert_eq!(read_two_op(text), None, "{text}");
        }
    }

    #[test]
    fn writes_in_the_columns_of_the_old_values() {
        let line = "@24 2op   2   5   5   4   4   0 ; n+4";
        for (text, values, expected) in [
            (
                line,
                chord(2, [5, 5, 4, 4], -12),
                "@24 2op   2   5   5   4   4 -12 ; n+4",
            ),
            (
                line,
                chord(10, [15, 5, 4, 4], 0),
                "@24 2op  10  15   5   4   4   0 ; n+4",
            ),
            (
                "@1 2op 1 1 1 1 1 0",
                chord(12, [1, 1, 1, 1], -3),
                "@1 2op 12 1 1 1 1 -3",
            ),
            (
                "@1 2op  12  1  1  1  1  0",
                chord(3, [1, 1, 1, 1], -12),
                "@1 2op   3  1  1  1  1 -12",
            ),
            (
                "@1 2op 12,1,01,1,1,0",
                chord(3, [1, 1, 1, 1], 0),
                "@1 2op 3,1,01,1,1,0",
            ),
            ("@1 2op 1 2", chord(3, [1, 1, 1, 1], 0), "@1 2op 1 2"),
        ] {
            assert_eq!(write_two_op(text, &values), expected);
        }
    }
}

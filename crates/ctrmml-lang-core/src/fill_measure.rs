//! Filling the current measure with rests.
//!
//! The cursor's compiled tick comes from the compiler (`ctrmml-cmd
//! find-cursor-tick` or its wasm build), so a fill is two steps: decide
//! whether one applies at a position, then build the insertion for the
//! tick. Positions are 0-based lines and UTF-16 characters.

use serde::Serialize;

use crate::doc::{CoreTextEdit, Doc, EditRange, Pos};
use crate::instrument::{find_block_at, InstrumentType};
use crate::track_selector::track_at;

/// The longest measure to fill.
const MAX_WHOLE_NOTES: u32 = 32;

/// A `numerator / denominator` time signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct TimeSignature {
    pub numerator: u32,
    pub denominator: u32,
}

impl TimeSignature {
    /// `N/D`, both at least 1.
    fn parse(value: &str) -> Option<Self> {
        let (numerator, denominator) = value.split_once('/')?;
        let part = |text: &str| text.trim().parse().ok().filter(|&number| number > 0);
        Some(Self {
            numerator: part(numerator)?,
            denominator: part(denominator)?,
        })
    }

    /// Ticks in one measure; `None` when that is 0 or over
    /// [`MAX_WHOLE_NOTES`].
    fn measure_ticks(self, ppqn: u32) -> Option<u32> {
        let whole = ppqn.checked_mul(4)?;
        let ticks = whole.checked_mul(self.numerator)? / self.denominator;
        (ticks > 0 && ticks <= whole.saturating_mul(MAX_WHOLE_NOTES)).then_some(ticks)
    }
}

/// The song's first `#timesig`: 4/4 when there is none or it is malformed,
/// `None` for `#timesig no`.
pub fn scan_time_signature(text: &str) -> Option<TimeSignature> {
    let value = text
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("#timesig"))
        .find(|value| value.is_empty() || value.starts_with(char::is_whitespace))
        .and_then(|value| value.split(';').next())
        .unwrap_or("")
        .trim();
    if value.eq_ignore_ascii_case("no") {
        return None;
    }
    Some(TimeSignature::parse(value).unwrap_or(TimeSignature {
        numerator: 4,
        denominator: 4,
    }))
}

/// A fill that applies at a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct FillMeasurePlan {
    pub numerator: u32,
    pub denominator: u32,
    /// The text before the cursor ends with `|`, ignoring whitespace.
    pub after_bar_line: bool,
}

/// The insertion that fills the measure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct FillMeasureEdit {
    /// The rests inserted; empty when the edit only closes a full measure.
    pub rests: String,
    /// Insertion at the cursor.
    pub edit: CoreTextEdit,
}

/// Whether a fill applies at the position. `None` inside `@N fm` and
/// `@N psg` blocks, outside every track, and under `#timesig no`.
pub fn fill_measure_plan(text: &str, line: u32, character: u32) -> Option<FillMeasurePlan> {
    let doc = Doc::new(text);
    if line >= doc.line_count()
        || [InstrumentType::Fm, InstrumentType::Psg]
            .into_iter()
            .any(|ty| find_block_at(&doc, line, ty).is_some())
    {
        return None;
    }
    track_at(&doc, line)?;
    let time_signature = scan_time_signature(text)?;
    let before = &doc.line(line)[..doc.column(Pos { line, character })];
    Some(FillMeasurePlan {
        numerator: time_signature.numerator,
        denominator: time_signature.denominator,
        after_bar_line: before.trim_end().ends_with('|'),
    })
}

/// The fill at the position for the cursor's compiled `tick`: rests up to
/// the next bar line then ` |`; a whole measure of rests right after a bar
/// line; ` |` alone when the notes already fill the measure.
pub fn fill_measure_edit(
    text: &str,
    line: u32,
    character: u32,
    tick: u32,
    ppqn: u32,
) -> Option<FillMeasureEdit> {
    let plan = fill_measure_plan(text, line, character)?;
    let measure = TimeSignature {
        numerator: plan.numerator,
        denominator: plan.denominator,
    }
    .measure_ticks(ppqn)?;
    let ticks = match tick % measure {
        0 if plan.after_bar_line => measure,
        0 => 0,
        filled => measure - filled,
    };
    let rests = ticks_to_mml_rest(ticks, ppqn);
    let position = Pos { line, character };
    Some(FillMeasureEdit {
        edit: CoreTextEdit {
            range: EditRange::new(position, position),
            new_text: format!("{rests} |"),
        },
        rests,
    })
}

/// Rests for `ticks`, longest first; what no standard length covers becomes
/// `r:<ticks>`.
fn ticks_to_mml_rest(mut ticks: u32, ppqn: u32) -> String {
    let whole = ppqn * 4;
    let mut out = String::new();
    for denominator in [1, 2, 4, 8, 16, 32, 64] {
        let base = whole / denominator;
        if base == 0 || !whole.is_multiple_of(denominator) {
            break;
        }
        for (dots, length, divisor) in [
            ("..", base + base / 2 + base / 4, 4),
            (".", base + base / 2, 2),
            ("", base, 1),
        ] {
            while base.is_multiple_of(divisor) && ticks >= length {
                out += &format!("r{denominator}{dots}");
                ticks -= length;
            }
        }
    }
    if ticks > 0 {
        out += &format!("r:{ticks}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PPQN: u32 = 48;

    fn inserted(text: &str, line: u32, character: u32, tick: u32) -> Option<String> {
        fill_measure_edit(text, line, character, tick, PPQN).map(|fill| fill.edit.new_text)
    }

    #[test]
    fn a_partial_measure_gets_rests_and_a_bar_line() {
        assert_eq!(inserted("A o4 c4 d4\n", 0, 10, 96).as_deref(), Some("r2 |"));
    }

    #[test]
    fn right_after_a_bar_line_a_whole_measure_of_rests_goes_in() {
        assert_eq!(
            inserted("A o4 cdef |\n", 0, 11, 192).as_deref(),
            Some("r1 |")
        );
    }

    #[test]
    fn a_full_measure_without_a_bar_line_is_closed() {
        let fill = fill_measure_edit("A o4 cdef\n", 0, 9, 192, PPQN).expect("fill");
        assert_eq!(fill.rests, "");
        assert_eq!(fill.edit.new_text, " |");
        assert_eq!(fill.edit.range, EditRange::at(0, 9, 9));
    }

    #[test]
    fn the_time_signature_sets_the_measure_length() {
        assert_eq!(
            inserted("#timesig 3/4\nA c4\n", 1, 4, 48).as_deref(),
            Some("r2 |")
        );
    }

    #[test]
    fn positions_count_utf16_units() {
        // `あ` is one UTF-16 unit and three bytes; the cursor is after `|`.
        let plan = fill_measure_plan("A 'あ' c4 |\n", 0, 10).expect("plan");
        assert!(plan.after_bar_line);
        assert!(
            !fill_measure_plan("A 'あ' c4 |\n", 0, 9)
                .expect("plan")
                .after_bar_line
        );
    }

    #[test]
    fn fills_stay_out_of_instruments_headers_and_timesig_no() {
        assert_eq!(fill_measure_plan("#title x |\n", 0, 10), None);
        assert_eq!(
            fill_measure_plan("A c\n@1 fm\n 31 0 0 0 0 0 0 0 0 0 |\n", 2, 25),
            None
        );
        assert_eq!(fill_measure_plan("A c\n@1 psg 15 | 0\n", 1, 14), None);
        assert_eq!(fill_measure_plan("#timesig no\nA cdef |\n", 1, 8), None);
        assert_eq!(fill_measure_plan("A c\n", 5, 0), None);
    }

    #[test]
    fn an_empty_or_oversized_measure_has_no_fill() {
        assert_eq!(fill_measure_edit("A c\n", 0, 3, 0, 0), None);
        for numerator in ["33", "400000", "4294967295"] {
            let text = format!("#timesig {numerator}/1\nA c |\n");
            assert_eq!(inserted(&text, 1, 5, 0), None, "{numerator}");
        }
        assert!(inserted("#timesig 32/1\nA c |\n", 1, 5, 0).is_some());
    }

    #[test]
    fn plans_carry_the_time_signature() {
        let plan = fill_measure_plan("#timesig 6/8\nA c |\n", 1, 5).expect("plan");
        assert_eq!((plan.numerator, plan.denominator), (6, 8));
        assert!(plan.after_bar_line);
    }

    #[test]
    fn rests_use_the_longest_standard_lengths() {
        for (ticks, rests) in [
            (0, ""),
            (192, "r1"),
            (72, "r4."),
            (84, "r4.."),
            (168, "r2.."),
            (97, "r2r:1"),
            (60, "r4r16"),
            (1, "r:1"),
        ] {
            assert_eq!(ticks_to_mml_rest(ticks, PPQN), rests, "{ticks}");
        }
    }

    #[test]
    fn the_first_timesig_line_counts() {
        let sig = |text| scan_time_signature(text).map(|sig| (sig.numerator, sig.denominator));
        for (text, expected) in [
            ("A c", Some((4, 4))),
            ("#timesig 3/8\r\n#timesig 5/4", Some((3, 8))),
            ("  #timesig 6 / 8 ; waltz", Some((6, 8))),
            ("#timesignature 3/4", Some((4, 4))),
            ("#timesig 0/4", Some((4, 4))),
            ("#timesig x\n#timesig 3/4", Some((4, 4))),
            ("#timesig NO ; off", None),
        ] {
            assert_eq!(sig(text), expected, "{text:?}");
        }
    }
}

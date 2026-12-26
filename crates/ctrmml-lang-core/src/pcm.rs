//! The values of `@N pcm` definitions.

use serde::{Deserialize, Serialize};

use crate::instrument::{words_from_type, InstrumentType};
use crate::text_scan::{leading_number, Word};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct PcmDefinition {
    /// Without its quotes; empty when there is none.
    pub path: String,
    /// Samples per second; `None` is the rate of the file.
    pub rate: Option<u32>,
    /// The number of samples that are left out at the start.
    pub offset: u32,
}

/// The values of a definition. Of several `rate=` or `offset=` the last
/// counts.
pub fn read_pcm(definition: &str) -> Option<PcmDefinition> {
    let words = words_from_type(definition, InstrumentType::Pcm)?;
    let last = |name| {
        let values = params(&words, name).filter_map(|(_, value)| leading_number(value));
        values.last().map(|(number, _)| number)
    };
    Some(PcmDefinition {
        path: words.get(1).map_or_else(String::new, |it| it.text.clone()),
        rate: last("rate"),
        offset: last("offset").unwrap_or(0),
    })
}

/// The definition with the values of `pcm`. Those that it has already stay
/// as they are written.
pub fn write_pcm(definition: &str, pcm: &PcmDefinition) -> String {
    let mut text = definition.to_string();
    let old = read_pcm(definition);
    let Some(old) = old.filter(|old| old != pcm) else {
        return text;
    };
    set_path(&mut text, &pcm.path);
    if pcm.rate != old.rate {
        set_param(&mut text, "rate", pcm.rate);
    }
    if pcm.offset != old.offset {
        set_param(&mut text, "offset", Some(pcm.offset).filter(|&it| it > 0));
    }
    text
}

fn words_of(text: &str) -> Vec<Word> {
    words_from_type(text, InstrumentType::Pcm).unwrap_or_default()
}

/// The words `name=value` after the path, with their values.
fn params<'a>(words: &'a [Word], name: &'a str) -> impl Iterator<Item = (&'a Word, &'a str)> {
    words.iter().skip(2).filter_map(move |word| {
        let value = word.text.strip_prefix(name)?.strip_prefix('=')?;
        Some((word, value))
    })
}

fn set_path(text: &mut String, path: &str) {
    let quoted = format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""));
    match &words_of(text)[..] {
        [_, old, ..] if old.text == path => {}
        [_, old, ..] => text.replace_range(old.start..old.end, &quoted),
        [keyword] => text.insert_str(keyword.end, &format!(" {quoted}")),
        [] => {}
    }
}

/// Leaves one `name=value`, or none without a value. A new `rate=` follows
/// the path, a new `offset=` the last word.
fn set_param(text: &mut String, name: &str, value: Option<u32>) {
    let words = words_of(text);
    let old: Vec<&Word> = params(&words, name).map(|(word, _)| word).collect();
    for word in old.iter().skip(1).rev() {
        remove_word(text, word);
    }
    let new = value.map(|value| format!("{name}={value}"));
    match (old.first(), new) {
        (Some(word), Some(new)) => text.replace_range(word.start..word.end, &new),
        (Some(word), None) => remove_word(text, word),
        (None, Some(new)) => {
            let above = if name == "rate" {
                words.get(1)
            } else {
                words.last()
            };
            if let Some(above) = above {
                text.insert_str(above.end, &format!(" {new}"));
            }
        }
        (None, None) => {}
    }
}

/// Removes a word and the separators before it, or its line when nothing
/// else is on it.
fn remove_word(text: &mut String, word: &Word) {
    let is_separator = |ch: char| matches!(ch, ' ' | '\t' | ',');
    let kept = text[..word.start].trim_end_matches(is_separator);
    let after = text[word.end..].trim_start_matches(is_separator);
    let range = if !kept.ends_with('\n') {
        kept.len()..word.end
    } else if after.is_empty() || after.starts_with(['\r', '\n']) {
        let above = &kept[..kept.len() - 1];
        above.strip_suffix('\r').unwrap_or(above).len()..text.len() - after.len()
    } else {
        word.start..text.len() - after.len()
    };
    text.replace_range(range, "");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(path: &str, rate: Option<u32>, offset: u32) -> PcmDefinition {
        PcmDefinition {
            path: path.to_string(),
            rate,
            offset,
        }
    }

    #[test]
    fn reads_the_path_and_the_last_of_each_value() {
        for (text, expected) in [
            ("@1 pcm \"a b.wav\"", pcm("a b.wav", None, 0)),
            (
                "@1 pcm \"a.wav\" rate=8000 offset=20 ; rate=1",
                pcm("a.wav", Some(8000), 20),
            ),
            ("@1 PCM a.wav,offset=1", pcm("a.wav", None, 1)),
            (
                "@1\n pcm \"a.wav\" ; kick\n rate=1 rate=2x offset=",
                pcm("a.wav", Some(2), 0),
            ),
            ("@1 pcm rate=2", pcm("rate=2", None, 0)),
            ("@1 pcm", pcm("", None, 0)),
        ] {
            assert_eq!(read_pcm(text), Some(expected), "{text}");
        }
        assert_eq!(read_pcm("@1 fm 0"), None);
        assert_eq!(read_pcm("pcm a.wav"), None);
    }

    #[test]
    fn writes_only_what_changes() {
        for (text, values, expected) in [
            (
                "@1 pcm \"a.wav\" ; x",
                pcm("a.wav", Some(8), 0),
                "@1 pcm \"a.wav\" rate=8 ; x",
            ),
            (
                "@1 pcm a offset=1",
                pcm("a", Some(9), 1),
                "@1 pcm a rate=9 offset=1",
            ),
            (
                "@1 pcm a rate=9;x",
                pcm("a", Some(9), 1),
                "@1 pcm a rate=9 offset=1;x",
            ),
            (
                "@1 pcm a rate=9 ; rate=1",
                pcm("a", Some(8), 0),
                "@1 pcm a rate=8 ; rate=1",
            ),
            (
                "@1 pcm a offset= ; x",
                pcm("a", None, 5),
                "@1 pcm a offset=5 ; x",
            ),
            (
                "@1 pcm a rate=9 offset=1 rate=8",
                pcm("a", Some(7), 1),
                "@1 pcm a rate=7 offset=1",
            ),
            (
                "@1 pcm a,rate=9 offset=1",
                pcm("a", None, 1),
                "@1 pcm a offset=1",
            ),
            (
                "@1 pcm \"a.wav\" rate=9 offset=1 ; x",
                pcm("b c.wav", None, 0),
                "@1 pcm \"b c.wav\" ; x",
            ),
            (
                "@1 pcm ; x",
                pcm("b.wav", Some(1), 2),
                "@1 pcm \"b.wav\" rate=1 offset=2 ; x",
            ),
            ("@1 pcm", pcm("", Some(1), 0), "@1 pcm \"\" rate=1"),
            ("@1 pcm a offset=0", pcm("a", None, 0), "@1 pcm a offset=0"),
            ("@1 fm 0", pcm("a", None, 0), "@1 fm 0"),
        ] {
            assert_eq!(write_pcm(text, &values), expected);
        }
    }

    #[test]
    fn removes_a_value_on_a_line_of_its_own() {
        for (text, expected) in [
            (
                "@1 pcm a ; x\r\n rate=9\r\n offset=1",
                "@1 pcm a ; x\r\n offset=1",
            ),
            ("@1 pcm a ; x\n rate=9", "@1 pcm a ; x"),
            ("@1 pcm a ; x\n rate=9, offset=1", "@1 pcm a ; x\n offset=1"),
            (
                "@1 pcm a\n rate=9 ; y\n offset=1",
                "@1 pcm a\n ; y\n offset=1",
            ),
        ] {
            let values = pcm("a", None, read_pcm(text).unwrap().offset);
            assert_eq!(write_pcm(text, &values), expected);
        }
    }

    #[test]
    fn paths_with_quotes_and_backslashes_are_read_back() {
        let values = pcm("ド\"b\\c.wav", None, 0);
        let text = write_pcm("@1 pcm", &values);
        assert_eq!(text, "@1 pcm \"ド\\\"b\\\\c.wav\"");
        assert_eq!(read_pcm(&text), Some(values));
    }
}

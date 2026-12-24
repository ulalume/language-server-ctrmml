//! `#key value` lines.
//!
//! A key ends at whitespace and its case does not matter. The value is the
//! rest of the line, `;` included. Of the lines of one key the last counts.

use serde::{Deserialize, Serialize};

use crate::doc::{CoreTextEdit, Doc, EditRange};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct MetaValue {
    /// In lower case and without the `#`.
    pub key: String,
    /// Without whitespace around it.
    pub value: String,
}

/// The end of the `#key` that `line` starts with, and the value.
pub(crate) fn split_meta_line(line: &str) -> Option<(usize, &str)> {
    let end = line.find(char::is_whitespace).unwrap_or(line.len());
    line.starts_with('#').then(|| (end, line[end..].trim()))
}

fn meta_line(line: &str) -> Option<MetaValue> {
    let (end, value) = split_meta_line(line)?;
    Some(MetaValue {
        key: line[1..end].to_ascii_lowercase(),
        value: value.to_string(),
    })
}

/// The keys of `text` in the order of their first lines, with the values
/// that count.
pub fn meta_values(text: &str) -> Vec<MetaValue> {
    let mut values: Vec<MetaValue> = Vec::new();
    for found in text.lines().filter_map(meta_line) {
        match values.iter_mut().find(|value| value.key == found.key) {
            Some(value) => *value = found,
            None => values.push(found),
        }
    }
    values
}

/// The edits that give `values` to their keys. An empty value removes the
/// lines of its key. New lines follow the last line of these keys, or else
/// start the text.
pub fn set_meta_values(text: &str, values: &[MetaValue]) -> Vec<CoreTextEdit> {
    let doc = Doc::new(text);
    // The lines of these keys: the number, the new value and the old one.
    let mut lines: Vec<(u32, &MetaValue, String)> = Vec::new();
    for index in 0..doc.line_count() {
        if let Some(old) = meta_line(doc.line(index)) {
            let new = values.iter().find(|value| value.key == old.key);
            lines.extend(new.map(|new| (index, new, old.value)));
        }
    }
    let written = |value: &MetaValue| format!("#{} {}", value.key, value.value);
    let is_new = |value: &&MetaValue| {
        !value.value.is_empty() && lines.iter().all(|(_, it, _)| it.key != value.key)
    };
    let mut added: Vec<String> = values.iter().filter(is_new).map(written).collect();

    let mut edits = Vec::new();
    let mut later_keys = Vec::new();
    for (index, new, old_value) in lines.iter().rev() {
        let line = doc.line(*index);
        let mut range = doc.range(*index, 0, line.len());
        let counts = !later_keys.contains(&&new.key);
        later_keys.push(&new.key);
        let mut new_lines = Vec::new();
        if !new.value.is_empty() {
            let is_changed = counts && new.value != *old_value;
            new_lines.push(if is_changed {
                written(new)
            } else {
                line.to_string()
            });
        }
        new_lines.append(&mut added);
        if new_lines.is_empty() && index + 1 < doc.line_count() {
            range.end = doc.range(index + 1, 0, 0).start;
        }
        let mut new_text = new_lines.join("\n");
        // A cursor in the line stays where it is.
        if new_text.starts_with(line) {
            new_text.drain(..line.len());
            range.start = range.end;
        }
        if range.start != range.end || !new_text.is_empty() {
            edits.push(CoreTextEdit { range, new_text });
        }
    }
    if !added.is_empty() {
        edits.push(CoreTextEdit {
            range: EditRange::default(),
            new_text: added.join("\n") + "\n",
        });
    }
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Pos;

    fn meta(values: &[(&str, &str)]) -> Vec<MetaValue> {
        let value = |(key, value): &(&str, &str)| MetaValue {
            key: key.to_string(),
            value: value.to_string(),
        };
        values.iter().map(value).collect()
    }

    /// `text` with the edits for `values` made.
    fn set(text: &str, values: &[(&str, &str)]) -> String {
        let doc = Doc::new(text);
        let offset = |pos: Pos| {
            let above = text.split_inclusive('\n').take(pos.line as usize);
            above.map(str::len).sum::<usize>() + doc.column(pos)
        };
        let mut edits = set_meta_values(text, &meta(values));
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.range.start.line));
        let mut result = text.to_string();
        for CoreTextEdit { range, new_text } in edits {
            result.replace_range(offset(range.start)..offset(range.end), &new_text);
        }
        assert_eq!(
            meta_values(&result)
                .iter()
                .filter(|value| values.iter().any(|(key, _)| *key == value.key))
                .count(),
            values.iter().filter(|(_, value)| !value.is_empty()).count()
        );
        result
    }

    #[test]
    fn the_last_line_of_a_key_counts() {
        let text = concat!(
            "#title One\r\n",
            "#titlefoo\n",
            "#license\tMIT ; x \n",
            "; #composer x\n",
            " #composer x\n",
            "#TITLE  Two\n",
            "#Composer",
        );
        let expected = [
            ("title", "Two"),
            ("titlefoo", ""),
            ("license", "MIT ; x"),
            ("composer", ""),
        ];
        assert_eq!(meta_values(text), meta(&expected));
    }

    #[test]
    fn values_are_written_over_their_lines_and_new_ones_below() {
        let values = [("title", "T"), ("composer", "あ"), ("license", "MIT")];
        for (text, expected) in [
            ("", "#title T\n#composer あ\n#license MIT\n"),
            ("A c\n", "#title T\n#composer あ\n#license MIT\nA c\n"),
            (
                "; x\r\n#license CC0\r\nA c\r\n#Title Old one\r\nB c\r\n",
                "; x\r\n#license MIT\r\nA c\r\n#title T\n#composer あ\r\nB c\r\n",
            ),
            ("#title x", "#title T\n#composer あ\n#license MIT"),
            (
                "#title 1\n#composer い\n#title 2\nA c",
                "#title 1\n#composer あ\n#title T\n#license MIT\nA c",
            ),
        ] {
            assert_eq!(set(text, &values), expected, "{text:?}");
        }
    }

    #[test]
    fn empty_values_remove_every_line_of_their_key() {
        let values = [("title", ""), ("composer", ""), ("license", "MIT")];
        for (text, expected) in [
            ("#title T\nA c\n", "#license MIT\nA c\n"),
            ("#title T", "#license MIT"),
            (
                "#title T\n#composer B\n#license CC0\nA c",
                "#license MIT\nA c",
            ),
            ("A c\n#composer B\n#title T", "A c\n#license MIT"),
            ("A c\n#license CC0\n#title T", "A c\n#license MIT\n"),
            ("#title 1\nA c\n#title 2\nB c", "A c\n#license MIT\nB c"),
        ] {
            assert_eq!(set(text, &values), expected, "{text:?}");
        }
    }

    #[test]
    fn lines_that_have_their_value_stay() {
        let text = "#Title\t T \n#group x\nA c\n";
        assert!(set_meta_values(text, &meta(&[("title", "T"), ("composer", "")])).is_empty());
        let edits = set_meta_values(text, &meta(&[("title", "T"), ("composer", "C")]));
        assert_eq!(
            edits,
            [CoreTextEdit {
                range: EditRange::at(0, 10, 10),
                new_text: "\n#composer C".to_string(),
            }]
        );
    }
}

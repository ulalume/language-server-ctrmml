//! FM patches for an `@N fm` definition.

use std::collections::HashSet;

use super::{kind_of_file, CoreCommand, CoreItem, CoreItemKind, Cursor, FmPatchData, InsertFormat};
use crate::doc::{CoreTextEdit, Doc, EditRange, Pos};
use crate::docs::all_docs;

/// Column `start` is the end of the `fm` keyword. With `hierarchy` the files
/// come first and the patches of one file, the `fragment`, after it.
pub(super) fn items(
    cursor: &Cursor,
    start: usize,
    fragment: Option<&str>,
    hierarchy: bool,
    patches: &[FmPatchData],
) -> Vec<CoreItem> {
    let range = cursor.range_to_end(start);
    let edits = remove_parameters(&cursor.doc, cursor.line_index);
    let patches: Vec<&FmPatchData> = patches
        .iter()
        .filter(|patch| !patch.rel_path.is_empty() && !patch.mml.trim().is_empty())
        .collect();
    let count_in = |file: &str| {
        let in_file = patches.iter().filter(|patch| patch.rel_path == file);
        in_file.count()
    };

    let mut items: Vec<CoreItem> = if let Some(file) = fragment {
        patches
            .iter()
            .filter(|patch| patch.rel_path == file)
            .filter_map(|patch| file_patch_item(patch, range))
            .collect()
    } else if hierarchy {
        let mut files = HashSet::new();
        patches
            .iter()
            .filter(|patch| files.insert(&patch.rel_path))
            .filter_map(|patch| match count_in(&patch.rel_path) {
                1 => patch_item(patch, false, range),
                count => Some(file_item(&patch.rel_path, count, range)),
            })
            .collect()
    } else {
        patches
            .iter()
            .filter_map(|patch| patch_item(patch, count_in(&patch.rel_path) > 1, range))
            .collect()
    };
    if fragment.is_none() && !hierarchy {
        for (index, item) in items.iter_mut().enumerate() {
            item.sort_text = Some(format!("{index:04}"));
        }
    }
    if fragment.is_none() || items.is_empty() {
        items.push(template_item(range));
    }
    for item in &mut items {
        if item.kind != CoreItemKind::File {
            item.additional_edits = edits.clone();
        }
    }
    items
}

/// A patch among those of all files.
fn patch_item(patch: &FmPatchData, shares_file: bool, range: EditRange) -> Option<CoreItem> {
    let path = &patch.rel_path;
    let label = match &patch.name {
        Some(name) if shares_file => format!("{path}: {name}"),
        Some(name) => format!("{path} — {name}"),
        None => path.clone(),
    };
    let detail = patch.name.clone();
    let mut item = CoreItem::new(label, CoreItemKind::Snippet, parameters(&patch.mml)?, range);
    item.insert.as_is = true;
    item.detail = Some(detail.unwrap_or_else(|| kind_of_file(path, "instrument")));
    item.sort_text = Some(path.clone());
    Some(item)
}

/// A patch among those of its file.
fn file_patch_item(patch: &FmPatchData, range: EditRange) -> Option<CoreItem> {
    let path = &patch.rel_path;
    let file_name = path.rsplit('/').next().unwrap_or(path);
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    let label = patch.name.as_deref().unwrap_or(stem);
    let mut item = CoreItem::new(label, CoreItemKind::Value, parameters(&patch.mml)?, range);
    item.insert.as_is = true;
    item.label_description = Some(path.clone());
    item.detail = patch.has_macros.then(|| "[macros]".to_string());
    item.documentation = Some(path.clone());
    item.filter_text = Some(format!("{path}/{label}"));
    item.sort_text = Some(label.to_string());
    Some(item)
}

fn file_item(path: &str, patch_count: usize, range: EditRange) -> CoreItem {
    CoreItem {
        label_description: Some(patch_count.to_string()),
        filter_text: Some(path.to_string()),
        sort_text: Some(path.to_string()),
        command: Some(CoreCommand::TriggerSuggest),
        ..CoreItem::new(path, CoreItemKind::File, format!(" {path}/"), range)
    }
}

fn template_item(range: EditRange) -> CoreItem {
    let label = "Default FM template";
    let template = all_docs().fm_default_template;
    let mut item = CoreItem::new(label, CoreItemKind::Snippet, template, range);
    item.insert.format = InsertFormat::Snippet;
    item.detail = Some("template".to_string());
    item.filter_text = Some(label.to_ascii_lowercase());
    item.sort_text = Some("~default".to_string());
    item
}

/// The definition `mml` without its `@N fm`: the comment of the first line,
/// then the other lines.
fn parameters(mml: &str) -> Option<String> {
    let (header, rows) = mml.split_once('\n')?;
    let comment = header.find(';').map(|at| format!("{}\n", &header[at..]));
    let text = format!(" {}{rows}", comment.unwrap_or_default());
    let mut text = text.as_str();
    while let Some(line) = text.strip_suffix('\n') {
        text = line.strip_suffix('\r').unwrap_or(line);
    }
    Some(text.to_string())
}

/// Deletes the parameter rows below the definition on `line`.
fn remove_parameters(doc: &Doc, line: u32) -> Vec<CoreTextEdit> {
    let start = line + 1;
    let mut last = None;
    for index in start..doc.line_count() {
        let text = doc.line(index).trim_start();
        let is_macro = text.starts_with("; '");
        if text.is_empty() {
            if last.is_some() {
                break;
            }
        } else if is_macro || !text.starts_with(';') {
            if !is_macro && !is_parameter_row(text) {
                break;
            }
            last = Some(index);
        }
    }
    let Some(last) = last else {
        return Vec::new();
    };
    let line_start = |line| Pos { line, character: 0 };
    let end = if last + 1 < doc.line_count() {
        line_start(last + 1)
    } else {
        doc.range(last, 0, doc.line(last).len()).end
    };
    vec![CoreTextEdit {
        range: EditRange::new(line_start(start), end),
        new_text: String::new(),
    }]
}

fn is_parameter_row(line: &str) -> bool {
    let row = line.split(';').next().unwrap_or(line);
    row.chars()
        .all(|ch| ch.is_whitespace() || ch.is_ascii_digit() || "+-,>:|/".contains(ch))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(rel_path: &str, name: Option<&str>, mml: &str) -> FmPatchData {
        FmPatchData {
            rel_path: rel_path.to_string(),
            name: name.map(str::to_string),
            mml: mml.into(),
            has_macros: false,
        }
    }

    fn labels(typed: &str, fragment: Option<&str>, hierarchy: bool) -> Vec<String> {
        let patches = [
            patch("", Some("no path"), "@1 fm\n1"),
            patch("empty.gm", None, " \n"),
            patch("header.gm", None, "@1 fm"),
            patch("bank.gm", Some("Bass"), "@1 fm\n1"),
            patch("bank.gm", None, "@1 fm\n2"),
            patch("one.fui", Some("Lead"), "@1 fm\n3"),
        ];
        let text = format!("@1 fm{typed}");
        let pos = Pos {
            line: 0,
            character: text.len() as u32,
        };
        items(&Cursor::new(&text, pos), 5, fragment, hierarchy, &patches)
            .into_iter()
            .map(|item| item.label)
            .collect()
    }

    #[test]
    fn patches_are_listed_flat_or_by_file() {
        let template = "Default FM template";
        let flat = ["bank.gm: Bass", "bank.gm", "one.fui — Lead", template];
        assert_eq!(labels("", None, false), flat);
        let files = ["bank.gm", "one.fui — Lead", template];
        assert_eq!(labels("", None, true), files);
        let bank = labels(" bank.gm/", Some("bank.gm"), true);
        assert_eq!(bank, ["Bass", "bank"]);
        assert_eq!(labels(" no.gm/", Some("no.gm"), true), [template]);
    }

    #[test]
    fn a_definition_becomes_its_parameters() {
        let text = |mml| parameters(mml);
        assert_eq!(text("@1 fm\n 1 2\r\n\n").as_deref(), Some("  1 2"));
        assert_eq!(text("@1 fm ; A\n1").as_deref(), Some(" ; A\n1"));
        assert_eq!(text("@1 fm"), None);
    }

    #[test]
    fn the_parameter_rows_below_are_replaced() {
        // The end of the deleted range, which starts at line 1.
        for (below, end) in [
            (" 3 0\n 1,2\nA c", Some((3, 0))),
            ("3 0\n31 1", Some((2, 4))),
            ("; note\n\n 3 0\n\n 1", Some((4, 0))),
            (" 3 0 ; c\n; 'tl1 +1'\n; end\n@2 fm", Some((3, 0))),
            ("A c", None),
            ("@2 fm\n1", None),
            ("1 c\n1", None),
            ("", None),
        ] {
            let text = format!("@1 fm\n{below}");
            let edits = remove_parameters(&Doc::new(&text), 0);
            let actual = edits.first().map(|edit| {
                assert_eq!((edit.range.start.line, edit.range.start.character), (1, 0));
                (edit.range.end.line, edit.range.end.character)
            });
            assert_eq!(actual, end, "{below:?}");
        }
    }
}

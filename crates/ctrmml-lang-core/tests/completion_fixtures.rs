//! Runs `completion_fixtures/*.json`; the README there describes the format.

use ctrmml_lang_core::{completion_plan, completion_resolve, CompletionPlan, CoreItem, Pos};
use serde_json::{json, Value};

/// `item` with the field names and the flat ranges of the fixtures.
fn flat_item(item: &CoreItem, cursor_line: u32) -> Value {
    let range = item.edit_range;
    assert_eq!(
        (range.start.line, range.end.line),
        (cursor_line, cursor_line)
    );
    let mut flat = json!(item);
    flat["range"] = json!({
        "start_character": range.start.character,
        "end_character": range.end.character,
    });
    flat["additional_edits"] = item
        .additional_edits
        .iter()
        .map(|edit| {
            json!({
                "start_line": edit.range.start.line,
                "start_character": edit.range.start.character,
                "end_line": edit.range.end.line,
                "end_character": edit.range.end.character,
                "new_text": edit.new_text,
            })
        })
        .collect();
    flat["insert"] = json!(item.insert.text);
    flat["insert_format"] = json!(item.insert.format);
    flat
}

fn check_item(id: &str, expected: &Value, actual: &Value) {
    for (key, value) in expected.as_object().unwrap() {
        match key.as_str() {
            "index" => {}
            "documentation_contains" => {
                let documentation = actual["documentation"].as_str().unwrap_or("");
                let part = value.as_str().unwrap();
                assert!(documentation.contains(part), "{id}: {documentation}");
            }
            "assert_absent" => {
                for field in value.as_array().unwrap() {
                    assert_eq!(
                        actual.get(field.as_str().unwrap()),
                        Some(&Value::Null),
                        "{id}"
                    );
                }
            }
            _ => assert_eq!(actual.get(key), Some(value), "{id}: {key} of {actual}"),
        }
    }
}

fn check_case(id: &str, case: &Value) {
    let doc = case["doc"].as_str().unwrap();
    let pos: Pos = serde_json::from_value(case["pos"].clone()).unwrap();
    let settings = case.get("settings").cloned().unwrap_or(json!({}));
    let settings = serde_json::from_value(settings).unwrap();
    let expect = &case["expect"];

    let plan = completion_plan(doc, pos, None, &settings);
    let needs = match json!(plan)["needs"].take() {
        Value::Object(request) => json!(request.keys().next()),
        request => request,
    };
    let expected_plan = match &expect["plan"] {
        Value::String(done) if done == "done" => &Value::Null,
        plan => &plan["needs"],
    };
    assert_eq!(&needs, expected_plan, "{id}");
    let list = match (plan, case.get("data")) {
        (CompletionPlan::Done(list), _) => list,
        (_, Some(data)) => {
            let data = serde_json::from_value(data.clone()).unwrap();
            completion_resolve(doc, pos, None, &settings, data)
        }
        (_, None) => return assert_eq!(expect.as_object().unwrap().len(), 1, "{id}"),
    };

    assert_eq!(json!(list.is_incomplete), expect["is_incomplete"], "{id}");
    let items: Vec<Value> = list
        .items
        .iter()
        .map(|item| flat_item(item, pos.line))
        .collect();
    if let Some(expected) = expect.get("items") {
        let expected = expected.as_array().unwrap();
        assert_eq!(items.len(), expected.len(), "{id}");
        for (expected, actual) in expected.iter().zip(&items) {
            check_item(id, expected, actual);
        }
    } else {
        assert_eq!(json!(items.len()), expect["count"], "{id}");
        for expected in expect["items_spot"].as_array().unwrap() {
            let index = expected["index"].as_u64().unwrap() as usize;
            check_item(id, expected, &items[index]);
        }
    }
}

#[test]
fn completion_fixtures() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/completion_fixtures");
    let mut cases = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            let text = std::fs::read_to_string(&path).unwrap();
            let file: Vec<Value> = serde_json::from_str(&text).unwrap();
            for case in &file {
                check_case(case["name"].as_str().unwrap(), case);
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 78);
}

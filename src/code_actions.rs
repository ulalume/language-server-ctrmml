//! Code actions: transposing a selection, filling a measure, and the
//! playback, export and link commands for clients without a menu of them.
//!
//! Filling a measure needs the cursor's compiled tick from `ctrmml-cmd
//! find-cursor-tick`, so its edit is built only when needed. What a fill
//! inserts is decided in `ctrmml_lang_core::fill_measure`.

use ctrmml_lang_core::{
    fill_measure_edit, fill_measure_plan, transpose_selection, utf16_character_to_byte_offset,
    CursorTickData, Direction, EditRange,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tower_lsp::lsp_types::{
    CodeAction, CodeActionContext, CodeActionKind, CodeActionParams, CodeActionTriggerKind,
    Command, Position, Range, Url, WorkspaceEdit,
};

use crate::backend::Backend;
use crate::commands::{
    CMD_EXPORT_VGM, CMD_EXPORT_WAV, CMD_MDSLINK_MENU, CMD_PLAY, CMD_PLAY_FROM_CURSOR,
    CMD_QUICKROM_MENU, CMD_STOP, COMMANDS,
};
use crate::convert::{core_pos, lsp_edit, workspace_edit};
use crate::ctrmml_cmd::run_ctrmml_cmd;
use crate::utils::{line_at, uri_to_path};

impl Backend {
    pub(crate) async fn code_actions(&self, params: CodeActionParams) -> Vec<CodeAction> {
        let uri = &params.text_document.uri;
        let (range, start) = (params.range, params.range.start);
        let session = self.session();
        let mut actions = Vec::new();
        if session.init.client.command_code_actions {
            actions.extend(command_actions(uri, start));
        }
        let Some(text) = self.open_text(uri.as_str()).await else {
            return actions;
        };
        if range.start != range.end {
            for direction in [Direction::Up, Direction::Down] {
                actions.extend(transpose_action(uri, range, &text, direction));
            }
        }
        // Running `ctrmml-cmd` on every cursor move would be too much, so
        // the edit waits for a resolve or an explicit request.
        if let Some(mut action) = fill_measure_action(&text, start, None) {
            let target = FillMeasureTarget {
                uri: uri.clone(),
                line: start.line,
                character: start.character,
            };
            if session.supports_code_action_resolve {
                action.data = Some(json!(ActionData::FillMeasure(target)));
                actions.push(action);
            } else if is_explicit_request(&params.context) {
                if let Some((edit, closes_only)) = self.fill_measure(&target, &text).await {
                    actions.extend(fill_measure_action(&text, start, Some(closes_only)).map(
                        |action| CodeAction {
                            edit: Some(edit),
                            ..action
                        },
                    ));
                }
            }
        }
        actions
    }

    pub(crate) async fn resolve_code_action(&self, mut action: CodeAction) -> CodeAction {
        let data = action.data.clone().unwrap_or_default();
        if let Ok(ActionData::FillMeasure(target)) = serde_json::from_value(data) {
            if let Some(text) = self.document_text(target.uri.as_str()).await {
                action.edit = self
                    .fill_measure(&target, &text)
                    .await
                    .map(|(edit, _)| edit);
            }
        }
        action
    }

    /// The edit filling the measure, and whether it only closes a full
    /// measure. `None` when the position cannot take a fill or the song
    /// does not compile.
    async fn fill_measure(
        &self,
        target: &FillMeasureTarget,
        text: &str,
    ) -> Option<(WorkspaceEdit, bool)> {
        let (line, character) = (target.line, target.character);
        fill_measure_plan(text, line, character)?;
        let position = Position::new(line, character);
        let timing = self.cursor_tick(&target.uri, text, position).await?;
        let fill = fill_measure_edit(text, line, character, timing.tick, timing.ppqn)?;
        let edit = workspace_edit(&target.uri, lsp_edit(fill.edit));
        Some((edit, fill.rests.is_empty()))
    }

    /// Ask `ctrmml-cmd` for the compiled tick and PPQN at a position.
    /// Compilation failures and positions without an event are ordinary
    /// absence.
    pub(crate) async fn cursor_tick(
        &self,
        uri: &Url,
        text: &str,
        position: Position,
    ) -> Option<CursorTickData> {
        /// JSON payload from `ctrmml-cmd find-cursor-tick`. The tick is
        /// negative when there is none.
        #[derive(Deserialize)]
        struct Response {
            cursor_tick: u32,
            ppqn: u32,
        }

        let cmd_path = self.command_path().await.ok()?;
        let path = uri_to_path(uri.as_str());
        let line = line_at(text, position.line);
        let column = utf16_character_to_byte_offset(line, position.character);
        let output = run_ctrmml_cmd(&cmd_path, "find-cursor-tick", Some(text), |cmd| {
            cmd.arg("--stdin");
            if let Some(path) = path {
                cmd.arg("--path").arg(path);
            }
            cmd.args(["--line", &position.line.to_string()]);
            cmd.args(["--col", &column.to_string()]);
        })
        .await
        .ok()?;
        if !output.status.success() {
            return None;
        }
        let response: Response = serde_json::from_slice(&output.stdout).ok()?;
        Some(CursorTickData {
            tick: response.cursor_tick,
            ppqn: response.ppqn,
        })
    }
}

/// What `codeAction/resolve` needs, kept in the action's `data`.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ActionData {
    FillMeasure(FillMeasureTarget),
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct FillMeasureTarget {
    uri: Url,
    line: u32,
    character: u32,
}

/// The fill-measure action at a position, without its edit. Once the edit
/// is known, `closes_only` tells whether it only closes a full measure.
fn fill_measure_action(
    text: &str,
    position: Position,
    closes_only: Option<bool>,
) -> Option<CodeAction> {
    let plan = fill_measure_plan(text, position.line, position.character)?;
    let what = match closes_only {
        _ if plan.after_bar_line => "insert empty measure",
        None => "fill measure",
        Some(true) => "close measure",
        Some(false) => "fill measure with rests",
    };
    Some(CodeAction {
        title: format!("ctrmml: {what} ({}/{})", plan.numerator, plan.denominator),
        kind: Some(CodeActionKind::REFACTOR_REWRITE),
        ..CodeAction::default()
    })
}

/// Transpose the selection by a semitone. `None` when it has no notes.
fn transpose_action(
    uri: &Url,
    range: Range,
    text: &str,
    direction: Direction,
) -> Option<CodeAction> {
    let selection = EditRange::new(core_pos(range.start), core_pos(range.end));
    let edit = transpose_selection(text, selection, direction)?;
    let direction = match direction {
        Direction::Up => "up",
        Direction::Down => "down",
    };
    Some(CodeAction {
        title: format!("ctrmml: transpose {direction} (semitone)"),
        kind: Some(CodeActionKind::REFACTOR_REWRITE),
        edit: Some(workspace_edit(uri, lsp_edit(edit))),
        ..CodeAction::default()
    })
}

fn command_actions(uri: &Url, start: Position) -> impl Iterator<Item = CodeAction> {
    let uri = json!(uri);
    [
        (CMD_PLAY, vec![uri.clone()]),
        (
            CMD_PLAY_FROM_CURSOR,
            vec![uri.clone(), json!(start.line), json!(start.character)],
        ),
        (CMD_STOP, Vec::new()),
        (CMD_EXPORT_VGM, vec![uri.clone()]),
        (CMD_EXPORT_WAV, vec![uri.clone()]),
        (CMD_QUICKROM_MENU, vec![uri.clone()]),
        (CMD_MDSLINK_MENU, vec![uri]),
    ]
    .into_iter()
    .map(|(id, arguments)| {
        let title = COMMANDS
            .iter()
            .find_map(|(known, title)| (*known == id).then_some(*title))
            .unwrap_or(id);
        CodeAction {
            title: title.to_string(),
            command: Some(Command {
                title: title.to_string(),
                command: id.to_string(),
                arguments: (!arguments.is_empty()).then_some(arguments),
            }),
            ..CodeAction::default()
        }
    })
}

/// Whether the user asked for code actions (rather than the client asking
/// on a cursor move), or asked for refactorings by kind.
fn is_explicit_request(context: &CodeActionContext) -> bool {
    let rewrite = CodeActionKind::REFACTOR_REWRITE;
    let rewrite = rewrite.as_str();
    context.trigger_kind == Some(CodeActionTriggerKind::INVOKED)
        || context.only.as_ref().is_some_and(|kinds| {
            kinds.iter().any(|kind| {
                let kind = kind.as_str();
                rewrite == kind || rewrite.starts_with(&format!("{kind}."))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_measure_runs_on_explicit_requests_only() {
        let context = |trigger_kind, only: Option<Vec<CodeActionKind>>| CodeActionContext {
            diagnostics: Vec::new(),
            only,
            trigger_kind,
        };
        assert!(!is_explicit_request(&context(
            Some(CodeActionTriggerKind::AUTOMATIC),
            None
        )));
        assert!(!is_explicit_request(&context(None, None)));
        assert!(is_explicit_request(&context(
            Some(CodeActionTriggerKind::INVOKED),
            None
        )));
        assert!(is_explicit_request(&context(
            None,
            Some(vec![CodeActionKind::REFACTOR])
        )));
        assert!(!is_explicit_request(&context(
            None,
            Some(vec![CodeActionKind::QUICKFIX])
        )));
    }

    fn transposed(text: &str, range: Range) -> Option<String> {
        let uri = Url::parse("file:///song.mml").expect("uri");
        let action = transpose_action(&uri, range, text, Direction::Up)?;
        let mut changes = action.edit?.changes?;
        let edit = changes.remove(&uri)?.pop()?;
        assert_eq!(edit.range, range);
        Some(edit.new_text)
    }

    #[test]
    fn transpose_selection_counts_utf16_units() {
        // `あ` is one UTF-16 unit and three bytes.
        let range = Range {
            start: Position::new(0, 9),
            end: Position::new(0, 11),
        };
        assert_eq!(transposed("A 'あ' o4 cd\n", range).as_deref(), Some("c+d+"));
    }

    #[test]
    fn fill_measure_titles_follow_the_bar_position_and_the_edit() {
        let title = |text, character, closes_only| {
            fill_measure_action(text, Position::new(0, character), closes_only)
                .map(|action| action.title)
                .expect("action")
        };
        for closes_only in [None, Some(true)] {
            assert_eq!(
                title("A o4 cdef |\n", 11, closes_only),
                "ctrmml: insert empty measure (4/4)"
            );
        }
        for (closes_only, expected) in [
            (None, "ctrmml: fill measure (4/4)"),
            (Some(true), "ctrmml: close measure (4/4)"),
            (Some(false), "ctrmml: fill measure with rests (4/4)"),
        ] {
            assert_eq!(title("A o4 cdef\n", 9, closes_only), expected);
        }
        let position = Position::new(1, 8);
        assert!(fill_measure_action("#timesig no\nA cdef |\n", position, None).is_none());
    }
}

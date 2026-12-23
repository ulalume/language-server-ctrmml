//! `ctrmml_lang_core` values as LSP types.

use std::collections::HashMap;

use ctrmml_lang_core::completion::{CoreCommand, CoreItem, CoreItemKind, InsertFormat};
use ctrmml_lang_core::{CoreTextEdit, EditRange, Pos, SymbolKind as CoreSymbolKind};
use serde_json::Value;
use tower_lsp::lsp_types::{
    CodeLens, Command, CompletionItem, CompletionItemKind, CompletionItemLabelDetails,
    CompletionTextEdit, DocumentSymbol, Documentation, InsertTextFormat, InsertTextMode, Position,
    Range, SymbolKind, TextEdit, Url, WorkspaceEdit,
};

pub(crate) fn core_pos(position: Position) -> Pos {
    Pos {
        line: position.line,
        character: position.character,
    }
}

pub(crate) fn lsp_range(range: EditRange) -> Range {
    Range {
        start: Position::new(range.start.line, range.start.character),
        end: Position::new(range.end.line, range.end.character),
    }
}

pub(crate) fn lsp_edit(edit: CoreTextEdit) -> TextEdit {
    TextEdit::new(lsp_range(edit.range), edit.new_text)
}

pub(crate) fn workspace_edit(uri: &Url, edit: TextEdit) -> WorkspaceEdit {
    WorkspaceEdit::new(HashMap::from([(uri.clone(), vec![edit])]))
}

/// The lens at the start of its line. Its command gets the document's URI
/// as the first argument.
pub(crate) fn lsp_code_lens(uri: &Url, lens: ctrmml_lang_core::CodeLens) -> CodeLens {
    let start = Position::new(lens.line, 0);
    let arguments = lens.command_id.is_some().then(|| {
        std::iter::once(uri.to_string())
            .chain(lens.arguments)
            .map(Value::String)
            .collect()
    });
    CodeLens {
        range: Range::new(start, start),
        command: Some(Command {
            title: lens.title,
            command: lens.command_id.unwrap_or_default(),
            arguments,
        }),
        data: None,
    }
}

pub(crate) fn lsp_completion_item(item: CoreItem, supports_as_is: bool) -> CompletionItem {
    CompletionItem {
        label: item.label,
        label_details: item
            .label_description
            .map(|description| CompletionItemLabelDetails {
                detail: None,
                description: Some(description),
            }),
        kind: Some(match item.kind {
            CoreItemKind::Function => CompletionItemKind::FUNCTION,
            CoreItemKind::Keyword => CompletionItemKind::KEYWORD,
            CoreItemKind::Value => CompletionItemKind::VALUE,
            CoreItemKind::Property => CompletionItemKind::PROPERTY,
            CoreItemKind::TypeParameter => CompletionItemKind::TYPE_PARAMETER,
            CoreItemKind::Struct => CompletionItemKind::STRUCT,
            CoreItemKind::File => CompletionItemKind::FILE,
            CoreItemKind::Snippet => CompletionItemKind::SNIPPET,
            CoreItemKind::Text => CompletionItemKind::TEXT,
        }),
        detail: item.detail,
        documentation: item.documentation.map(Documentation::String),
        insert_text_format: (item.insert.format == InsertFormat::Snippet)
            .then_some(InsertTextFormat::SNIPPET),
        insert_text_mode: (item.insert.as_is && supports_as_is).then_some(InsertTextMode::AS_IS),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
            lsp_range(item.edit_range),
            item.insert.text,
        ))),
        additional_text_edits: (!item.additional_edits.is_empty())
            .then(|| item.additional_edits.into_iter().map(lsp_edit).collect()),
        filter_text: item.filter_text,
        sort_text: item.sort_text,
        preselect: Some(item.preselect),
        command: item.command.map(|command| match command {
            CoreCommand::TriggerSuggest => Command {
                title: "Trigger suggest".to_string(),
                command: "editor.action.triggerSuggest".to_string(),
                arguments: None,
            },
        }),
        ..CompletionItem::default()
    }
}

#[allow(deprecated)] // The `deprecated` field has to be named.
pub(crate) fn lsp_document_symbol(symbol: ctrmml_lang_core::DocumentSymbol) -> DocumentSymbol {
    DocumentSymbol {
        name: symbol.name,
        detail: symbol.detail,
        kind: match symbol.kind {
            CoreSymbolKind::Meta => SymbolKind::PROPERTY,
            CoreSymbolKind::Instrument => SymbolKind::STRUCT,
            CoreSymbolKind::Envelope => SymbolKind::ARRAY,
            CoreSymbolKind::Track => SymbolKind::FUNCTION,
        },
        tags: None,
        deprecated: None,
        range: lsp_range(symbol.range),
        selection_range: lsp_range(symbol.selection_range),
        children: None,
    }
}

#[cfg(test)]
mod tests {
    use ctrmml_lang_core::completion::InsertSpec;
    use ctrmml_lang_core::document_symbols;

    use super::*;

    fn core_item(kind: CoreItemKind) -> CoreItem {
        CoreItem {
            label: "item".to_string(),
            label_description: None,
            kind,
            detail: None,
            documentation: None,
            insert: InsertSpec {
                text: "value".to_string(),
                format: InsertFormat::PlainText,
                as_is: false,
            },
            filter_text: None,
            sort_text: None,
            preselect: false,
            edit_range: EditRange::new(Pos::default(), Pos::default()),
            additional_edits: Vec::new(),
            command: None,
        }
    }

    #[test]
    fn completion_item_maps_all_transport_fields() {
        let mut item = core_item(CoreItemKind::Snippet);
        item.label_description = Some("inline detail".to_string());
        item.detail = Some("detail".to_string());
        item.documentation = Some("literal *plain* text".to_string());
        item.insert = InsertSpec {
            text: "  ${1:value}".to_string(),
            format: InsertFormat::Snippet,
            as_is: true,
        };
        item.filter_text = Some("filter".to_string());
        item.sort_text = Some("001".to_string());
        item.preselect = true;
        item.edit_range = EditRange::new(
            Pos {
                line: 2,
                character: 3,
            },
            Pos {
                line: 2,
                character: 7,
            },
        );
        item.additional_edits.push(CoreTextEdit {
            range: EditRange::new(
                Pos {
                    line: 3,
                    character: 0,
                },
                Pos {
                    line: 4,
                    character: 0,
                },
            ),
            new_text: String::new(),
        });
        item.command = Some(CoreCommand::TriggerSuggest);

        let mapped = lsp_completion_item(item, true);
        assert_eq!(mapped.insert_text, None);
        assert_eq!(mapped.kind, Some(CompletionItemKind::SNIPPET));
        assert_eq!(mapped.insert_text_format, Some(InsertTextFormat::SNIPPET));
        assert_eq!(mapped.insert_text_mode, Some(InsertTextMode::AS_IS));
        assert_eq!(mapped.preselect, Some(true));
        assert_eq!(
            mapped.documentation,
            Some(Documentation::String("literal *plain* text".to_string()))
        );
        assert_eq!(
            mapped.label_details.and_then(|details| details.description),
            Some("inline detail".to_string())
        );
        assert_eq!(
            mapped.additional_text_edits.expect("additional edit").len(),
            1
        );
        assert_eq!(
            mapped.command.expect("trigger command").command,
            "editor.action.triggerSuggest"
        );
        let CompletionTextEdit::Edit(edit) = mapped.text_edit.expect("primary edit") else {
            panic!("expected simple text edit");
        };
        assert_eq!(edit.range.start, Position::new(2, 3));
        assert_eq!(edit.range.end, Position::new(2, 7));
        assert_eq!(edit.new_text, "  ${1:value}");
    }

    #[test]
    fn completion_item_omits_unsupported_as_is_and_plain_format() {
        let mut item = core_item(CoreItemKind::Text);
        item.insert.as_is = true;
        let mapped = lsp_completion_item(item, false);
        assert_eq!(mapped.insert_text_format, None);
        assert_eq!(mapped.insert_text_mode, None);
        assert_eq!(mapped.additional_text_edits, None);
    }

    #[test]
    fn document_symbols_map_to_lsp_kinds() {
        let symbols: Vec<DocumentSymbol> = document_symbols("#title x\n@1 fm\n@M1 0\nA c\n")
            .into_iter()
            .map(lsp_document_symbol)
            .collect();
        let kinds: Vec<SymbolKind> = symbols.iter().map(|symbol| symbol.kind).collect();
        assert_eq!(
            kinds,
            [
                SymbolKind::PROPERTY,
                SymbolKind::STRUCT,
                SymbolKind::ARRAY,
                SymbolKind::FUNCTION
            ]
        );
        assert_eq!(symbols[1].selection_range.end, Position::new(1, 2));
    }
}

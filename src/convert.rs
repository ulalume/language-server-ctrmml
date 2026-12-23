//! `ctrmml_lang_core` values as LSP types.

use ctrmml_lang_core::EditRange;
use tower_lsp::lsp_types::{Position, Range};

pub(crate) fn lsp_range(range: EditRange) -> Range {
    Range {
        start: Position::new(range.start.line, range.start.character),
        end: Position::new(range.end.line, range.end.character),
    }
}

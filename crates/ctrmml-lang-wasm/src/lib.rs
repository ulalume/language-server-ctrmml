//! JavaScript API of `ctrmml-lang-core`. Lines are 0-based and columns are
//! 0-based UTF-16 units, except where noted.
use ctrmml_lang_core as core;
use ctrmml_lang_core::{
    byte_offset_to_utf16_character as to16, utf16_character_to_byte_offset as to8,
    BorrowedLinesModel, LineReader as _,
};
use serde::{de::DeserializeOwned, Serialize};
use wasm_bindgen::prelude::*;

type Js = Result<JsValue, JsError>;

fn out<T: Serialize>(value: &T) -> Js {
    Ok(value.serialize(&serde_wasm_bindgen::Serializer::json_compatible())?)
}
fn arg<T: DeserializeOwned>(value: JsValue) -> Result<T, JsError> {
    Ok(serde_wasm_bindgen::from_value(value)?)
}

#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[wasm_bindgen(unchecked_return_type = "AllDocs")]
pub fn docs() -> Js {
    out(&core::docs::all_docs())
}

#[wasm_bindgen(js_name = hoverAt, unchecked_return_type = "HoverInfo | null")]
pub fn hover_at(text: &str, line: u32, character: u32) -> Js {
    out(&core::hover_at_utf16(text, line, character))
}

#[wasm_bindgen(js_name = definitionAt, unchecked_return_type = "EditRange | null")]
pub fn definition_at(text: &str, line: u32, character: u32) -> Js {
    out(&core::definition_at(text, line, character))
}

#[wasm_bindgen(js_name = documentSymbols, unchecked_return_type = "DocumentSymbol[]")]
pub fn document_symbols(text: &str) -> Js {
    out(&core::document_symbols(text))
}

#[wasm_bindgen(js_name = codeLens, unchecked_return_type = "CodeLens[]")]
pub fn code_lens(
    text: &str,
    #[wasm_bindgen(unchecked_param_type = "CodeLensConfig")] config: JsValue,
) -> Js {
    out(&core::code_lens_with_config(text, arg(config)?))
}

#[wasm_bindgen(js_name = completionPlan, unchecked_return_type = "CompletionPlan")]
pub fn completion_plan(
    text: &str,
    line: u32,
    character: u32,
    trigger: &str,
    #[wasm_bindgen(unchecked_param_type = "CompletionSettings")] settings: JsValue,
) -> Js {
    out(&core::completion_plan(
        text,
        core::Pos { line, character },
        trigger.chars().next(),
        &arg(settings)?,
    ))
}

#[wasm_bindgen(js_name = completionResolve, unchecked_return_type = "CoreCompletionList")]
pub fn completion_resolve(
    text: &str,
    line: u32,
    character: u32,
    trigger: &str,
    #[wasm_bindgen(unchecked_param_type = "CompletionSettings")] settings: JsValue,
    #[wasm_bindgen(unchecked_param_type = "DataPayload")] data: JsValue,
) -> Js {
    out(&core::completion_resolve(
        text,
        core::Pos { line, character },
        trigger.chars().next(),
        &arg(settings)?,
        arg(data)?,
    ))
}

#[wasm_bindgen(js_name = extractInstrumentBlock, unchecked_return_type = "ExtractedBlock | null")]
pub fn extract_instrument_block(text: &str, line: u32, instrument_type: &str) -> Js {
    out(&core::InstrumentType::parse(instrument_type)
        .and_then(|ty| core::extract_instrument_block(text, line, ty)))
}

#[wasm_bindgen(js_name = buildPreviewMml)]
pub fn build_preview_mml(
    text: &str,
    #[wasm_bindgen(unchecked_param_type = "ExtractedBlock")] block: JsValue,
    channel: &str,
) -> Result<String, JsError> {
    Ok(core::build_preview_mml(text, &arg(block)?, channel))
}

#[wasm_bindgen(js_name = previewNoteAt, unchecked_return_type = "PreviewNoteHit | null")]
pub fn preview_note_at(text: &str, line: u32, character: u32, typed: &str) -> Js {
    let model = BorrowedLinesModel::from_text(text);
    let row = model.get_line_content(line + 1);
    out(&typed
        .chars()
        .next()
        .and_then(|c| core::preview_note_at(text, line, to8(row, character) as u32, c))
        .map(|mut hit| {
            hit.pulse_start = to16(row, hit.pulse_start as usize);
            hit.pulse_end = to16(row, hit.pulse_end as usize);
            hit
        }))
}

#[wasm_bindgen(js_name = cursorContext, unchecked_return_type = "CursorContext")]
pub fn cursor_context(text: &str, line: u32, character: u32) -> Js {
    out(&core::cursor_context(text, line, character))
}

#[wasm_bindgen(js_name = checkReportToDiagnostics, unchecked_return_type = "CheckDiagnostic[]")]
pub fn check_report_to_diagnostics(text: &str, report: JsValue) -> Js {
    out(&core::check_report_to_diagnostics(text, &arg(report)?))
}

#[wasm_bindgen(js_name = scanTimeSignature, unchecked_return_type = "TimeSignature | null")]
pub fn scan_time_signature(text: &str) -> Js {
    out(&core::scan_time_signature(text))
}

#[wasm_bindgen(js_name = fillMeasurePlan, unchecked_return_type = "FillMeasurePlan | null")]
pub fn fill_measure_plan(text: &str, line: u32, character: u32) -> Js {
    out(&core::fill_measure_plan(text, line, character))
}

#[wasm_bindgen(js_name = fillMeasureEdit, unchecked_return_type = "FillMeasureEdit | null")]
pub fn fill_measure_edit(text: &str, line: u32, character: u32, tick: u32, ppqn: u32) -> Js {
    out(&core::fill_measure_edit(text, line, character, tick, ppqn))
}

#[wasm_bindgen(js_name = psgTokens, unchecked_return_type = "PsgToken[] | null")]
pub fn psg_tokens(text: &str) -> Js {
    out(&core::psg_tokens(text))
}

#[wasm_bindgen(js_name = findFmBlockAt, unchecked_return_type = "InstrumentBlock | null")]
pub fn find_fm_block_at(text: &str, line: u32) -> Js {
    out(&core::find_fm_block_at(
        &BorrowedLinesModel::from_text(text),
        line,
    ))
}

#[wasm_bindgen(js_name = findPsgBlockAt, unchecked_return_type = "InstrumentBlock | null")]
pub fn find_psg_block_at(text: &str, line: u32) -> Js {
    out(&core::find_psg_block_at(
        &BorrowedLinesModel::from_text(text),
        line,
    ))
}

#[wasm_bindgen(js_name = parseLeadingTrackSelector, unchecked_return_type = "LeadingTrackSelector | null")]
pub fn parse_leading_track_selector(line: &str) -> Js {
    out(&core::parse_leading_track_selector(line).map(|mut s| {
        s.end = to16(line, s.end) as usize;
        for span in &mut s.spans {
            span.start = to16(line, span.start) as usize;
            span.end = to16(line, span.end) as usize;
        }
        s
    }))
}

/// Lines and columns are 1-based.
#[wasm_bindgen(unchecked_return_type = "TransposeEdit | null")]
pub fn transpose(
    text: &str,
    start_line: u32,
    start_column: u32,
    end_line: u32,
    end_column: u32,
    up: bool,
) -> Js {
    let model = BorrowedLinesModel::from_text(text);
    let b = |line, col: u32| to8(model.get_line_content(line), col - 1) as u32 + 1;
    let u = |line, col: u32| to16(model.get_line_content(line), col as usize - 1) + 1;
    let sel = core::Selection {
        start_line_number: start_line,
        start_column: b(start_line, start_column),
        end_line_number: end_line,
        end_column: b(end_line, end_column),
    };
    out(&core::transpose_selection(
        &model,
        sel,
        if up {
            core::Direction::Up
        } else {
            core::Direction::Down
        },
    )
    .map(|mut e| {
        e.start_column = u(e.start_line_number, e.start_column);
        e.end_column = u(e.end_line_number, e.end_column);
        e
    }))
}

#[wasm_bindgen(js_name = utf16Column)]
pub fn utf16_column(line: &str, byte_col: u32) -> u32 {
    to16(line, byte_col as usize)
}
#[wasm_bindgen(js_name = byteColumn)]
pub fn byte_column(line: &str, utf16_col: u32) -> u32 {
    to8(line, utf16_col) as u32
}

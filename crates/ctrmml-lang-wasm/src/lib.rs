//! JavaScript API of `ctrmml-lang-core`. Lines are 0-based and columns are
//! 0-based UTF-16 units.

use ctrmml_lang_core as core;
use ctrmml_lang_core::{
    byte_offset_to_utf16_character as to16, utf16_character_to_byte_offset as to8, Direction,
    EditRange, Pos,
};
use serde::{de::DeserializeOwned, Serialize};
use wasm_bindgen::prelude::*;

type Js = Result<JsValue, JsError>;

#[wasm_bindgen(typescript_custom_section)]
const PSG_TOKEN: &str = "export type PsgToken = PsgTokenKind & { range: EditRange };";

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
    out(core::docs::all_docs())
}

#[wasm_bindgen(js_name = hoverAt, unchecked_return_type = "HoverInfo | null")]
pub fn hover_at(text: &str, line: u32, character: u32) -> Js {
    out(&core::hover_at(text, line, character))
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
    out(&core::code_lens(text, arg(config)?))
}

#[wasm_bindgen(js_name = completionPlan, unchecked_return_type = "CompletionPlan")]
pub fn completion_plan(
    text: &str,
    line: u32,
    character: u32,
    #[wasm_bindgen(unchecked_param_type = "CompletionSettings")] settings: JsValue,
) -> Js {
    out(&core::completion_plan(
        text,
        Pos { line, character },
        &arg(settings)?,
    ))
}

#[wasm_bindgen(js_name = completionResolve, unchecked_return_type = "CoreCompletionList")]
pub fn completion_resolve(
    text: &str,
    line: u32,
    character: u32,
    #[wasm_bindgen(unchecked_param_type = "CompletionSettings")] settings: JsValue,
    #[wasm_bindgen(unchecked_param_type = "DataPayload")] data: JsValue,
) -> Js {
    out(&core::completion_resolve(
        text,
        Pos { line, character },
        &arg(settings)?,
        arg(data)?,
    ))
}

#[wasm_bindgen(unchecked_return_type = "Instrument[]")]
pub fn instruments(text: &str) -> Js {
    out(&core::instruments(text))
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

#[wasm_bindgen(js_name = pcmPaths, unchecked_return_type = "string[]")]
pub fn pcm_paths(text: &str) -> Js {
    out(&core::pcm_paths(text))
}

#[wasm_bindgen(js_name = freeInstrumentNumber)]
pub fn free_instrument_number(text: &str, from: u32) -> u32 {
    core::free_instrument_number(text, from)
}

#[wasm_bindgen(js_name = renumberInstrument)]
pub fn renumber_instrument(definition: &str, number: u32) -> String {
    core::renumber_instrument(definition, number)
}

#[wasm_bindgen(js_name = metaValues, unchecked_return_type = "MetaValue[]")]
pub fn meta_values(text: &str) -> Js {
    out(&core::meta_values(text))
}

#[wasm_bindgen(js_name = setMetaValues, unchecked_return_type = "CoreTextEdit[]")]
pub fn set_meta_values(
    text: &str,
    #[wasm_bindgen(unchecked_param_type = "MetaValue[]")] values: JsValue,
) -> Js {
    out(&core::set_meta_values(text, &arg::<Vec<_>>(values)?))
}

#[wasm_bindgen(js_name = noteSong, unchecked_return_type = "string | null")]
pub fn note_song(
    text: &str,
    line: u32,
    character: u32,
    track: u32,
    instrument: u32,
    midi: u32,
) -> Js {
    let position = Pos { line, character };
    out(&core::note_song(text, position, track, instrument, midi))
}

#[wasm_bindgen(js_name = previewNoteAt, unchecked_return_type = "PreviewNoteHit | null")]
pub fn preview_note_at(text: &str, line: u32, character: u32, typed: &str) -> Js {
    out(&typed
        .chars()
        .next()
        .and_then(|typed| core::preview_note_at(text, line, character, typed)))
}

#[wasm_bindgen(js_name = cursorContext, unchecked_return_type = "CursorContext | null")]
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

#[wasm_bindgen(js_name = readPcm, unchecked_return_type = "PcmDefinition | null")]
pub fn read_pcm(definition: &str) -> Js {
    out(&core::read_pcm(definition))
}

#[wasm_bindgen(js_name = writePcm)]
pub fn write_pcm(
    definition: &str,
    #[wasm_bindgen(unchecked_param_type = "PcmDefinition")] pcm: JsValue,
) -> Result<String, JsError> {
    Ok(core::write_pcm(definition, &arg(pcm)?))
}

#[wasm_bindgen(js_name = readTwoOp, unchecked_return_type = "TwoOpDefinition | null")]
pub fn read_two_op(definition: &str) -> Js {
    out(&core::read_two_op(definition))
}

#[wasm_bindgen(js_name = writeTwoOp)]
pub fn write_two_op(
    definition: &str,
    #[wasm_bindgen(unchecked_param_type = "TwoOpDefinition")] chord: JsValue,
) -> Result<String, JsError> {
    Ok(core::write_two_op(definition, &arg(chord)?))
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

#[wasm_bindgen(unchecked_return_type = "CoreTextEdit | null")]
pub fn transpose(
    text: &str,
    start_line: u32,
    start_character: u32,
    end_line: u32,
    end_character: u32,
    up: bool,
) -> Js {
    let pos = |line, character| Pos { line, character };
    let range = EditRange::new(
        pos(start_line, start_character),
        pos(end_line, end_character),
    );
    let direction = if up { Direction::Up } else { Direction::Down };
    out(&core::transpose_selection(text, range, direction))
}

#[wasm_bindgen(js_name = utf16Column)]
pub fn utf16_column(line: &str, byte_col: u32) -> u32 {
    to16(line, byte_col as usize)
}
#[wasm_bindgen(js_name = byteColumn)]
pub fn byte_column(line: &str, utf16_col: u32) -> u32 {
    to8(line, utf16_col) as u32
}

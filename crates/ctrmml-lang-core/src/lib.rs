//! Language features for ctrmml MML: completion, hover, definitions,
//! symbols, code lenses, transposing and note previews.
//!
//! The crate does no I/O, so that it builds for wasm32-unknown-unknown: the
//! host passes in what comes from files or the compiler. Positions in the
//! API are 0-based lines and UTF-16 characters.

#![forbid(unsafe_code)]

mod chord;
mod code_lens;
pub mod completion;
mod diagnostics;
mod doc;
pub mod docs;
mod fill_measure;
mod hover;
mod instrument;
mod key_sig;
mod lexer;
mod meta;
mod note_song;
mod pcm;
mod preview_note;
mod psg_tokens;
mod symbols;
mod text_scan;
mod track_selector;
mod tracks;
pub mod transpose;
mod two_op;

pub use code_lens::{code_lens, CodeLens, CodeLensConfig, IconStyle};
pub use completion::{
    completion_plan, completion_resolve, ArpeggioPattern, ChordStackMode, CompletionPlan,
    CompletionSettings, CoreCommand, CoreCompletionList, CoreItem, CoreItemKind, CursorTickData,
    DataPayload, DataRequest, FmPatchData, InsertFormat, InsertSpec,
};
pub use diagnostics::{
    check_report_to_diagnostics, playback_ranges, CheckDiagnostic, CheckMessage, CheckReport,
    PlaybackPosition, Severity,
};
pub use doc::{
    byte_offset_to_utf16_character, utf16_character_to_byte_offset, CoreTextEdit, Doc, EditRange,
    Pos,
};
pub use fill_measure::{
    fill_measure_edit, fill_measure_plan, scan_time_signature, FillMeasureEdit, FillMeasurePlan,
    TimeSignature,
};
pub use hover::{hover_at, HoverInfo};
pub use instrument::{
    build_preview_mml, extract_instrument_block, free_instrument_number, instruments, pcm_paths,
    renumber_instrument, ExtractedBlock, Instrument, InstrumentType,
};
pub use meta::{meta_values, set_meta_values, MetaValue};
pub use note_song::note_song;
pub use pcm::{read_pcm, write_pcm, PcmDefinition};
pub use preview_note::{cursor_context, preview_note_at, CursorContext, PreviewNoteHit};
pub use psg_tokens::{psg_tokens, PsgToken, PsgTokenKind};
pub use symbols::{definition_at, document_symbols, DocumentSymbol, SymbolKind};
pub use track_selector::{parse_leading_track_selector, LeadingTrackSelector, LeadingTrackSpan};
pub use transpose::{transpose_selection, Direction};
pub use two_op::{read_two_op, write_two_op, TwoOpDefinition};

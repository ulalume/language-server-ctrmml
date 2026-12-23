use std::sync::Arc;

use serde::{de::Error, Deserialize, Deserializer, Serialize};

use crate::doc::{CoreTextEdit, EditRange};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct CoreCompletionList {
    /// Items in display order.
    pub items: Vec<CoreItem>,
    /// The editor asks again as the user types on.
    pub is_incomplete: bool,
}

impl From<Vec<CoreItem>> for CoreCompletionList {
    fn from(items: Vec<CoreItem>) -> Self {
        Self {
            items,
            is_incomplete: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct CoreItem {
    pub label: String,
    /// Shown right after the label.
    pub label_description: Option<String>,
    pub kind: CoreItemKind,
    pub detail: Option<String>,
    /// Plain text.
    pub documentation: Option<String>,
    pub insert: InsertSpec,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
    pub preselect: bool,
    /// What the inserted text replaces.
    pub edit_range: EditRange,
    pub additional_edits: Vec<CoreTextEdit>,
    pub command: Option<CoreCommand>,
}

impl CoreItem {
    /// An item that inserts the plain `text`.
    pub(super) fn new(
        label: impl Into<String>,
        kind: CoreItemKind,
        text: impl Into<String>,
        edit_range: EditRange,
    ) -> Self {
        Self {
            label: label.into(),
            label_description: None,
            kind,
            detail: None,
            documentation: None,
            insert: InsertSpec {
                text: text.into(),
                format: InsertFormat::PlainText,
                as_is: false,
            },
            filter_text: None,
            sort_text: None,
            preselect: false,
            edit_range,
            additional_edits: Vec::new(),
            command: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "snake_case")]
pub enum CoreItemKind {
    Function,
    Keyword,
    Value,
    Property,
    TypeParameter,
    Struct,
    File,
    Snippet,
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct InsertSpec {
    pub text: String,
    pub format: InsertFormat,
    /// Insert without adjusting the indentation (LSP `InsertTextMode::AS_IS`).
    pub as_is: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub enum InsertFormat {
    #[serde(rename = "plain")]
    PlainText,
    /// With `$1`-style placeholders.
    #[serde(rename = "snippet")]
    Snippet,
}

/// What the editor does after accepting an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "snake_case")]
pub enum CoreCommand {
    /// Opens the suggestions again.
    TriggerSuggest,
}

/// Every key also in camelCase; missing keys take the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(default)]
pub struct CompletionSettings {
    #[serde(alias = "arpeggioEnabled")]
    pub arpeggio_enabled: bool,
    #[serde(alias = "arpeggioPattern")]
    pub arpeggio_pattern: ArpeggioPattern,
    #[serde(alias = "chordStackMode")]
    pub chord_stack_mode: ChordStackMode,
    /// Pick the file of an FM patch first, then the patch.
    #[serde(alias = "fmPickerHierarchy")]
    pub fm_picker_hierarchy: bool,
}

impl Default for CompletionSettings {
    fn default() -> Self {
        Self {
            arpeggio_enabled: false,
            arpeggio_pattern: ArpeggioPattern::Up,
            chord_stack_mode: ChordStackMode::StackUp,
            fm_picker_hierarchy: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "lowercase")]
pub enum ArpeggioPattern {
    Up,
    Down,
    UpDown,
    DownUp,
    /// Low, high, middle, high.
    Alberti,
}

impl<'de> Deserialize<'de> for ArpeggioPattern {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        any_case(
            input,
            &[
                ("up", Self::Up),
                ("down", Self::Down),
                ("updown", Self::UpDown),
                ("downup", Self::DownUp),
                ("alberti", Self::Alberti),
            ],
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "snake_case")]
pub enum ChordStackMode {
    /// Every tone sounds above the one before it.
    StackUp,
    /// No octave signs.
    Plain,
}

impl<'de> Deserialize<'de> for ChordStackMode {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        any_case(
            input,
            &[("stack_up", Self::StackUp), ("plain", Self::Plain)],
        )
    }
}

/// Reads one of `names` in any case, with `-` for `_`.
fn any_case<'de, D: Deserializer<'de>, T: Copy>(
    input: D,
    names: &[(&str, T)],
) -> Result<T, D::Error> {
    let value = String::deserialize(input)?;
    let name = value.to_ascii_lowercase().replace('-', "_");
    names
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, variant)| *variant)
        .ok_or_else(|| {
            let known: Vec<&str> = names.iter().map(|(known, _)| *known).collect();
            D::Error::custom(format!(
                "unknown value `{value}`, expected one of {}",
                known.join(", ")
            ))
        })
}

/// What a completion needs from the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[serde(rename_all = "snake_case")]
pub enum DataRequest {
    /// PCM paths for an open quote.
    PcmPaths,
    /// PCM files for an instrument definition.
    PcmFiles,
    FmPatches {
        /// The file typed so far in the two-step picker.
        fragment: Option<String>,
    },
    /// The compiled tick at the cursor.
    CursorTick,
}

/// The host's answer to the [`DataRequest`] of the same name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
#[serde(rename_all = "snake_case")]
pub enum DataPayload {
    /// Relative to the document.
    PcmPaths(Vec<String>),
    /// Relative to the document.
    PcmFiles(Vec<String>),
    /// Empty when the conversion is unavailable.
    FmPatches(Vec<FmPatchData>),
    /// `None` when the document does not compile.
    CursorTick(Option<CursorTickData>),
}

/// An FM patch as MML.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct FmPatchData {
    /// `/`-separated path relative to an instrument folder.
    pub rel_path: String,
    pub name: Option<String>,
    /// An `@N fm` definition.
    pub mml: Arc<str>,
    pub has_macros: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct CursorTickData {
    pub tick: u32,
    /// Ticks per quarter note.
    pub ppqn: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub enum CompletionPlan {
    #[serde(rename = "done")]
    Done(CoreCompletionList),
    /// The host resolves the completion with the data.
    #[serde(rename = "needs")]
    NeedsData(DataRequest),
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn settings_read_both_key_styles_and_names_in_any_case() {
        let read = |value| serde_json::from_value::<CompletionSettings>(value);
        assert_eq!(read(json!({})).unwrap(), CompletionSettings::default());
        let expected = CompletionSettings {
            arpeggio_enabled: true,
            arpeggio_pattern: ArpeggioPattern::DownUp,
            chord_stack_mode: ChordStackMode::StackUp,
            fm_picker_hierarchy: true,
        };
        let settings = json!({
            "arpeggioEnabled": true,
            "arpeggio_pattern": "DownUp",
            "chordStackMode": "stack-up",
            "fm_picker_hierarchy": true,
        });
        assert_eq!(read(settings).unwrap(), expected);
        assert!(read(json!({ "arpeggioPattern": "sideways" })).is_err());
    }
}

//! Code lenses.
//!
//! - Load / Save / Play buttons, or Edit / Play, on `@N fm`, `@N 2op`,
//!   `@N psg` and `@N pcm` definitions.
//! - The channel names (`FM1, FM2`) on every line that starts with a track
//!   selector; no command.
//!
//! Button arguments, all strings, after the line and the type keyword:
//!
//! - Load, Edit: `number, keyword_line, keyword_end`
//! - Save: `number, keyword_line, keyword_end, name`
//! - Preview: `channel, number, keyword_line, keyword_end`
//!
//! `keyword_end` is the UTF-16 character just past the type keyword on
//! `keyword_line`. `name` is the comment on the `@N` line (the patch name),
//! empty when there is none.

use serde::{Deserialize, Serialize};

use crate::doc::{byte_offset_to_utf16_character, Doc};
use crate::instrument::{instrument_header_at, instrument_name, InstrumentHeader, InstrumentType};
use crate::track_selector::parse_leading_track_selector;

/// One emitted lens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify), tsify(missing_as_null))]
pub struct CodeLens {
    pub line: u32,
    pub title: String,
    /// Command ID, or `None` for informational labels.
    pub command_id: Option<String>,
    pub arguments: Vec<String>,
}

/// Icon syntax to use in command titles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub enum IconStyle {
    /// VS Code/Monaco codicon markers such as `$(play)`.
    #[default]
    #[serde(rename = "codicon")]
    VsCode,
    /// Plain text for clients that do not understand codicon markers.
    ///
    /// Actionable icons become a text glyph so the lens still reads as a
    /// button (`▷ FM`) instead of a bare noun. `U+25B7 WHITE RIGHT-POINTING
    /// TRIANGLE` is used rather than `U+25B6`: it has no emoji presentation
    /// sequence, so clients render it as text in the editor font.
    #[serde(rename = "text")]
    None,
}

impl IconStyle {
    fn title(self, icon: &str, label: &str) -> String {
        match self {
            Self::VsCode => format!("$({icon}) {label}"),
            Self::None => match icon {
                "play" => format!("▷ {label}"),
                _ => label.to_string(),
            },
        }
    }
}

/// Consumer-specific code-lens rendering and command options. As JSON:
/// `{ "code_lens_icons": "codicon" | "text", "code_lens_file_actions":
/// bool, "code_lens_edit": bool }`, all optional, camelCase accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(default)]
pub struct CodeLensConfig {
    #[serde(rename = "code_lens_icons", alias = "codeLensIcons")]
    pub icon_style: IconStyle,
    /// Emit Load/Save actions, which require client-side file UI.
    #[serde(rename = "code_lens_file_actions", alias = "codeLensFileActions")]
    pub include_file_actions: bool,
    /// Emit Edit and Preview instead of all of the others.
    #[serde(rename = "code_lens_edit", alias = "codeLensEdit")]
    pub edit: bool,
}

impl Default for CodeLensConfig {
    fn default() -> Self {
        Self {
            icon_style: IconStyle::VsCode,
            include_file_actions: true,
            edit: false,
        }
    }
}

const EDIT: Button = Button::file("edit", "Edit", "mml.editInstrument");
const LOAD: Button = Button::file("folder-opened", "Load", "mml.loadPatch");
const SAVE: Button = Button::file("save", "Save", "mml.savePatch");

#[derive(Clone, Copy)]
struct Button {
    icon: &'static str,
    label: &'static str,
    command: &'static str,
    /// The channel to play on; `None` for file actions.
    channel: Option<&'static str>,
}

impl Button {
    const fn file(icon: &'static str, label: &'static str, command: &'static str) -> Self {
        Self {
            icon,
            label,
            command,
            channel: None,
        }
    }

    const fn play(label: &'static str, channel: &'static str) -> Self {
        Self {
            icon: "play",
            label,
            command: "mml.previewPatch",
            channel: Some(channel),
        }
    }
}

fn buttons(ty: InstrumentType) -> &'static [Button] {
    match ty {
        InstrumentType::Fm => &const { [LOAD, SAVE, Button::play("FM", "A")] },
        InstrumentType::TwoOp => &const { [Button::play("2op", "A")] },
        InstrumentType::Pcm => &const { [LOAD, Button::play("pcm", "F")] },
        InstrumentType::Psg => {
            &const {
                [
                    Button::play("Square", "G"),
                    Button::play("Noise mode=0", "J"),
                    Button::play("Noise mode=1", "J 'mode 1'"),
                    Button::play("Noise mode=2", "J 'mode 2'"),
                ]
            }
        }
    }
}

/// The buttons of `ty` that `config` asks for.
fn shown_buttons(ty: InstrumentType, config: CodeLensConfig) -> Vec<Button> {
    let all = buttons(ty).iter().copied();
    let play = all.clone().filter(|button| button.channel.is_some());
    if config.edit {
        let preview = play.take(1).map(|button| Button {
            label: "Preview",
            ..button
        });
        std::iter::once(EDIT).chain(preview).collect()
    } else if config.include_file_actions {
        all.collect()
    } else {
        play.collect()
    }
}

/// The code lenses of `text`.
pub fn code_lens(text: &str, config: CodeLensConfig) -> Vec<CodeLens> {
    let doc = Doc::new(text);
    let mut out = Vec::new();
    for line in 0..doc.line_count() {
        if let Some(header) = instrument_header_at(&doc, line) {
            if let Some(ty) = header.instrument_type() {
                out.extend(
                    shown_buttons(ty, config)
                        .into_iter()
                        .map(|button| CodeLens {
                            line,
                            title: config.icon_style.title(button.icon, button.label),
                            command_id: Some(button.command.to_string()),
                            arguments: arguments(&doc, line, &header, ty, &button),
                        }),
                );
            }
        } else if let Some(selector) = parse_leading_track_selector(doc.line(line)) {
            out.extend(selector.channel_names().map(|title| CodeLens {
                line,
                title,
                command_id: None,
                arguments: Vec::new(),
            }));
        }
    }
    out
}

fn arguments(
    doc: &Doc,
    line: u32,
    header: &InstrumentHeader,
    ty: InstrumentType,
    button: &Button,
) -> Vec<String> {
    let keyword_text = doc.line(header.keyword_line);
    let keyword_end = byte_offset_to_utf16_character(keyword_text, header.keyword_end());
    let mut args = vec![line.to_string(), ty.keyword().to_string()];
    args.extend(button.channel.map(str::to_string));
    args.extend([header.number, header.keyword_line, keyword_end].map(|number| number.to_string()));
    if button.command == SAVE.command {
        args.push(instrument_name(doc.line(line)).unwrap_or("").to_string());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(text: &str, config: CodeLensConfig) -> Vec<String> {
        let lenses = code_lens(text, config).into_iter();
        lenses.map(|lens| lens.title).collect()
    }

    #[test]
    fn each_type_has_its_buttons() {
        let text = "@1 fm\n3 4\n@2 psg 15\n@3\n pcm \"a.wav\"\n@4 2op 1\n@5fm\n@6 FM\n";
        let lines: Vec<u32> = code_lens(text, CodeLensConfig::default())
            .iter()
            .map(|lens| lens.line)
            .collect();
        assert_eq!(lines, [0, 0, 0, 2, 2, 2, 2, 3, 3, 5, 7, 7, 7]);
        assert_eq!(
            titles(text, CodeLensConfig::default())[..10],
            [
                "$(folder-opened) Load",
                "$(save) Save",
                "$(play) FM",
                "$(play) Square",
                "$(play) Noise mode=0",
                "$(play) Noise mode=1",
                "$(play) Noise mode=2",
                "$(folder-opened) Load",
                "$(play) pcm",
                "$(play) 2op",
            ]
        );
    }

    #[test]
    fn options_pick_the_icons_and_drop_file_actions() {
        let config = |icon_style, include_file_actions| CodeLensConfig {
            icon_style,
            include_file_actions,
            edit: false,
        };
        assert_eq!(
            titles("@1 fm\n", config(IconStyle::None, true)),
            ["Load", "Save", "▷ FM"]
        );
        assert_eq!(
            titles("@1 fm\n@2 pcm\n", config(IconStyle::VsCode, false)),
            ["$(play) FM", "$(play) pcm"]
        );
    }

    #[test]
    fn edit_and_preview_replace_the_other_buttons() {
        let text = "@1 fm\n@2 psg 15\n@3 ; x\n pcm \"a.wav\"\n@4 2op 1\nA c";
        for include_file_actions in [true, false] {
            let config = CodeLensConfig {
                include_file_actions,
                edit: true,
                ..CodeLensConfig::default()
            };
            assert_eq!(
                titles(text, config),
                [
                    "$(edit) Edit",
                    "$(play) Preview",
                    "$(edit) Edit",
                    "$(play) Preview",
                    "$(edit) Edit",
                    "$(play) Preview",
                    "$(edit) Edit",
                    "$(play) Preview",
                    "FM1",
                ]
            );
            let edit = &code_lens(text, config)[4];
            assert_eq!(edit.command_id.as_deref(), Some("mml.editInstrument"));
            assert_eq!(edit.arguments, ["2", "pcm", "3", "3", "4"]);
        }
    }

    #[test]
    fn lens_arguments_carry_number_keyword_position_and_name() {
        // `あ` is one UTF-16 unit and three bytes.
        let text = "@7 FM ; Bass あ\n@8 ;\n\t pcm \"a.wav\"\n";
        let lenses = code_lens(text, CodeLensConfig::default());
        let args: Vec<(&str, Vec<&str>)> = lenses
            .iter()
            .map(|lens| {
                (
                    lens.command_id.as_deref().unwrap_or(""),
                    lens.arguments.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            args,
            [
                ("mml.loadPatch", vec!["0", "fm", "7", "0", "5"]),
                ("mml.savePatch", vec!["0", "fm", "7", "0", "5", "Bass あ"]),
                ("mml.previewPatch", vec!["0", "fm", "A", "7", "0", "5"]),
                ("mml.loadPatch", vec!["1", "pcm", "8", "2", "5"]),
                ("mml.previewPatch", vec!["1", "pcm", "F", "8", "2", "5"]),
            ]
        );
    }

    #[test]
    fn track_lines_show_their_channels() {
        let text = "AB t120\n  c d\nJ 'mode 0' c\n*32 c\n";
        assert_eq!(
            titles(text, CodeLensConfig::default()),
            ["FM1, FM2", "Noise"]
        );
    }
}

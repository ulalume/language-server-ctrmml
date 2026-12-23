//! `workspace/executeCommand`.

use std::path::Path;

use ctrmml_lang_core::{
    build_preview_mml, extract_instrument_block, ExtractedBlock, InstrumentType,
};
use serde_json::{json, Value};
use tower_lsp::lsp_types::{MessageActionItem, MessageType};

use crate::backend::Backend;
use crate::config::ClientOptions;
use crate::link::{relative_path_display, LinkSource, LinkTool};

pub(crate) const CMD_PLAY: &str = "ctrmml.play";
pub(crate) const CMD_PLAY_FROM_CURSOR: &str = "ctrmml.playFromCursor";
pub(crate) const CMD_STOP: &str = "ctrmml.stop";
pub(crate) const CMD_EXPORT_VGM: &str = "ctrmml.exportVgm";
pub(crate) const CMD_EXPORT_WAV: &str = "ctrmml.exportWav";
pub(crate) const CMD_MDSLINK_FILE: &str = "ctrmml.mdslinkFile";
pub(crate) const CMD_MDSLINK_DIRECTORY: &str = "ctrmml.mdslinkDirectory";
pub(crate) const CMD_MDSLINK_FROM_CONFIG: &str = "ctrmml.mdslinkFromConfig";
pub(crate) const CMD_MDSLINK_MENU: &str = "ctrmml.mdslinkMenu";
pub(crate) const CMD_QUICKROM_FILE: &str = "ctrmml.quickromFile";
pub(crate) const CMD_QUICKROM_DIRECTORY: &str = "ctrmml.quickromDirectory";
pub(crate) const CMD_QUICKROM_FROM_CONFIG: &str = "ctrmml.quickromFromConfig";
pub(crate) const CMD_QUICKROM_MENU: &str = "ctrmml.quickromMenu";
/// Code-lens preview command. The web editor wires the lens chip to the
/// `mml.` namespace; vscode-ctrmml / zed-ctrmml forward clicks to the
/// LSP which builds a preview MML from the selected `@N <type>` block
/// and plays it via the existing playback infrastructure.
pub(crate) const CMD_PREVIEW_PATCH: &str = "mml.previewPatch";
/// Code-lens save command — converts the `@N fm` block to a patch
/// file format (DMP / INS / TFI / …).
pub(crate) const CMD_SAVE_PATCH: &str = "mml.savePatch";
/// Code-lens load command; only clients handle it.
pub(crate) const CMD_LOAD_PATCH: &str = "mml.loadPatch";
/// Returns the ym2612_format descriptor list. Client-side plumbing for
/// save dialogs; not in `COMMANDS`, so it stays out of code-action menus.
pub(crate) const CMD_PATCH_FORMATS: &str = "ctrmml.patchFormats";

/// The advertised commands and their titles, besides `mml.previewPatch`.
pub(crate) const COMMANDS: [(&str, &str); 13] = [
    (CMD_PLAY, "ctrmml: play"),
    (CMD_PLAY_FROM_CURSOR, "ctrmml: play from cursor"),
    (CMD_STOP, "ctrmml: stop"),
    (CMD_EXPORT_VGM, "ctrmml: export vgm"),
    (CMD_EXPORT_WAV, "ctrmml: export wav"),
    (CMD_MDSLINK_FILE, "ctrmml: mdslink file"),
    (CMD_MDSLINK_DIRECTORY, "ctrmml: mdslink directory"),
    (CMD_MDSLINK_FROM_CONFIG, "ctrmml: mdslink from mdslink.json"),
    (CMD_MDSLINK_MENU, "ctrmml: mdslink..."),
    (CMD_QUICKROM_FILE, "ctrmml: quickrom file"),
    (CMD_QUICKROM_DIRECTORY, "ctrmml: quickrom directory"),
    (
        CMD_QUICKROM_FROM_CONFIG,
        "ctrmml: quickrom from quickrom.json",
    ),
    (CMD_QUICKROM_MENU, "ctrmml: quickrom..."),
];

/// The commands to advertise: these and `mml.previewPatch`, minus the
/// ones the client registers itself (vscode-languageclient registers a
/// forwarder for every advertised command, and a duplicate registration
/// throws). `mml.savePatch` needs client-side file UI and is never
/// advertised; the server still runs it by name.
pub(crate) fn command_ids(client: &ClientOptions) -> Vec<String> {
    COMMANDS
        .iter()
        .map(|(id, _)| *id)
        .chain([CMD_PREVIEW_PATCH])
        .filter(|id| !client.client_commands.iter().any(|own| own == id))
        .map(str::to_string)
        .collect()
}

/// Arguments of the patch commands, `[uri, line, type, target, ...]`. The
/// line may be a number or a string; `target` is the channel to preview on
/// or the file to save to.
#[derive(Debug, PartialEq, Eq)]
struct PatchArgs<'a> {
    line: u32,
    instrument_type: &'a str,
    target: &'a str,
}

impl<'a> PatchArgs<'a> {
    fn parse(args: &'a [Value]) -> Self {
        let text = |index: usize| args.get(index).and_then(Value::as_str).unwrap_or("");
        let line = args.get(1).and_then(Value::as_u64);
        Self {
            line: line.or_else(|| text(1).parse().ok()).unwrap_or(0) as u32,
            instrument_type: text(2),
            target: text(3),
        }
    }
}

/// The tool and source of a link command. No source means asking the user.
fn link_command(command: &str) -> Option<(LinkTool, Option<LinkSource>)> {
    use {LinkSource::*, LinkTool::*};
    Some(match command {
        CMD_MDSLINK_FILE => (Mdslink, Some(File)),
        CMD_MDSLINK_DIRECTORY => (Mdslink, Some(Directory)),
        CMD_MDSLINK_FROM_CONFIG => (Mdslink, Some(Config)),
        CMD_MDSLINK_MENU => (Mdslink, None),
        CMD_QUICKROM_FILE => (Quickrom, Some(File)),
        CMD_QUICKROM_DIRECTORY => (Quickrom, Some(Directory)),
        CMD_QUICKROM_FROM_CONFIG => (Quickrom, Some(Config)),
        CMD_QUICKROM_MENU => (Quickrom, None),
        _ => return None,
    })
}

impl Backend {
    /// Run a command and tell the user what it did. Only
    /// `ctrmml.patchFormats` has a result.
    pub(crate) async fn execute(&self, command: &str, args: &[Value]) -> Option<Value> {
        if command == CMD_PATCH_FORMATS {
            return Some(json!(ym2612_format::formats()));
        }
        match self.run_command(command, args).await {
            Ok(Some(message)) => self.client.show_message(MessageType::INFO, message).await,
            Ok(None) => {}
            Err(message) => self.client.show_message(MessageType::ERROR, message).await,
        }
        None
    }

    /// `Ok(Some(text))` is a message for the user.
    async fn run_command(&self, command: &str, args: &[Value]) -> Result<Option<String>, String> {
        let uri = self.resolve_uri_arg(args).await;
        if let Some((tool, source)) = link_command(command) {
            let uri = uri?;
            let source = match source {
                Some(source) => Some(source),
                None => self.select_link_source(tool).await?,
            };
            return match source {
                Some(source) => self.run_link(tool, source, &uri).await.map(Some),
                None => Ok(None),
            };
        }
        match command {
            CMD_PLAY => {
                let uri = uri?;
                let text = self.require_text(&uri).await?;
                self.play(uri, text, None, true).await?;
            }
            CMD_PLAY_FROM_CURSOR => {
                let uri = uri?;
                let number = |index| args.get(index).and_then(Value::as_u64).unwrap_or(0) as u32;
                let text = self.require_text(&uri).await?;
                self.play(uri, text, Some((number(1), number(2))), true)
                    .await?;
            }
            CMD_STOP => self.stop_playback().await,
            CMD_EXPORT_VGM | CMD_EXPORT_WAV => {
                let format = if command == CMD_EXPORT_VGM {
                    "vgm"
                } else {
                    "wav"
                };
                let path = self.run_export(&uri?, format).await?;
                let display = relative_path_display(&path, &self.session().roots);
                return Ok(Some(format!("exported {display}")));
            }
            CMD_PREVIEW_PATCH => {
                let patch = PatchArgs::parse(args);
                let uri = uri?;
                let (text, block) = self
                    .patch_block(&uri, &patch)
                    .await
                    .map_err(|err| format!("previewPatch: {err}"))?;
                let preview = build_preview_mml(&text, &block, patch.target);
                self.play(uri, preview, None, false).await?;
            }
            CMD_SAVE_PATCH => {
                // The client picks the target file and may name its format.
                let format = args.get(4).and_then(Value::as_str);
                return self
                    .save_patch(uri, &PatchArgs::parse(args), format)
                    .await
                    .map(Some)
                    .map_err(|err| format!("savePatch: {err}"));
            }
            _ => {}
        }
        Ok(None)
    }

    async fn save_patch(
        &self,
        uri: Result<String, String>,
        patch: &PatchArgs<'_>,
        format: Option<&str>,
    ) -> Result<String, String> {
        if patch.target.is_empty() {
            return Err("missing target path".to_string());
        }
        let (_, block) = self.patch_block(&uri?, patch).await?;
        let target = Path::new(patch.target);
        let extension = target.extension().and_then(|extension| extension.to_str());
        let format = match (format, extension) {
            (Some(format), _) => format.to_string(),
            (None, Some(extension)) => extension.to_ascii_lowercase(),
            (None, None) => return Err("missing target format".to_string()),
        };
        let mml = block.mml_text.as_bytes();
        let data = ym2612_format::convert(mml, "input.mml", Some("mml"), 0, &format)
            .map_err(|err| err.to_string())?;
        tokio::fs::write(target, data)
            .await
            .map_err(|err| err.to_string())?;
        let name = target.file_name().unwrap_or(target.as_os_str());
        Ok(format!("saved {}", name.to_string_lossy()))
    }

    /// The document text and the `@N <type>` block the arguments name.
    async fn patch_block(
        &self,
        uri: &str,
        patch: &PatchArgs<'_>,
    ) -> Result<(String, ExtractedBlock), String> {
        let (line, name) = (patch.line, patch.instrument_type);
        let ty = InstrumentType::parse(name)
            .ok_or_else(|| format!("unknown instrument type `{name}`"))?;
        let text = self
            .document_text(uri)
            .await
            .ok_or("failed to read the document")?;
        let block = extract_instrument_block(&text, line, ty)
            .ok_or_else(|| format!("no @N {name} block at line {line}"))?;
        Ok((text, block))
    }

    async fn select_link_source(&self, tool: LinkTool) -> Result<Option<LinkSource>, String> {
        let choices = tool.source_titles();
        let actions = choices
            .iter()
            .map(|(title, _)| MessageActionItem {
                title: title.clone(),
                properties: Default::default(),
            })
            .collect();
        let name = tool.name();
        let selected = self
            .client
            .show_message_request(MessageType::INFO, format!("ctrmml: {name}"), Some(actions))
            .await
            .map_err(|err| format!("failed to open {name} menu: {err}"))?;
        Ok(selected.and_then(|selected| {
            choices
                .into_iter()
                .find_map(|(title, source)| (title == selected.title).then_some(source))
        }))
    }
}

#[cfg(test)]
mod tests {
    use ctrmml_lang_core::code_lens;

    use super::*;

    fn client(name: &str, options: serde_json::Value) -> ClientOptions {
        crate::config::initialization(Some(&options), Some(name)).client
    }

    #[test]
    fn patch_formats_stays_out_of_the_command_lists() {
        assert!(!COMMANDS.iter().any(|(id, _)| *id == CMD_PATCH_FORMATS));
        for name in ["Visual Studio Code", "Zed"] {
            assert!(!command_ids(&client(name, json!({})))
                .iter()
                .any(|command| command == CMD_PATCH_FORMATS));
        }
    }

    #[test]
    fn commands_the_client_registers_are_not_advertised() {
        let vscode = command_ids(&client("Visual Studio Code", json!({})));
        assert!(!vscode.iter().any(|command| command == CMD_PREVIEW_PATCH));
        assert!(vscode.iter().any(|command| command == CMD_PLAY));

        let other = command_ids(&client("Zed", json!({})));
        assert!(other.iter().any(|command| command == CMD_PREVIEW_PATCH));
        assert!(!other.iter().any(|command| command == CMD_SAVE_PATCH));

        let explicit = command_ids(&client(
            "Zed",
            json!({"client_commands": ["mml.previewPatch", "ctrmml.stop"]}),
        ));
        assert!(!explicit.iter().any(|command| command == CMD_PREVIEW_PATCH));
        assert!(!explicit.iter().any(|command| command == CMD_STOP));
    }

    #[test]
    fn preview_lens_arguments_are_read_back() {
        let lens = code_lens("@7 fm\n", client("Zed", json!({})).code_lens)
            .into_iter()
            .find(|lens| lens.command_id.as_deref() == Some(CMD_PREVIEW_PATCH))
            .expect("FM preview lens");
        assert_eq!(lens.arguments, ["0", "fm", "A", "7", "0", "5"]);

        let mut args = vec![json!("file:///song.mml")];
        args.extend(lens.arguments.into_iter().map(Value::String));
        assert_eq!(
            PatchArgs::parse(&args),
            PatchArgs {
                line: 0,
                instrument_type: "fm",
                target: "A",
            }
        );
    }
}

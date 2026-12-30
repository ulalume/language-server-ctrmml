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
/// Plays the `@N <type>` block a lens stands on.
pub(crate) const CMD_PREVIEW_PATCH: &str = "mml.previewPatch";
/// Writes the block to a patch file. It needs a file dialog, so only
/// clients that have one send it; it is never advertised.
pub(crate) const CMD_SAVE_PATCH: &str = "mml.savePatch";
/// Handled by clients only.
pub(crate) const CMD_LOAD_PATCH: &str = "mml.loadPatch";
/// Returns the `ym2612_format` descriptors for a client's save dialog. Not
/// advertised.
pub(crate) const CMD_PATCH_FORMATS: &str = "ctrmml.patchFormats";
/// Return data for the views of a client. Not advertised.
pub(crate) const CMD_TRACKS: &str = "ctrmml.tracks";
pub(crate) const CMD_CURSOR_TICK: &str = "ctrmml.cursorTick";
pub(crate) const CMD_FM_PATCHES: &str = "ctrmml.fmPatches";
pub(crate) const CMD_EXPORT_INFO: &str = "ctrmml.exportInfo";
/// Exports songs and returns the files. Not advertised.
pub(crate) const CMD_EXPORT_SONGS: &str = "ctrmml.exportSongs";
/// Mutes channels of played songs. Not advertised.
pub(crate) const CMD_SET_MUTES: &str = "ctrmml.setMutes";

const ADVERTISED: [&str; 14] = [
    CMD_PLAY,
    CMD_PLAY_FROM_CURSOR,
    CMD_STOP,
    CMD_EXPORT_VGM,
    CMD_EXPORT_WAV,
    CMD_MDSLINK_FILE,
    CMD_MDSLINK_DIRECTORY,
    CMD_MDSLINK_FROM_CONFIG,
    CMD_MDSLINK_MENU,
    CMD_QUICKROM_FILE,
    CMD_QUICKROM_DIRECTORY,
    CMD_QUICKROM_FROM_CONFIG,
    CMD_QUICKROM_MENU,
    CMD_PREVIEW_PATCH,
];

/// The commands to advertise, without the ones the client registers itself:
/// vscode-languageclient registers a forwarder for every advertised
/// command, and a duplicate registration throws.
pub(crate) fn command_ids(client: &ClientOptions) -> Vec<String> {
    ADVERTISED
        .iter()
        .filter(|id| !client.client_commands.iter().any(|own| own == *id))
        .map(|id| id.to_string())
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
    /// Run a command. The unadvertised ones for the views of a client tell
    /// the user nothing; the others tell what they did.
    pub(crate) async fn execute(&self, command: String, args: Vec<Value>) -> Option<Value> {
        match command.as_str() {
            CMD_PATCH_FORMATS => return Some(json!(ym2612_format::formats())),
            CMD_TRACKS => return self.query_tracks(&args).await,
            CMD_CURSOR_TICK => return self.query_cursor_tick(&args).await,
            CMD_FM_PATCHES => return self.query_fm_patches(&args).await,
            CMD_EXPORT_INFO => return Some(self.export_info(&args).await),
            CMD_EXPORT_SONGS => return Some(self.export_songs(&args).await),
            CMD_SET_MUTES => {
                self.set_mutes(args);
                return None;
            }
            _ => {}
        }
        let asks_user = matches!(link_command(&command), Some((_, None)));
        let this = self.clone();
        let run = async move {
            let (kind, message) = match this.run_command(&command, &args).await {
                Ok(Some(message)) => (MessageType::INFO, message),
                Ok(None) => return,
                Err(message) => (MessageType::ERROR, message),
            };
            this.client.show_message(kind, message).await;
        };
        if asks_user {
            // Few requests run at a time, so none may wait for the user.
            tokio::spawn(run);
        } else {
            run.await;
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
    fn commands_the_client_registers_are_not_advertised() {
        let vscode = command_ids(&client("Visual Studio Code", json!({})));
        assert!(!vscode.iter().any(|command| command == CMD_PREVIEW_PATCH));
        assert!(vscode.iter().any(|command| command == CMD_PLAY));

        let other = command_ids(&client("Zed", json!({})));
        assert!(other.iter().any(|command| command == CMD_PREVIEW_PATCH));
        for hidden in [
            CMD_SAVE_PATCH,
            CMD_PATCH_FORMATS,
            CMD_TRACKS,
            CMD_CURSOR_TICK,
            CMD_FM_PATCHES,
            CMD_EXPORT_INFO,
            CMD_EXPORT_SONGS,
            CMD_SET_MUTES,
        ] {
            assert!(!vscode.iter().chain(&other).any(|command| command == hidden));
        }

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

//! `ctrmml-cmd export`, and the exports of several songs that a view of the
//! client asks for.

use std::path::PathBuf;
use std::process::Output;

use serde_json::{json, Value};
use tokio::process::Command;

use crate::backend::Backend;
use crate::ctrmml_cmd::{expect_success, run_ctrmml_cmd};
use crate::link::{LinkJob, LinkTool};
use crate::utils::uri_to_path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExportFormat {
    /// `vgm` or `wav`: a file next to each song.
    Song(&'static str),
    /// The songs linked into one output.
    Linked(LinkTool),
}

/// `[format, [uri, ...], output uri]`. A linker needs the output to write to:
/// a file for `quickrom`, a folder for `mdslink`.
#[derive(Debug, PartialEq, Eq)]
struct ExportArgs {
    format: ExportFormat,
    songs: Vec<String>,
    output: Option<PathBuf>,
}

impl ExportArgs {
    fn parse(args: &[Value]) -> Result<Self, String> {
        let format = match args.first().and_then(Value::as_str) {
            Some("vgm") => ExportFormat::Song("vgm"),
            Some("wav") => ExportFormat::Song("wav"),
            Some("mdslink") => ExportFormat::Linked(LinkTool::Mdslink),
            Some("quickrom") => ExportFormat::Linked(LinkTool::Quickrom),
            _ => return Err("unknown export format".to_string()),
        };
        let songs: Vec<String> = args
            .get(1)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|uri| uri.as_str().map(str::to_string))
            .collect();
        if songs.is_empty() {
            return Err("no songs to export".to_string());
        }
        Ok(Self {
            format,
            songs,
            output: args.get(2).and_then(Value::as_str).and_then(uri_to_path),
        })
    }

    fn paths(&self) -> Result<Vec<PathBuf>, String> {
        let paths = self.songs.iter().map(|uri| uri_to_path(uri));
        paths
            .collect::<Option<_>>()
            .ok_or("invalid file uri".to_string())
    }
}

/// The result, under `key`, or `{"error": text}`.
fn answer(key: &str, result: Result<Value, String>) -> Value {
    match result {
        Ok(value) => json!({ key: value }),
        Err(error) => json!({ "error": error }),
    }
}

/// The JSON in the last line that `ctrmml-cmd` printed.
fn info_of(output: &Output) -> Result<Value, String> {
    let line = output.stdout.trim_ascii_end().rsplit(|&byte| byte == b'\n');
    line.into_iter()
        .next()
        .and_then(|line| serde_json::from_slice(line).ok())
        .ok_or("ctrmml-cmd told no sizes; it may be too old".to_string())
}

impl Backend {
    /// What `ctrmml-cmd` tells with `--info` of an export: of a song on its
    /// own, or of the songs linked together.
    pub(crate) async fn export_info(&self, args: &[Value]) -> Value {
        let run = async {
            let args = ExportArgs::parse(args)?;
            let output = match args.format {
                ExportFormat::Song(_) => {
                    let info = |cmd: &mut Command| {
                        cmd.arg("--info");
                    };
                    self.export_command(&args.songs[0], info).await?
                }
                ExportFormat::Linked(tool) => {
                    let inputs = args.paths()?;
                    let cmd_path = self.command_path().await?;
                    let output = run_ctrmml_cmd(&cmd_path, tool.name(), None, |cmd| {
                        cmd.arg("--info").args(&inputs);
                    })
                    .await?;
                    expect_success(&output, tool.name())?;
                    output
                }
            };
            info_of(&output)
        };
        answer("info", run.await)
    }

    /// Export songs and return the paths of the files.
    pub(crate) async fn export_songs(&self, args: &[Value]) -> Value {
        let run = async {
            let args = ExportArgs::parse(args)?;
            match args.format {
                ExportFormat::Song(format) => {
                    let mut outputs = Vec::new();
                    for uri in &args.songs {
                        outputs.push(self.run_export(uri, format).await?);
                    }
                    Ok(json!(outputs))
                }
                ExportFormat::Linked(tool) => {
                    let output = args.output.as_deref().ok_or("no output to link to")?;
                    let job = LinkJob::to(tool, args.paths()?, output);
                    self.link(tool, &job).await?;
                    Ok(json!(job.outputs))
                }
            }
        };
        answer("outputs", run.await)
    }

    /// Export the document next to its file as `format`, `vgm` or `wav`.
    pub(crate) async fn run_export(&self, uri: &str, format: &str) -> Result<PathBuf, String> {
        let path = uri_to_path(uri).ok_or("invalid file uri")?;
        let out_path = path.with_extension(format);
        self.export_command(uri, |cmd| {
            cmd.arg(format!("--{format}")).arg("--out").arg(&out_path);
        })
        .await?;
        Ok(out_path)
    }

    /// Run `ctrmml-cmd export` on the text of an open document, or on a file.
    async fn export_command(
        &self,
        uri: &str,
        options: impl FnOnce(&mut Command),
    ) -> Result<Output, String> {
        let path = uri_to_path(uri).ok_or("invalid file uri")?;
        let text = self.open_text(uri).await;
        let cmd_path = self.command_path().await?;
        let output = run_ctrmml_cmd(&cmd_path, "export", text.as_deref(), |cmd| {
            if text.is_some() {
                cmd.args(["--stdin", "--path"]);
            }
            cmd.arg(&path);
            options(cmd);
        })
        .await?;
        expect_success(&output, "export")?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_arguments_name_a_format_and_songs() {
        let parse = |args: Value| ExportArgs::parse(args.as_array().expect("array"));
        let args = parse(json!([
            "mdslink",
            ["file:///w/a.mml", "file:///w/b.mml"],
            "file:///game/src"
        ]))
        .expect("arguments");
        assert_eq!(args.format, ExportFormat::Linked(LinkTool::Mdslink));
        let paths = ["/w/a.mml", "/w/b.mml"].map(PathBuf::from);
        #[cfg(unix)]
        assert_eq!(args.paths().expect("paths"), paths);
        #[cfg(unix)]
        assert_eq!(args.output, Some(PathBuf::from("/game/src")));
        #[cfg(not(unix))]
        let _ = paths;

        assert!(parse(json!(["vgm", ["file:///w/a.mml"]])).is_ok());
        assert!(parse(json!(["vgm", []])).is_err());
        assert!(parse(json!(["mp3", ["file:///w/a.mml"]])).is_err());
    }
}

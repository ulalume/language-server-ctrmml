//! `ctrmml-cmd mdslink` and `quickrom`: link one file, the files of a
//! directory, or the inputs listed in `mdslink.json` / `quickrom.json`.

use std::borrow::Cow;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde::Deserialize;

use crate::backend::{Backend, OpenDocument};
use crate::ctrmml_cmd::{expect_success, run_ctrmml_cmd};
use crate::utils::{has_extension, uri_to_path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkTool {
    Mdslink,
    Quickrom,
}

/// What a link run reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkSource {
    File,
    Directory,
    Config,
}

impl LinkTool {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Mdslink => "mdslink",
            Self::Quickrom => "quickrom",
        }
    }

    fn config_name(self) -> String {
        format!("{}.json", self.name())
    }

    /// Menu titles for each source.
    pub(crate) fn source_titles(self) -> [(String, LinkSource); 3] {
        let name = self.name();
        [
            (format!("{name} file"), LinkSource::File),
            (format!("{name} directory"), LinkSource::Directory),
            (
                format!("{name} from {}", self.config_name()),
                LinkSource::Config,
            ),
        ]
    }

    /// The files a run writes: `[rom]`, or `[seq, pcm, asm header, C
    /// header]`. Names left out of `output` get defaults in `dir`.
    fn outputs(self, dir: &Path, output: &LinkConfigOutput) -> Vec<PathBuf> {
        let file =
            |name: &Option<String>, default: &str| dir.join(name.as_deref().unwrap_or(default));
        match self {
            Self::Mdslink => {
                let seq = file(&output.seq, "mdsseq.bin");
                let pcm = file(&output.pcm, "mdspcm.bin");
                let (asm, c) = (seq.with_extension("inc"), seq.with_extension("h"));
                vec![seq, pcm, asm, c]
            }
            Self::Quickrom => vec![file(&output.rom, "quickrom.bin")],
        }
    }
}

#[derive(Debug)]
pub(crate) struct LinkJob {
    inputs: Vec<PathBuf>,
    pub(crate) outputs: Vec<PathBuf>,
    warning: Option<String>,
}

impl LinkJob {
    /// Links `inputs` to a ROM at `output`, or to the files of mdslink in the
    /// folder `output`.
    pub(crate) fn to(tool: LinkTool, inputs: Vec<PathBuf>, output: &Path) -> Self {
        Self {
            inputs,
            outputs: match tool {
                LinkTool::Mdslink => tool.outputs(output, &LinkConfigOutput::default()),
                LinkTool::Quickrom => vec![output.to_path_buf()],
            },
            warning: None,
        }
    }
}

#[derive(Deserialize)]
struct LinkConfig {
    inputs: Vec<String>,
    output: Option<LinkConfigOutput>,
}

#[derive(Default, Deserialize)]
struct LinkConfigOutput {
    seq: Option<String>,
    pcm: Option<String>,
    rom: Option<String>,
}

impl Backend {
    /// Run `tool` on `source` around the document `uri` and describe what
    /// it wrote.
    pub(crate) async fn run_link(
        &self,
        tool: LinkTool,
        source: LinkSource,
        uri: &str,
    ) -> Result<String, String> {
        let name = tool.name();
        let path = uri_to_path(uri).ok_or("invalid file uri")?;
        let roots = self.session().roots.clone();
        let job = tokio::task::spawn_blocking(move || plan(tool, source, &path, &roots))
            .await
            .map_err(|e| format!("{name} failed: {e}"))??;
        self.link(tool, &job).await?;

        let written: Vec<String> = job
            .outputs
            .iter()
            .map(|path| relative_path_display(path, &self.session().roots))
            .collect();
        let plural = if written.len() > 1 { "s" } else { "" };
        let mut message = format!("{name} output{plural}: {}", written.join(", "));
        if let Some(warning) = job.warning {
            message.push_str(";\n\n**warning**: ");
            message.push_str(&warning);
        }
        Ok(message)
    }

    /// Run `tool` on saved files.
    pub(crate) async fn link(&self, tool: LinkTool, job: &LinkJob) -> Result<(), String> {
        let name = tool.name();
        let unsaved = self.unsaved(&job.inputs).await;
        if !unsaved.is_empty() {
            let mut names: Vec<String> = unsaved
                .iter()
                .map(|(path, _)| relative_path_display(path, &self.session().roots))
                .collect();
            names.sort();
            return Err(format!(
                "{name} reads saved files; save first: {}",
                names.join(", ")
            ));
        }

        let cmd_path = self.command_path().await?;
        let output = run_ctrmml_cmd(&cmd_path, name, None, |cmd| {
            match job.outputs.as_slice() {
                [seq, pcm, asm, c] => cmd
                    .args([Path::new("--output"), seq, pcm])
                    .args([Path::new("--asm-header"), asm])
                    .args([Path::new("--c-header"), c]),
                outputs => cmd.arg("--out").args(outputs),
            };
            cmd.args(&job.inputs);
        })
        .await?;
        expect_success(&output, name)
    }

    /// What `tool` tells with `--info` of `inputs`, with their unsaved texts.
    pub(crate) async fn link_info(
        &self,
        tool: LinkTool,
        inputs: &[PathBuf],
    ) -> Result<Output, String> {
        let failed = |e| format!("failed to write an unsaved song: {e}");
        let mut texts = Vec::new();
        for (path, text) in self.unsaved(inputs).await {
            let mut file = tempfile::NamedTempFile::new().map_err(failed)?;
            file.write_all(text.as_bytes()).map_err(failed)?;
            texts.push((path, file));
        }
        let cmd_path = self.command_path().await?;
        let output = run_ctrmml_cmd(&cmd_path, tool.name(), None, |cmd| {
            cmd.arg("--info");
            for (path, file) in &texts {
                cmd.arg("--text").arg(path).arg(file.path());
            }
            cmd.args(inputs);
        })
        .await?;
        expect_success(&output, tool.name())?;
        Ok(output)
    }

    /// The `inputs` open with edits that are not in their files, and their
    /// texts.
    async fn unsaved(&self, inputs: &[PathBuf]) -> Vec<(PathBuf, String)> {
        let mut unsaved = Vec::new();
        for (uri, document) in self.docs.read().await.iter() {
            let Some(path) = uri_to_path(uri) else {
                continue;
            };
            let path = canonical(&path);
            let Some(input) = inputs.iter().find(|input| canonical(input) == path) else {
                continue;
            };
            if !is_saved(&path, document) {
                unsaved.push((input.clone(), document.text.clone()));
            }
        }
        unsaved
    }
}

/// Whether the file at `path` holds the document's text. Line endings and
/// a byte order mark may differ. A file that is not UTF-8 cannot be
/// compared, so an edit since the last save decides.
fn is_saved(path: &Path, document: &OpenDocument) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let file = String::from_utf8_lossy(&bytes);
    let same = file
        .trim_start_matches('\u{feff}')
        .lines()
        .eq(document.text.lines());
    same || (matches!(file, Cow::Owned(_)) && !document.edited)
}

fn plan(
    tool: LinkTool,
    source: LinkSource,
    path: &Path,
    roots: &[PathBuf],
) -> Result<LinkJob, String> {
    if source == LinkSource::File {
        let output = match tool {
            LinkTool::Mdslink => path.parent().ok_or("invalid file path")?.to_path_buf(),
            LinkTool::Quickrom => path.with_extension("bin"),
        };
        return Ok(LinkJob::to(tool, vec![path.to_path_buf()], &output));
    }

    let dir = if path.is_dir() {
        Some(path)
    } else {
        path.parent()
    };
    let dir = dir.ok_or("invalid file path")?;
    if source == LinkSource::Directory {
        let (inputs, warning) = directory_inputs(tool, dir)?;
        return Ok(LinkJob {
            inputs,
            outputs: tool.outputs(dir, &LinkConfigOutput::default()),
            warning,
        });
    }
    let root = workspace_root(dir, roots);
    let config_path = find_config(tool, dir, root.as_deref()).ok_or_else(|| {
        format!(
            "{} not found (searched from {} up to {})",
            tool.config_name(),
            dir.display(),
            root.map_or("filesystem root".to_string(), |root| {
                root.display().to_string()
            })
        )
    })?;
    read_config(tool, &config_path)
}

/// The `.mml` / `.mds` files directly in `dir`, sorted, and a warning
/// naming subdirectories whose inputs are left out.
fn directory_inputs(tool: LinkTool, dir: &Path) -> Result<(Vec<PathBuf>, Option<String>), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("failed to read directory {}: {e}", dir.display()))?;
    let mut inputs = Vec::new();
    let mut ignored_dirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if is_link_input(&path) {
            inputs.push(path);
        } else if directory_has_inputs(&path) {
            ignored_dirs.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    if inputs.is_empty() {
        return Err(format!("no .mml or .mds files found in {}", dir.display()));
    }
    inputs.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    ignored_dirs.sort();
    let warning = (!ignored_dirs.is_empty()).then(|| {
        format!(
            "{} directory is non-recursive; ignored files in subdirectories: {}",
            tool.name(),
            ignored_dirs.join(", ")
        )
    });
    Ok((inputs, warning))
}

fn is_link_input(path: &Path) -> bool {
    has_extension(path, &["mml", "mds"]) && path.is_file()
}

fn directory_has_inputs(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .is_ok_and(|entries| entries.flatten().any(|entry| is_link_input(&entry.path())))
}

/// The tool's config file in `start_dir` or the nearest directory above
/// it within `root`.
fn find_config(tool: LinkTool, start_dir: &Path, root: Option<&Path>) -> Option<PathBuf> {
    let root = root.map(canonical);
    start_dir
        .ancestors()
        .take_while(|dir| {
            root.as_ref()
                .is_none_or(|root| canonical(dir).starts_with(root))
        })
        .map(|dir| dir.join(tool.config_name()))
        .find(|candidate| candidate.is_file())
}

fn read_config(tool: LinkTool, config_path: &Path) -> Result<LinkJob, String> {
    let shown = config_path.display();
    let text =
        std::fs::read_to_string(config_path).map_err(|e| format!("failed to read {shown}: {e}"))?;
    let config: LinkConfig =
        serde_json::from_str(&text).map_err(|e| format!("failed to parse {shown}: {e}"))?;
    if config.inputs.is_empty() {
        return Err(format!("{} has no inputs: {shown}", tool.config_name()));
    }
    // Joining keeps an absolute path as it is.
    let dir = config_path.parent().unwrap_or(Path::new(""));
    Ok(LinkJob {
        inputs: config.inputs.iter().map(|input| dir.join(input)).collect(),
        outputs: tool.outputs(dir, &config.output.unwrap_or_default()),
        warning: None,
    })
}

/// `path` with symlinks resolved, if it exists.
fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The deepest workspace root containing `path`, compared after resolving
/// symlinks.
pub(crate) fn workspace_root(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let path = canonical(path);
    roots
        .iter()
        .filter(|root| path.starts_with(canonical(root)))
        .max_by_key(|root| root.components().count())
        .cloned()
}

/// `path` relative to its workspace root, or in full outside any root.
pub(crate) fn relative_path_display(path: &Path, roots: &[PathBuf]) -> String {
    let within = |path: &Path, root: &Path| path.strip_prefix(root).ok().map(Path::to_path_buf);
    workspace_root(path, roots)
        .and_then(|root| {
            within(path, &root).or_else(|| within(&canonical(path), &canonical(&root)))
        })
        .unwrap_or_else(|| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_file_outputs_follow_the_tool() {
        let song = Path::new("/w/songs/a.mml");
        let mdslink = plan(LinkTool::Mdslink, LinkSource::File, song, &[]).expect("plan");
        assert_eq!(
            mdslink.outputs,
            ["mdsseq.bin", "mdspcm.bin", "mdsseq.inc", "mdsseq.h"]
                .map(|name| Path::new("/w/songs").join(name))
        );
        let quickrom = plan(LinkTool::Quickrom, LinkSource::File, song, &[]).expect("plan");
        assert_eq!(quickrom.outputs, [Path::new("/w/songs/a.bin")]);
    }

    #[test]
    fn directory_inputs_are_sorted_and_subdirectories_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical temp dir");
        std::fs::create_dir_all(root.join("extra")).expect("create subdirectory");
        for file in ["b.mml", "a.MDS", "notes.txt", "extra/c.mml"] {
            std::fs::write(root.join(file), b"").expect("write file");
        }

        let job = plan(
            LinkTool::Quickrom,
            LinkSource::Directory,
            &root.join("b.mml"),
            &[],
        )
        .expect("plan");
        assert_eq!(job.inputs, [root.join("a.MDS"), root.join("b.mml")]);
        assert_eq!(
            job.warning.as_deref(),
            Some("quickrom directory is non-recursive; ignored files in subdirectories: extra")
        );
        assert_eq!(job.outputs, [root.join("quickrom.bin")]);
    }

    #[test]
    fn config_is_found_above_the_document_within_the_workspace() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical temp dir");
        std::fs::create_dir_all(root.join("songs")).expect("create songs");
        std::fs::write(
            root.join("mdslink.json"),
            r#"{"inputs":["songs/a.mml"],"output":{"seq":"out/seq.bin"}}"#,
        )
        .expect("write config");

        let job = plan(
            LinkTool::Mdslink,
            LinkSource::Config,
            &root.join("songs/a.mml"),
            std::slice::from_ref(&root),
        )
        .expect("plan");
        assert_eq!(job.inputs, [root.join("songs/a.mml")]);
        assert_eq!(
            job.outputs,
            ["out/seq.bin", "mdspcm.bin", "out/seq.inc", "out/seq.h"].map(|name| root.join(name))
        );

        let missing = plan(
            LinkTool::Quickrom,
            LinkSource::Config,
            &root.join("songs/a.mml"),
            std::slice::from_ref(&root),
        )
        .expect_err("no quickrom.json");
        assert!(missing.starts_with("quickrom.json not found"), "{missing}");
    }

    #[test]
    fn displayed_paths_are_relative_to_the_deepest_root() {
        let roots = [PathBuf::from("/w"), PathBuf::from("/w/songs")];
        assert_eq!(
            relative_path_display(Path::new("/w/songs/a.vgm"), &roots),
            "a.vgm"
        );
        assert_eq!(
            relative_path_display(Path::new("/elsewhere/a.vgm"), &roots),
            "/elsewhere/a.vgm"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_root_is_the_folder_it_points_at() {
        let dir = tempfile::tempdir().expect("temp dir");
        let outer = dir.path().canonicalize().expect("canonical temp dir");
        std::fs::create_dir_all(outer.join("ws/songs")).expect("create workspace");
        std::fs::write(outer.join("mdslink.json"), r#"{"inputs":["x.mml"]}"#).expect("config");
        std::fs::write(outer.join("ws/songs/a.mml"), "").expect("song");
        std::os::unix::fs::symlink(outer.join("ws"), outer.join("link")).expect("symlink");
        let (real, linked) = (outer.join("ws"), outer.join("link"));

        for (root, opened) in [(&real, &linked), (&linked, &real), (&linked, &linked)] {
            let song = opened.join("songs/a.mml");
            let roots = std::slice::from_ref(root);
            let missing = plan(LinkTool::Mdslink, LinkSource::Config, &song, roots)
                .expect_err("the config is above the workspace");
            assert!(missing.starts_with("mdslink.json not found"), "{missing}");
            assert_eq!(relative_path_display(&song, roots), "songs/a.mml");
        }
    }

    #[test]
    fn a_document_is_saved_when_its_file_has_the_same_lines() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.mml");
        let saved = |file: &[u8], text: &str, edited: bool| {
            std::fs::write(&path, file).expect("write file");
            let text = text.to_string();
            is_saved(&path, &OpenDocument { text, edited })
        };
        assert!(saved(b"A c\nB d\n", "A c\nB d\n", true));
        assert!(saved(b"\xef\xbb\xbfA c\r\nB d\r\n", "A c\nB d\n", true));
        assert!(!saved(b"A c\n", "A cd\n", false));

        let shift_jis = b"#title \x83\x65\n";
        assert!(saved(shift_jis, "#title \u{30c6}\n", false));
        assert!(!saved(shift_jis, "#title \u{30c6}\u{30c6}\n", true));

        std::fs::remove_file(&path).expect("remove file");
        let text = "A c\n".to_string();
        assert!(!is_saved(
            &path,
            &OpenDocument {
                text,
                edited: false
            }
        ));
    }
}

use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::atomic::Ordering;

use ctrmml_lang_core::{utf16_character_to_byte_offset, PlaybackPosition};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tower_lsp::lsp_types::{notification::Notification, MessageType};
use tower_lsp::Client;

use crate::backend::Backend;
use crate::ctrmml_cmd::CTRMML_CMD_NAME;
use crate::diagnostics::{document_error, playback_marks};
use crate::utils::{line_at, uri_to_path};

/// A `ctrmml-cmd play` subprocess, which may have finished.
pub(crate) struct Playback {
    uri: String,
    child: Child,
    /// Ends the follower, which then reports the end of the song.
    stop: oneshot::Sender<()>,
    follower: JoinHandle<()>,
    /// Feeds edits of the document to the song. `None` for a preview: its
    /// text and its positions are not the document's.
    edits: Option<watch::Sender<String>>,
}

/// Masks of muted channels by chip ID. A chip without an entry has 0.
pub(crate) type Mutes = BTreeMap<u32, u32>;

/// A line `ctrmml-cmd play --follow` prints.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum PlaybackMessage {
    Highlight {
        ticks: u32,
        positions: Vec<PlaybackPosition>,
    },
    PlaybackError {
        message: String,
    },
}

/// Where a played song is. `ticks` is `None` once it stopped.
#[derive(Serialize, Deserialize)]
struct PlaybackTicks {
    uri: String,
    ticks: Option<u32>,
}

impl Notification for PlaybackTicks {
    type Params = Self;
    const METHOD: &'static str = "ctrmml/playback";
}

impl Backend {
    /// Play `text`, stopping the playback before it. `live` means that
    /// `text` is the document `uri`: its playing notes are marked and later
    /// edits are heard without a restart.
    pub(crate) async fn play(
        &self,
        uri: String,
        text: String,
        start: Option<(u32, u32)>,
        live: bool,
    ) -> Result<(), String> {
        let seq = self.playback_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let cmd_path = self.command_path().await?;
        let path = uri_to_path(&uri).ok_or("invalid file uri")?;
        let mut slot = self.playback.lock().await;
        if self.playback_seq.load(Ordering::SeqCst) != seq {
            return Ok(());
        }
        self.stop(&mut slot).await;

        let mut cmd = Command::new(&cmd_path);
        cmd.args(["play", "--stdin", "--path"])
            .arg(&path)
            .arg("--follow");
        if live {
            cmd.arg("--hot-reload");
        }
        if let Some((line, character)) = start {
            cmd.arg("--start").arg(start_arg(&text, line, character));
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("failed to spawn {CTRMML_CMD_NAME} play: {e}"))?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(format!("failed to capture {CTRMML_CMD_NAME} play"));
        };

        let (edits, song) = watch::channel(text);
        let mutes = self.mutes.subscribe();
        tokio::spawn(async move {
            if let Err(err) = write_song(stdin, song, mutes, live).await {
                eprintln!("ctrmml-lsp: writing the song failed: {err}");
            }
        });
        let backend = self.clone();
        let followed = uri.clone();
        let (stop, stopped) = oneshot::channel();
        *slot = Some(Playback {
            uri,
            child,
            stop,
            follower: tokio::spawn(async move {
                tokio::select! {
                    _ = stopped => {}
                    () = backend.follow(&followed, live, stdout, stderr) => {}
                }
                if live {
                    backend.notify_ticks(&followed, None).await;
                }
            }),
            edits: live.then_some(edits),
        });
        Ok(())
    }

    /// Show what the child reports until it exits.
    async fn follow(&self, uri: &str, live: bool, stdout: ChildStdout, stderr: ChildStderr) {
        // Keep reading stderr so the child never blocks on a full pipe.
        let stderr = tokio::spawn(relay_stderr(stderr, self.client.clone()));
        let mut lines = BufReader::new(stdout).lines();
        let mut last_positions: Option<Vec<PlaybackPosition>> = None;
        let mut failed = false;
        while let Ok(Some(line)) = lines.next_line().await {
            match serde_json::from_str(&line) {
                Ok(PlaybackMessage::Highlight { ticks, positions }) => {
                    if live {
                        self.notify_ticks(uri, Some(ticks)).await;
                    }
                    if live && last_positions.as_ref() != Some(&positions) {
                        let text = self.document_text(uri).await.unwrap_or_default();
                        let marks = playback_marks(&text, &positions);
                        self.diagnostics.set_playback(uri, marks).await;
                    }
                    last_positions = Some(positions);
                }
                Ok(PlaybackMessage::PlaybackError { message }) => {
                    self.show_failure(uri, live, message).await;
                    failed = true;
                }
                Err(_) => {}
            }
        }

        // Output on stderr before any playback means the song never
        // started (compile or audio failure).
        let printed = stderr.await.unwrap_or_default();
        if last_positions.is_none() && !failed && !printed.trim().is_empty() {
            self.show_failure(uri, live, printed.trim().to_string())
                .await;
            failed = true;
        }
        if live && failed {
            self.diagnostics.expire_playback_on_check(uri).await;
        } else if live {
            self.diagnostics.set_playback(uri, Vec::new()).await;
        }
    }

    async fn notify_ticks(&self, uri: &str, ticks: Option<u32>) {
        if self.session().init.client.playback_notifications {
            let uri = uri.to_string();
            self.client
                .send_notification::<PlaybackTicks>(PlaybackTicks { uri, ticks })
                .await;
        }
    }

    async fn show_failure(&self, uri: &str, live: bool, message: String) {
        if live {
            let error = document_error("ctrmml-playback", message);
            self.diagnostics.set_playback(uri, vec![error]).await;
        } else {
            self.client.show_message(MessageType::ERROR, message).await;
        }
    }

    /// Let a running playback of `uri` go on with the edited `text`.
    pub(crate) async fn push_playback_update(&self, uri: &str, text: &str) {
        if let Some(playback) = self.playback.lock().await.as_ref() {
            if let Some(edits) = playback.edits.as_ref().filter(|_| playback.uri == uri) {
                // Fails once the child has exited.
                let _ = edits.send(text.to_string());
            }
        }
    }

    /// `[[chip, mask], ...]`. The other chips keep their masks.
    pub(crate) fn set_mutes(&self, args: Vec<Value>) {
        if let Ok(masks) = serde_json::from_value::<Vec<(u32, u32)>>(Value::Array(args)) {
            self.mutes.send_modify(|mutes| mutes.extend(masks));
        }
    }

    pub(crate) async fn stop_playback(&self) {
        self.playback_seq.fetch_add(1, Ordering::SeqCst);
        self.stop(&mut *self.playback.lock().await).await;
    }

    async fn stop(&self, slot: &mut Option<Playback>) {
        let Some(mut playback) = slot.take() else {
            return;
        };
        // Wait for the follower, so it cannot mark notes after the clear.
        let _ = playback.stop.send(());
        let _ = playback.follower.await;
        let _ = playback.child.kill().await;
        if playback.edits.is_some() {
            self.diagnostics
                .set_playback(&playback.uri, Vec::new())
                .await;
        }
    }
}

/// Write the song to the child, and when `live` each newer text as another
/// `UPDATE <bytes>` frame and the masks as they change. Texts replaced
/// before their turn are skipped.
async fn write_song(
    mut stdin: ChildStdin,
    mut song: watch::Receiver<String>,
    mut mutes: watch::Receiver<Mutes>,
    live: bool,
) -> std::io::Result<()> {
    if !live {
        let text = song.borrow().clone();
        return stdin.write_all(text.as_bytes()).await;
    }
    let mut sent = Mutes::new();
    let mut edited = true;
    loop {
        let mut frames = mute_frames(&mutes.borrow_and_update(), &mut sent);
        if edited {
            let text = song.borrow_and_update();
            frames += &format!("UPDATE {}\n{}\n", text.len(), *text);
        }
        stdin.write_all(frames.as_bytes()).await?;
        let changed = tokio::select! {
            changed = song.changed() => { edited = true; changed }
            changed = mutes.changed() => { edited = false; changed }
        };
        if changed.is_err() {
            return Ok(());
        }
    }
}

/// `MUTE <chip> <mask>` frames for the masks that differ from the `sent` ones.
fn mute_frames(mutes: &Mutes, sent: &mut Mutes) -> String {
    let mut frames = String::new();
    for (&chip, &mask) in mutes {
        if sent.insert(chip, mask).unwrap_or(0) != mask {
            frames += &format!("MUTE {chip} {mask}\n");
        }
    }
    frames
}

/// Log the child's stderr, surfacing failed hot reloads that leave the
/// edit unplayed. Returns the text read, up to a limit.
async fn relay_stderr(stderr: ChildStderr, client: Client) -> String {
    const KEEP: usize = 4096;
    let mut lines = BufReader::new(stderr).lines();
    let mut kept = String::new();
    let mut last_shown: Option<String> = None;
    while let Ok(Some(line)) = lines.next_line().await {
        client
            .log_message(
                MessageType::WARNING,
                format!("{CTRMML_CMD_NAME} play: {line}"),
            )
            .await;
        if line.starts_with("hot-reload: relink failed") && last_shown.as_ref() != Some(&line) {
            client
                .show_message(MessageType::WARNING, line.clone())
                .await;
            last_shown = Some(line.clone());
        }
        if kept.len() < KEEP {
            kept.push_str(&line);
            kept.push('\n');
        }
    }
    kept
}

/// `--start` takes a 1-based line and a 1-based byte column.
fn start_arg(text: &str, line: u32, character: u32) -> String {
    let column = utf16_character_to_byte_offset(line_at(text, line), character);
    format!("{}:{}", line + 1, column + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_position_is_one_based_in_bytes() {
        assert_eq!(start_arg("A cdef\n", 0, 2), "1:3");
        assert_eq!(start_arg("; x\r\nA cdef\n", 1, 0), "2:1");
        // `あ` is one UTF-16 unit and three bytes.
        assert_eq!(start_arg("Aあ c\n", 0, 3), "1:6");
    }

    #[test]
    fn mute_frames_are_the_masks_the_child_does_not_have() {
        let mut sent = Mutes::new();
        assert_eq!(mute_frames(&Mutes::from([(0, 0), (2, 0)]), &mut sent), "");
        let mutes = Mutes::from([(0, 9), (2, 5)]);
        assert_eq!(mute_frames(&mutes, &mut sent), "MUTE 0 9\nMUTE 2 5\n");
        assert_eq!(mute_frames(&mutes, &mut sent), "");
        let mutes = Mutes::from([(0, 9), (2, 0)]);
        assert_eq!(mute_frames(&mutes, &mut sent), "MUTE 2 0\n");
    }

    #[test]
    fn reads_the_messages_of_the_child() {
        let highlight = r#"{"type":"highlight","ticks":24,"positions":[{"line":0,"col":2}]}"#;
        assert!(matches!(
            serde_json::from_str(highlight),
            Ok(PlaybackMessage::Highlight { ticks: 24, positions }) if positions.len() == 1
        ));
        let error = r#"{"type":"playback_error","message":"PCM mixing is unsupported"}"#;
        assert!(matches!(
            serde_json::from_str(error),
            Ok(PlaybackMessage::PlaybackError { message }) if message == "PCM mixing is unsupported"
        ));
    }
}

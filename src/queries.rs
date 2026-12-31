//! Commands that return data for the views of a client. They run on edits
//! and cursor moves, so a failure is only `None`.

use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::sync::oneshot;
use tower_lsp::lsp_types::{Position, Url};

use crate::backend::Backend;
use crate::ctrmml_cmd::run_ctrmml_cmd;
use crate::utils::uri_to_path;

impl Backend {
    /// `[uri]`: what `ctrmml-cmd tracks` prints for the document. A newer
    /// call for the same document ends this one with `None`.
    pub(crate) async fn query_tracks(&self, args: &[Value]) -> Option<Value> {
        let uri = self.document_arg(args).await?;
        let (latest, superseded) = oneshot::channel::<()>();
        // Drops the sender of the call before, which that call waits for.
        self.track_queries
            .lock()
            .expect("track queries lock")
            .insert(uri.clone(), latest);
        let run = async {
            let text = self.document_text(uri.as_str()).await?;
            self.song_json("tracks", &uri, &text, &[]).await
        };
        tokio::select! {
            tracks = run => tracks,
            _ = superseded => None,
        }
    }

    /// `[uri, line, character]`: the compiled tick at a UTF-16 position.
    pub(crate) async fn query_cursor_tick(&self, args: &[Value]) -> Option<Value> {
        let uri = self.document_arg(args).await?;
        let position = position_arg(args)?;
        let text = self.document_text(uri.as_str()).await?;
        let timing = self.cursor_tick(&uri, &text, position).await?;
        Some(json!(timing))
    }

    /// `[uri]`: the patches `@N fm` completes with in the document.
    pub(crate) async fn query_fm_patches(&self, args: &[Value]) -> Option<Value> {
        let uri = self.document_arg(args).await?;
        let patches = self.fm_patches(uri.as_str()).await;
        let patches = patches
            .iter()
            .map(|patch| json!({ "name": patch.name, "path": patch.rel_path, "mml": &*patch.mml }));
        Some(patches.collect())
    }

    /// Parsed, as open documents are kept under the parsed spelling.
    async fn document_arg(&self, args: &[Value]) -> Option<Url> {
        Url::parse(&self.resolve_uri_arg(args).await.ok()?).ok()
    }

    /// The JSON that a `ctrmml-cmd` subcommand prints for `text`, the
    /// document `uri`.
    pub(crate) async fn song_json<T: DeserializeOwned>(
        &self,
        subcommand: &str,
        uri: &Url,
        text: &str,
        args: &[&str],
    ) -> Option<T> {
        let cmd_path = self.command_path().await.ok()?;
        let output = run_ctrmml_cmd(&cmd_path, subcommand, Some(text), |cmd| {
            cmd.arg("--stdin");
            if let Some(path) = uri_to_path(uri.as_str()) {
                cmd.arg("--path").arg(path);
            }
            cmd.args(args);
        })
        .await
        .ok()?;
        if !output.status.success() {
            return None;
        }
        serde_json::from_slice(&output.stdout).ok()
    }
}

/// The line and character after the URI.
fn position_arg(args: &[Value]) -> Option<Position> {
    let number = |index: usize| u32::try_from(args.get(index)?.as_u64()?).ok();
    Some(Position::new(number(1)?, number(2)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_needs_a_line_and_a_character() {
        let uri = "file:///song.mml";
        assert_eq!(
            position_arg(&[json!(uri), json!(3), json!(7)]),
            Some(Position::new(3, 7))
        );
        for args in [
            json!([uri]),
            json!([uri, 3]),
            json!([uri, 3, -1]),
            json!([uri, "3", 7]),
        ] {
            assert_eq!(position_arg(args.as_array().expect("array")), None);
        }
    }
}

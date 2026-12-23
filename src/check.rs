use std::process::Output;
use std::time::Duration;

use tower_lsp::lsp_types::{Diagnostic, MessageType};

use crate::backend::Backend;
use crate::ctrmml_cmd::{expect_success, output_message, run_ctrmml_cmd};
use crate::diagnostics::{check_diagnostics, document_error};
use crate::utils::{is_mml_uri, uri_to_path};

/// Wait after an edit before checking, so a burst of keystrokes runs one check.
pub(crate) const CHECK_DEBOUNCE: Duration = Duration::from_millis(150);

impl Backend {
    /// Check `uri` after `delay`, replacing any check still pending or
    /// running for it. Only the latest check publishes.
    pub(crate) fn schedule_check(&self, uri: String, delay: Duration) {
        if !is_mml_uri(&uri) {
            return;
        }
        // Held until the check is registered, which it looks up itself.
        let mut checks = self.checks.lock().expect("checks lock");
        let backend = self.clone();
        let task_uri = uri.clone();
        let task = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let failure = backend.run_check(&task_uri).await.err();
            backend.report_check_failure(failure).await;
        });
        if let Some(previous) = checks.insert(uri, task.abort_handle()) {
            previous.abort();
        }
    }

    pub(crate) fn cancel_check(&self, uri: &str) {
        if let Some(check) = self.checks.lock().expect("checks lock").remove(uri) {
            check.abort();
        }
    }

    /// Log why a check could not run. The user sees a reason once, until a
    /// check runs again.
    async fn report_check_failure(&self, failure: Option<String>) {
        let mut shown = self.check_failure.lock().await;
        if let Some(err) = &failure {
            let message = format!("ctrmml check: {err}");
            if *shown == failure {
                self.client.log_message(MessageType::WARNING, message).await;
            } else {
                self.client.show_message(MessageType::ERROR, message).await;
            }
        }
        *shown = failure;
    }

    async fn run_check(&self, uri: &str) -> Result<(), String> {
        let cmd_path = self.command_path().await?;
        let path = uri_to_path(uri).ok_or("invalid file uri")?;
        let text = self.document_text(uri).await;
        let output = run_ctrmml_cmd(&cmd_path, "check", text.as_deref(), |cmd| {
            cmd.arg("--json");
            if text.is_some() {
                cmd.args(["--stdin", "--path"]);
            }
            cmd.arg(&path);
        })
        .await?;
        let diagnostics = output_diagnostics(text.as_deref().unwrap_or_default(), &output);

        let id = tokio::task::id();
        let is_current = || {
            let checks = self.checks.lock().expect("checks lock");
            checks.get(uri).is_some_and(|latest| latest.id() == id)
        };
        self.diagnostics
            .set_check(uri, diagnostics, is_current)
            .await;
        Ok(())
    }
}

/// Diagnostics for `ctrmml-cmd check --json` output. Output that is not a
/// report becomes one error at the start of the document.
fn output_diagnostics(text: &str, output: &Output) -> Vec<Diagnostic> {
    match serde_json::from_str(&String::from_utf8_lossy(&output.stdout)) {
        Ok(report) => check_diagnostics(text, &report),
        Err(_) => expect_success(output, "check")
            .err()
            .or_else(|| output_message(output))
            .map(|message| document_error("ctrmml-check", message))
            .into_iter()
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;
    use std::process::ExitStatus;

    use tower_lsp::lsp_types::Position;

    use super::*;

    fn output(stdout: &str, stderr: &str) -> Output {
        Output {
            status: ExitStatus::default(),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn report_messages_become_diagnostics() {
        let report =
            r#"{"errors":[{"message":"bad","line":1,"col":3,"length":1,"code":""}],"warnings":[]}"#;
        let diagnostics = output_diagnostics("A cd\n", &output(report, ""));
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].range.start, Position::new(0, 2));
    }

    #[test]
    fn unreadable_output_becomes_one_error_at_the_start() {
        let diagnostics = output_diagnostics("A cd\n", &output("", "song.mml:1:3: bad\n"));
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message, "song.mml:1:3: bad");
        assert_eq!(diagnostics[0].range.start, Position::new(0, 0));
    }

    #[test]
    fn a_run_that_dies_without_output_becomes_one_error() {
        let died = Output {
            status: ExitStatus::from_raw(11),
            ..output("", "")
        };
        let diagnostics = output_diagnostics("A cd\n", &died);
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0]
            .message
            .starts_with("ctrmml-cmd check failed: "));
    }

    #[test]
    fn a_clean_run_without_a_report_publishes_nothing() {
        assert!(output_diagnostics("A cd\n", &output("", "")).is_empty());
    }
}

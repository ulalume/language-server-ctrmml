//! Diagnostics of each document, from checks and from playback.

use std::collections::HashMap;

use ctrmml_lang_core::{
    check_report_to_diagnostics, playback_ranges, CheckReport, PlaybackPosition, Severity,
};
use tokio::sync::Mutex;
use tower_lsp::lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString, Range, Url};
use tower_lsp::Client;

use crate::convert::lsp_range;

pub(crate) fn playback_marks(text: &str, positions: &[PlaybackPosition]) -> Vec<Diagnostic> {
    playback_ranges(text, positions)
        .into_iter()
        .map(|range| Diagnostic {
            range: lsp_range(range),
            severity: Some(DiagnosticSeverity::HINT),
            source: Some("ctrmml-playback".to_string()),
            message: "playback".to_string(),
            ..Diagnostic::default()
        })
        .collect()
}

pub(crate) fn check_diagnostics(text: &str, report: &CheckReport) -> Vec<Diagnostic> {
    check_report_to_diagnostics(text, report)
        .into_iter()
        .map(|diagnostic| Diagnostic {
            range: lsp_range(diagnostic.range),
            severity: Some(match diagnostic.severity {
                Severity::Error => DiagnosticSeverity::ERROR,
                Severity::Warning => DiagnosticSeverity::WARNING,
            }),
            source: Some("ctrmml-check".to_string()),
            message: diagnostic.message,
            code: diagnostic.code.map(NumberOrString::String),
            ..Diagnostic::default()
        })
        .collect()
}

/// An error about the whole document, shown at its start.
pub(crate) fn document_error(source: &str, message: String) -> Diagnostic {
    Diagnostic {
        range: Range::default(),
        severity: Some(DiagnosticSeverity::ERROR),
        source: Some(source.to_string()),
        message,
        ..Diagnostic::default()
    }
}

/// `publishDiagnostics` replaces the whole set for a URI, so check results
/// and playback marks are kept apart here and published merged.
#[derive(Default)]
struct Layers {
    check: Vec<Diagnostic>,
    playback: Vec<Diagnostic>,
    playback_expires_on_check: bool,
}

impl Layers {
    fn set_check(&mut self, diagnostics: Vec<Diagnostic>) {
        if self.playback_expires_on_check {
            self.set_playback(Vec::new());
        }
        self.check = diagnostics;
    }

    fn set_playback(&mut self, diagnostics: Vec<Diagnostic>) {
        self.playback = diagnostics;
        self.playback_expires_on_check = false;
    }

    fn merged(&self) -> Vec<Diagnostic> {
        [self.check.as_slice(), &self.playback].concat()
    }
}

pub(crate) struct Diagnostics {
    client: Client,
    /// Keyed by the parsed URI: clients spell the same document differently
    /// in command arguments and notifications.
    documents: Mutex<HashMap<Url, Layers>>,
}

impl Diagnostics {
    pub(crate) fn new(client: Client) -> Self {
        Self {
            client,
            documents: Mutex::default(),
        }
    }

    /// Replace the check results, unless `is_current` says that a newer
    /// check has taken over.
    pub(crate) async fn set_check(
        &self,
        uri: &str,
        diagnostics: Vec<Diagnostic>,
        is_current: impl FnOnce() -> bool,
    ) {
        self.update(uri, |layers| {
            let current = is_current();
            if current {
                layers.set_check(diagnostics);
            }
            current
        })
        .await;
    }

    /// Replace the playback marks.
    pub(crate) async fn set_playback(&self, uri: &str, diagnostics: Vec<Diagnostic>) {
        self.update(uri, |layers| {
            layers.set_playback(diagnostics);
            true
        })
        .await;
    }

    /// Leave the playback layer standing until the next check replaces it.
    pub(crate) async fn expire_playback_on_check(&self, uri: &str) {
        self.update(uri, |layers| {
            layers.playback_expires_on_check = true;
            false
        })
        .await;
    }

    /// Publish the document's diagnostics if `apply` returns true. The lock
    /// is held while publishing, so clients get the sets in order.
    async fn update(&self, uri: &str, apply: impl FnOnce(&mut Layers) -> bool) {
        let Ok(uri) = Url::parse(uri) else {
            return;
        };
        let mut documents = self.documents.lock().await;
        let layers = documents.entry(uri.clone()).or_default();
        let publish = apply(layers);
        let merged = layers.merged();
        if merged.is_empty() {
            documents.remove(&uri);
        }
        if publish {
            self.client.publish_diagnostics(uri, merged, None).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(layers: &Layers) -> Vec<String> {
        layers.merged().into_iter().map(|d| d.message).collect()
    }

    fn error(message: &str) -> Vec<Diagnostic> {
        vec![document_error("test", message.to_string())]
    }

    #[test]
    fn check_results_and_playback_marks_replace_only_themselves() {
        let mut layers = Layers::default();
        layers.set_playback(error("mark"));
        layers.set_check(error("check"));
        assert_eq!(messages(&layers), ["check", "mark"]);
        layers.set_playback(error("next mark"));
        assert_eq!(messages(&layers), ["check", "next mark"]);
        layers.set_playback(Vec::new());
        assert_eq!(messages(&layers), ["check"]);
    }

    #[test]
    fn a_standing_playback_error_expires_on_the_next_check() {
        let mut layers = Layers::default();
        layers.set_playback(error("playback failed"));
        layers.playback_expires_on_check = true;
        layers.set_check(error("check"));
        assert_eq!(messages(&layers), ["check"]);

        layers.playback_expires_on_check = true;
        layers.set_playback(error("mark"));
        layers.set_check(error("check"));
        assert_eq!(messages(&layers), ["check", "mark"]);
    }
}

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{atomic::AtomicU64, Arc, OnceLock},
};

use serde_json::Value;
use tokio::sync::{oneshot, watch, Mutex, OnceCell, RwLock};
use tokio::task::AbortHandle;
use tower_lsp::{lsp_types::Url, Client};

use crate::config::{Initialization, Settings};
use crate::ctrmml_cmd::resolve_command_path;
use crate::diagnostics::Diagnostics;
use crate::fm_completion::FmPatchCache;
use crate::playback::{Mutes, Playback};
use crate::utils::{is_mml_uri, read_file_text};
use crate::workspace_files::WorkspaceFiles;

/// Client facts fixed by `initialize`.
#[derive(Default)]
pub(crate) struct Session {
    pub(crate) init: Initialization,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) supports_completion_as_is: bool,
    pub(crate) supports_code_action_resolve: bool,
    pub(crate) supports_configuration: bool,
    pub(crate) supports_configuration_registration: bool,
}

/// The resolved `ctrmml-cmd`, for one configured path.
#[derive(Default)]
struct CommandPath {
    configured: Option<String>,
    resolved: Arc<OnceCell<String>>,
}

pub(crate) struct OpenDocument {
    pub(crate) text: String,
    /// Whether it changed since it was opened or saved.
    pub(crate) edited: bool,
}

/// Server state. Cloning shares it, so handlers can hand work to tasks.
#[derive(Clone)]
pub(crate) struct Backend {
    pub(crate) client: Client,
    pub(crate) docs: Arc<RwLock<HashMap<String, OpenDocument>>>,
    session: Arc<OnceLock<Session>>,
    settings: Arc<std::sync::RwLock<Settings>>,
    /// Counts configuration changes, so a slow read cannot overwrite a newer one.
    pub(crate) settings_seq: Arc<AtomicU64>,
    command_path: Arc<std::sync::Mutex<CommandPath>>,
    pub(crate) workspace_files: Arc<WorkspaceFiles>,
    pub(crate) fm_patches: Arc<FmPatchCache>,
    pub(crate) diagnostics: Arc<Diagnostics>,
    /// The latest check scheduled for each document.
    pub(crate) checks: Arc<std::sync::Mutex<HashMap<String, AbortHandle>>>,
    /// Why the last check could not run.
    pub(crate) check_failure: Arc<Mutex<Option<String>>>,
    /// Ends the latest `ctrmml.tracks` of each document when dropped.
    pub(crate) track_queries: Arc<std::sync::Mutex<HashMap<Url, oneshot::Sender<()>>>>,
    pub(crate) playback: Arc<Mutex<Option<Playback>>>,
    /// Counts requests to play or stop, so only the last one takes effect.
    pub(crate) playback_seq: Arc<AtomicU64>,
    /// For the song that plays and later ones.
    pub(crate) mutes: Arc<watch::Sender<Mutes>>,
    pub(crate) last_doc: Arc<RwLock<Option<String>>>,
}

impl Backend {
    pub(crate) fn new(client: Client) -> Self {
        Self {
            diagnostics: Arc::new(Diagnostics::new(client.clone())),
            client,
            docs: Arc::default(),
            session: Arc::default(),
            settings: Arc::default(),
            settings_seq: Arc::default(),
            command_path: Arc::default(),
            workspace_files: Arc::default(),
            fm_patches: Arc::default(),
            checks: Arc::default(),
            check_failure: Arc::default(),
            track_queries: Arc::default(),
            playback: Arc::default(),
            playback_seq: Arc::default(),
            mutes: Arc::default(),
            last_doc: Arc::default(),
        }
    }

    pub(crate) fn session(&self) -> &Session {
        self.session.get_or_init(Session::default)
    }

    pub(crate) fn start_session(&self, session: Session) {
        self.set_settings(session.init.settings.clone());
        let _ = self.session.set(session);
    }

    pub(crate) fn settings(&self) -> Settings {
        self.settings.read().expect("settings lock").clone()
    }

    pub(crate) fn set_settings(&self, settings: Settings) {
        *self.settings.write().expect("settings lock") = settings;
    }

    pub(crate) async fn resolve_uri_arg(&self, args: &[Value]) -> Result<String, String> {
        if let Some(Value::String(uri)) = args.first() {
            return Ok(uri.clone());
        }
        let last_doc = self.last_doc.read().await.clone();
        last_doc.ok_or_else(|| "no active document".to_string())
    }

    pub(crate) async fn set_open_text(&self, uri: &str, text: String, edited: bool) {
        let document = OpenDocument { text, edited };
        self.docs.write().await.insert(uri.to_string(), document);
        *self.last_doc.write().await = Some(uri.to_string());
    }

    pub(crate) async fn open_text(&self, uri: &str) -> Option<String> {
        let docs = self.docs.read().await;
        docs.get(uri).map(|document| document.text.clone())
    }

    /// The text of an open `.mml` document.
    pub(crate) async fn open_song(&self, uri: &Url) -> Option<String> {
        if !is_mml_uri(uri.as_str()) {
            return None;
        }
        self.open_text(uri.as_str()).await
    }

    /// The open document's text, else the file's.
    pub(crate) async fn document_text(&self, uri: &str) -> Option<String> {
        if let Some(text) = self.open_text(uri).await {
            return Some(text);
        }
        let uri = uri.to_string();
        tokio::task::spawn_blocking(move || read_file_text(&uri))
            .await
            .ok()
            .flatten()
    }

    pub(crate) async fn require_text(&self, uri: &str) -> Result<String, String> {
        self.document_text(uri)
            .await
            .ok_or_else(|| "failed to read mml text".to_string())
    }

    /// The `ctrmml-cmd` to run, resolved once per configured path.
    /// Resolution runs in its own task, so a cancelled caller does not
    /// abort a download.
    pub(crate) async fn command_path(&self) -> Result<String, String> {
        let config_path = self.settings().command_path;
        let cell = {
            let mut current = self.command_path.lock().expect("command path lock");
            if current.configured != config_path {
                *current = CommandPath {
                    configured: config_path.clone(),
                    resolved: Arc::default(),
                };
            }
            Arc::clone(&current.resolved)
        };
        if let Some(path) = cell.get() {
            return Ok(path.clone());
        }
        tokio::spawn(async move {
            cell.get_or_try_init(|| resolve_command_path(config_path))
                .await
                .cloned()
        })
        .await
        .map_err(|e| format!("failed to resolve ctrmml-cmd: {e}"))?
    }
}

use std::sync::atomic::Ordering;
use std::time::Duration;

use ctrmml_lang_core::completion::{
    completion_plan, completion_resolve, CompletionPlan, DataPayload, DataRequest,
};
use ctrmml_lang_core::docs::COMPLETION_TRIGGER_CHARACTERS;
use ctrmml_lang_core::{code_lens, definition_at, document_symbols, hover_at};
use serde_json::{json, Value};
use tower_lsp::{jsonrpc::Result, lsp_types::*, LanguageServer};

use crate::backend::{Backend, Session};
use crate::check::CHECK_DEBOUNCE;
use crate::commands::command_ids;
use crate::config::initialization;
use crate::convert::{
    core_pos, lsp_code_lens, lsp_completion_item, lsp_document_symbol, lsp_range,
};
use crate::utils::is_mml_uri;

/// The configuration section the server reads.
const CONFIGURATION_SECTION: &str = "ctrmml";

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        let init = initialization(
            params.initialization_options.as_ref(),
            params.client_info.as_ref().map(|info| info.name.as_str()),
        );
        let commands = command_ids(&init.client);
        let folders = match params.workspace_folders {
            Some(folders) => folders.into_iter().map(|folder| folder.uri).collect(),
            None => Vec::from_iter(params.root_uri),
        };

        let capabilities = json!(params.capabilities);
        let supports = |pointer: &str| capabilities.pointer(pointer) == Some(&json!(true));
        let lists = |pointer: &str, value: Value| {
            capabilities
                .pointer(pointer)
                .and_then(Value::as_array)
                .is_some_and(|values| values.contains(&value))
        };
        let supports_code_action_resolve = supports("/textDocument/codeAction/dataSupport")
            && lists(
                "/textDocument/codeAction/resolveSupport/properties",
                json!("edit"),
            );
        self.start_session(Session {
            init,
            roots: folders
                .iter()
                .filter_map(|folder| folder.to_file_path().ok())
                .collect(),
            supports_completion_as_is: lists(
                "/textDocument/completion/completionItem/insertTextModeSupport/valueSet",
                json!(InsertTextMode::AS_IS),
            ),
            supports_code_action_resolve,
            supports_configuration: supports("/workspace/configuration"),
            supports_configuration_registration: supports(
                "/workspace/didChangeConfiguration/dynamicRegistration",
            ),
        });

        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Options(
                    TextDocumentSyncOptions {
                        open_close: Some(true),
                        change: Some(TextDocumentSyncKind::FULL),
                        save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                            include_text: Some(false),
                        })),
                        ..TextDocumentSyncOptions::default()
                    },
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                completion_provider: Some(CompletionOptions {
                    resolve_provider: Some(false),
                    trigger_characters: Some(
                        COMPLETION_TRIGGER_CHARACTERS
                            .iter()
                            .map(|character| character.to_string())
                            .collect(),
                    ),
                    ..CompletionOptions::default()
                }),
                definition_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                execute_command_provider: Some(ExecuteCommandOptions {
                    commands,
                    ..ExecuteCommandOptions::default()
                }),
                code_action_provider: Some(if supports_code_action_resolve {
                    CodeActionProviderCapability::Options(CodeActionOptions {
                        resolve_provider: Some(true),
                        ..CodeActionOptions::default()
                    })
                } else {
                    CodeActionProviderCapability::Simple(true)
                }),
                code_lens_provider: Some(CodeLensOptions {
                    resolve_provider: Some(false),
                }),
                ..ServerCapabilities::default()
            },
            ..InitializeResult::default()
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        if !self.session().supports_configuration_registration {
            return;
        }
        // Once registered, clients notify changes to the `ctrmml` section.
        let client = self.client.clone();
        tokio::spawn(async move {
            let registration = Registration {
                id: "ctrmml-configuration".to_string(),
                method: "workspace/didChangeConfiguration".to_string(),
                register_options: Some(json!({ "section": CONFIGURATION_SECTION })),
            };
            if let Err(error) = client.register_capability(vec![registration]).await {
                eprintln!("configuration registration failed: {error}");
            }
        });
    }

    /// Re-read the settings: pulled with `workspace/configuration` when the
    /// client answers it with an object, else taken from the notification.
    async fn did_change_configuration(&self, params: DidChangeConfigurationParams) {
        let seq = self.settings_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        tokio::spawn(async move {
            let pulled = if this.session().supports_configuration {
                let item = ConfigurationItem {
                    scope_uri: None,
                    section: Some(CONFIGURATION_SECTION.to_string()),
                };
                this.client
                    .configuration(vec![item])
                    .await
                    .ok()
                    .and_then(|mut values| values.pop())
                    .filter(Value::is_object)
            } else {
                None
            };
            let Some(value) = pulled.or(Some(params.settings).filter(Value::is_object)) else {
                return;
            };
            if this.settings_seq.load(Ordering::SeqCst) != seq {
                return;
            }
            this.set_settings(this.session().init.configured(&value));
        });
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        self.set_open_text(&uri, params.text_document.text, false)
            .await;
        self.schedule_check(uri, Duration::ZERO);
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        if let Some(change) = params.content_changes.into_iter().last() {
            // Before waiting for the playback, as requests read the open text.
            self.set_open_text(&uri, change.text.clone(), true).await;
            self.push_playback_update(&uri, &change.text).await;
        }
        self.schedule_check(uri, CHECK_DEBOUNCE);
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        if let Some(document) = self.docs.write().await.get_mut(&uri) {
            document.edited = false;
        }
        self.schedule_check(uri, Duration::ZERO);
    }

    /// Forget the document and its check results. A playback started from
    /// it keeps playing until stopped.
    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        self.docs.write().await.remove(&uri);
        self.last_doc
            .write()
            .await
            .take_if(|last_doc| *last_doc == uri);
        self.cancel_check(&uri);
        self.diagnostics.set_check(&uri, Vec::new(), || true).await;
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let TextDocumentPositionParams {
            text_document,
            position,
        } = params.text_document_position_params;
        let Some(text) = self.open_text(text_document.uri.as_str()).await else {
            return Ok(None);
        };
        let hover = hover_at(&text, position.line, position.character);
        Ok(hover.map(|info| Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: info.markdown,
            }),
            range: Some(Range::new(
                Position::new(position.line, info.start),
                Position::new(position.line, info.end),
            )),
        }))
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let TextDocumentPositionParams {
            text_document: TextDocumentIdentifier { uri },
            position,
        } = params.text_document_position_params;
        let Some(text) = self.open_song(&uri).await else {
            return Ok(None);
        };
        let range = definition_at(&text, position.line, position.character);
        Ok(range.map(|range| Location::new(uri, lsp_range(range)).into()))
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let Some(text) = self.open_song(&params.text_document.uri).await else {
            return Ok(None);
        };
        let symbols = document_symbols(&text).into_iter();
        Ok(Some(
            symbols.map(lsp_document_symbol).collect::<Vec<_>>().into(),
        ))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let TextDocumentPositionParams {
            text_document: TextDocumentIdentifier { uri },
            position,
        } = params.text_document_position;
        let Some(text) = self.open_song(&uri).await else {
            return Ok(None);
        };
        let settings = self.settings().completion;
        let pos = core_pos(position);

        let list = match completion_plan(&text, pos, &settings) {
            CompletionPlan::Done(list) => list,
            CompletionPlan::NeedsData(request) => {
                let payload = match request {
                    DataRequest::PcmPaths => {
                        DataPayload::PcmPaths(self.pcm_paths(uri.as_str()).await)
                    }
                    DataRequest::PcmFiles => {
                        DataPayload::PcmFiles(self.pcm_paths(uri.as_str()).await)
                    }
                    DataRequest::FmPatches { .. } => {
                        DataPayload::FmPatches(self.fm_patches(uri.as_str()).await)
                    }
                    DataRequest::CursorTick => {
                        DataPayload::CursorTick(self.cursor_tick(&uri, &text, position).await)
                    }
                };
                completion_resolve(&text, pos, &settings, payload)
            }
        };
        let supports_as_is = self.session().supports_completion_as_is;
        Ok(Some(CompletionResponse::List(CompletionList {
            is_incomplete: list.is_incomplete,
            items: list
                .items
                .into_iter()
                .map(|item| lsp_completion_item(item, supports_as_is))
                .collect(),
        })))
    }

    async fn code_lens(&self, params: CodeLensParams) -> Result<Option<Vec<CodeLens>>> {
        let uri = params.text_document.uri;
        let Some(text) = self.open_song(&uri).await else {
            return Ok(None);
        };
        let lenses = code_lens(&text, self.session().init.client.code_lens);
        Ok(Some(
            lenses
                .into_iter()
                .map(|lens| lsp_code_lens(&uri, lens))
                .collect(),
        ))
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        if !is_mml_uri(params.text_document.uri.as_str()) {
            return Ok(None);
        }
        let actions = self.code_actions(params).await;
        Ok(Some(actions.into_iter().map(Into::into).collect()))
    }

    async fn code_action_resolve(&self, action: CodeAction) -> Result<CodeAction> {
        Ok(self.resolve_code_action(action).await)
    }

    async fn execute_command(&self, params: ExecuteCommandParams) -> Result<Option<Value>> {
        Ok(self.execute(params.command, params.arguments).await)
    }

    async fn shutdown(&self) -> Result<()> {
        self.stop_playback().await;
        Ok(())
    }
}

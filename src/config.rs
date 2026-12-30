//! `initializationOptions` and workspace configuration.
//!
//! Option keys are snake_case; camelCase spellings are accepted too.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use ctrmml_lang_core::completion::CompletionSettings;
use ctrmml_lang_core::{CodeLensConfig, IconStyle};

use crate::commands::{CMD_LOAD_PATCH, CMD_PREVIEW_PATCH, CMD_SAVE_PATCH};

/// Settings a client may change while the server runs.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Settings {
    pub(crate) command_path: Option<String>,
    pub(crate) completion: CompletionSettings,
}

/// What the client handles itself, fixed at initialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClientOptions {
    pub(crate) code_lens: CodeLensConfig,
    /// Offer play, stop, export, quickrom and mdslink as code actions.
    pub(crate) command_code_actions: bool,
    /// Commands the client registers itself; the server does not
    /// advertise them.
    pub(crate) client_commands: Vec<String>,
    /// Send `ctrmml/playback` notifications.
    pub(crate) playback_notifications: bool,
}

/// Whether the client name is VS Code's; only consulted for option keys
/// the client does not send.
fn is_vscode(client_name: Option<&str>) -> bool {
    client_name.is_some_and(|name| {
        let name = name.to_lowercase();
        name.contains("visual studio code") || name.contains("vscode")
    })
}

impl ClientOptions {
    /// The options a client gets for keys it does not send: VS Code's
    /// extension handles the lens commands itself, every other client gets
    /// plain lenses.
    fn guessed(vscode: bool) -> Self {
        if vscode {
            Self {
                code_lens: CodeLensConfig::default(),
                command_code_actions: true,
                client_commands: [CMD_PREVIEW_PATCH, CMD_LOAD_PATCH, CMD_SAVE_PATCH]
                    .map(str::to_string)
                    .to_vec(),
                playback_notifications: false,
            }
        } else {
            Self {
                code_lens: CodeLensConfig {
                    icon_style: IconStyle::None,
                    include_file_actions: false,
                    edit: false,
                },
                command_code_actions: true,
                client_commands: Vec::new(),
                playback_notifications: false,
            }
        }
    }
}

/// What `initialize` settles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Initialization {
    pub(crate) client: ClientOptions,
    /// Configuration applies on top of these.
    pub(crate) settings: Settings,
    /// The FM picker style when configuration leaves it to the server.
    pub(crate) fm_picker_hierarchy_default: bool,
}

impl Default for Initialization {
    fn default() -> Self {
        initialization(None, None)
    }
}

/// Read `initializationOptions`. Keys the client leaves out fall back to
/// what its name suggests.
pub(crate) fn initialization(options: Option<&Value>, client_name: Option<&str>) -> Initialization {
    let vscode = is_vscode(client_name);
    let mut client = ClientOptions::guessed(vscode);
    let mut settings = Settings::default();
    settings.completion.fm_picker_hierarchy = vscode;
    if let Some(options) = options.and_then(Value::as_object) {
        let lens = &mut client.code_lens;
        set(&mut lens.icon_style, options, "code_lens_icons");
        set(
            &mut lens.include_file_actions,
            options,
            "code_lens_file_actions",
        );
        set(&mut lens.edit, options, "code_lens_edit");
        set(
            &mut client.command_code_actions,
            options,
            "command_code_actions",
        );
        set(&mut client.client_commands, options, "client_commands");
        set(
            &mut client.playback_notifications,
            options,
            "playback_notifications",
        );
        apply_flat(&mut settings, options);
    }
    Initialization {
        client,
        fm_picker_hierarchy_default: settings.completion.fm_picker_hierarchy,
        settings,
    }
}

impl Initialization {
    /// The settings updated by a `ctrmml` configuration object: VS Code's
    /// nested `completion.*` keys, then the flat option keys, then VS
    /// Code's `languageServer.initializationOptions` object. A `ctrmml`
    /// wrapper around the object is accepted.
    pub(crate) fn configured(&self, value: &Value) -> Settings {
        let mut settings = self.settings.clone();
        let Some(object) = value
            .get("ctrmml")
            .filter(|inner| inner.is_object())
            .unwrap_or(value)
            .as_object()
        else {
            return settings;
        };
        if let Some(nested) = object.get("completion").and_then(Value::as_object) {
            let completion = &mut settings.completion;
            if let Some(arpeggio) = nested.get("arpeggio").and_then(Value::as_object) {
                set(&mut completion.arpeggio_enabled, arpeggio, "enabled");
                set(&mut completion.arpeggio_pattern, arpeggio, "pattern");
            }
            set(&mut completion.chord_stack_mode, nested, "chordStackMode");
            if let Some(mode) = nested.get("fmPickerHierarchy").and_then(Value::as_str) {
                completion.fm_picker_hierarchy = match mode {
                    "on" => true,
                    "off" => false,
                    _ => self.fm_picker_hierarchy_default,
                };
            }
        }
        apply_flat(&mut settings, object);
        if let Some(raw) = object
            .get("languageServer")
            .and_then(|server| server.get("initializationOptions"))
            .and_then(Value::as_object)
        {
            apply_flat(&mut settings, raw);
        }
        settings
    }
}

/// The flat keys: `command_path` and the completion settings.
fn apply_flat(settings: &mut Settings, options: &Map<String, Value>) {
    let mut path = settings.command_path.take().unwrap_or_default();
    set(&mut path, options, "command_path");
    settings.command_path = Some(path).filter(|path| !path.trim().is_empty());

    let completion = &mut settings.completion;
    set(
        &mut completion.arpeggio_enabled,
        options,
        "arpeggio_enabled",
    );
    set(
        &mut completion.arpeggio_pattern,
        options,
        "arpeggio_pattern",
    );
    set(
        &mut completion.chord_stack_mode,
        options,
        "chord_stack_mode",
    );
    set(
        &mut completion.fm_picker_hierarchy,
        options,
        "fm_picker_hierarchy",
    );
}

/// Overwrite `target` with the value under `key` or its camelCase
/// spelling. An absent or invalid value leaves it.
fn set<T: DeserializeOwned>(target: &mut T, options: &Map<String, Value>, key: &str) {
    let Some(value) = options.get(key).or_else(|| options.get(&camel_case(key))) else {
        return;
    };
    match T::deserialize(value) {
        Ok(value) => *target = value,
        Err(error) => eprintln!("invalid setting `{key}`: {error}; ignored"),
    }
}

fn camel_case(key: &str) -> String {
    let mut words = key.split('_');
    let first = words.next().unwrap_or_default().to_string();
    words.fold(first, |name, word| {
        name + &word[..1].to_ascii_uppercase() + &word[1..]
    })
}

#[cfg(test)]
mod tests {
    use ctrmml_lang_core::completion::{ArpeggioPattern, ChordStackMode};
    use serde_json::json;

    use super::*;

    #[test]
    fn explicit_options_override_the_name_guess() {
        let init = initialization(
            Some(&json!({
                "code_lens_icons": "codicon",
                "codeLensFileActions": true,
                "codeLensEdit": true,
                "command_code_actions": false,
                "client_commands": ["mml.previewPatch"],
                "playbackNotifications": true,
                "fmPickerHierarchy": true,
            })),
            Some("Zed"),
        );
        assert_eq!(
            init.client.code_lens,
            CodeLensConfig {
                edit: true,
                ..CodeLensConfig::default()
            }
        );
        assert!(!init.client.command_code_actions);
        assert_eq!(init.client.client_commands, ["mml.previewPatch"]);
        assert!(init.client.playback_notifications);
        assert!(init.fm_picker_hierarchy_default);
        assert!(init.settings.completion.fm_picker_hierarchy);
    }

    #[test]
    fn without_options_the_client_name_decides() {
        let vscode = initialization(None, Some("Visual Studio Code"));
        assert_eq!(vscode.client.code_lens, CodeLensConfig::default());
        assert!(vscode.client.command_code_actions);
        assert!(vscode
            .client
            .client_commands
            .iter()
            .any(|command| command == CMD_PREVIEW_PATCH));
        assert!(!vscode.client.playback_notifications);
        assert!(vscode.settings.completion.fm_picker_hierarchy);

        for name in [Some("Zed"), Some("Helix"), None] {
            let other = initialization(Some(&json!({})), name);
            assert_eq!(other.client.code_lens.icon_style, IconStyle::None);
            assert!(!other.client.code_lens.include_file_actions);
            assert!(other.client.command_code_actions);
            assert!(other.client.client_commands.is_empty());
            assert!(!other.client.playback_notifications);
            assert!(!other.settings.completion.fm_picker_hierarchy);
        }
    }

    #[test]
    fn initialization_reads_completion_settings_and_command_path() {
        let init = initialization(
            Some(&json!({
                "arpeggio_enabled": true,
                "arpeggioPattern": "UpDown",
                "chordStackMode": "stack-up",
                "commandPath": "/tmp/ctrmml-cmd",
            })),
            None,
        );
        let completion = &init.settings.completion;
        assert!(completion.arpeggio_enabled);
        assert_eq!(completion.arpeggio_pattern, ArpeggioPattern::UpDown);
        assert_eq!(completion.chord_stack_mode, ChordStackMode::StackUp);
        assert_eq!(
            init.settings.command_path.as_deref(),
            Some("/tmp/ctrmml-cmd")
        );
    }

    #[test]
    fn an_invalid_value_keeps_its_siblings() {
        let init = initialization(
            Some(&json!({"arpeggio_enabled": true, "arpeggio_pattern": "BOGUS"})),
            None,
        );
        assert!(init.settings.completion.arpeggio_enabled);
        assert_eq!(
            init.settings.completion.arpeggio_pattern,
            ArpeggioPattern::Up
        );
    }

    #[test]
    fn vscode_configuration_is_read_with_raw_options_last() {
        let mut init = initialization(None, Some("Visual Studio Code"));
        let value = json!({
            "languageServer": {
                "path": "",
                "initializationOptions": {"chordStackMode": "plain"}
            },
            "completion": {
                "arpeggio": {"enabled": true, "pattern": "down"},
                "chordStackMode": "stack_up",
                "fmPickerHierarchy": "off"
            }
        });
        let settings = init.configured(&value);
        assert!(settings.completion.arpeggio_enabled);
        assert_eq!(settings.completion.arpeggio_pattern, ArpeggioPattern::Down);
        assert_eq!(settings.completion.chord_stack_mode, ChordStackMode::Plain);
        assert!(!settings.completion.fm_picker_hierarchy);

        let auto = json!({"ctrmml": {"completion": {"fmPickerHierarchy": "auto"}}});
        init.settings = settings;
        assert!(init.configured(&auto).completion.fm_picker_hierarchy);
    }

    #[test]
    fn flat_configuration_overrides_initial_settings_key_by_key() {
        let init = initialization(
            Some(&json!({"arpeggio_enabled": true, "command_path": "/a"})),
            Some("Zed"),
        );
        let settings =
            init.configured(&json!({"arpeggio_pattern": "alberti", "command_path": "/b"}));
        assert!(settings.completion.arpeggio_enabled);
        assert_eq!(
            settings.completion.arpeggio_pattern,
            ArpeggioPattern::Alberti
        );
        assert_eq!(settings.command_path.as_deref(), Some("/b"));

        // Removing a key from the configuration restores the initial value.
        assert_eq!(init.configured(&json!({})), init.settings);
        assert_eq!(init.configured(&Value::Null), init.settings);
    }
}

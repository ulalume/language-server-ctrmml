//! Drives the server binary over stdio with a scripted `ctrmml-cmd`.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tempfile::TempDir;

const TIMEOUT: Duration = Duration::from_secs(20);

/// Reports one check error, marks one note while playing, fails to play
/// `broken.mml` and logs what it is sent. `ends.mml` ends by itself. The
/// track is as long as the text; `slow` in the text keeps `tracks` running
/// and `bad` makes it fail.
const FAKE_CTRMML_CMD: &str = r#"#!/bin/sh
log="$(dirname "$0")/log"
echo "$*" >> "$log"
case "$1" in
  check) cat > /dev/null
    echo '{"errors":[{"message":"bad note","line":1,"col":3,"length":1,"code":"x"}],"warnings":[]}' ;;
  find-cursor-tick) cat > /dev/null
    echo '{"cursor_tick":72,"ppqn":24}' ;;
  tracks) text="$(cat)"
    case "$text" in
      *slow*) echo "tracks runs" >> "$log"; exec sleep 60 ;;
      *bad*) echo '{"error":"bad note"}'; exit 1 ;;
    esac
    echo '{"ppqn":24,"tracks":[{"id":0,"length":'${#text}',"events":[]}]}' ;;
  export|quickrom) text="$(cat)"
    if [ "$3" = --text ]; then text="$(cat "$5")"; fi
    case "$text$*" in *bad*) echo "bad note" >&2; exit 1 ;; esac
    case "$*" in *--info*) echo "[1/1]"; echo '{"size":'${#text}'}'; exit ;; esac
    if [ "$2" = --out ]; then out="$3"; else for out; do :; done; fi
    echo data > "$out" ;;
  play)
    case "$*" in *broken*) exec <&-; echo "audio output failed" >&2; exit 1 ;; esac
    echo '{"type":"highlight","ticks":0,"positions":[{"line":0,"col":2}]}'
    case "$*" in *ends*)
      echo '{"type":"highlight","ticks":3,"positions":[{"line":0,"col":2}]}'; exit ;;
    esac
    while read -r line; do echo "stdin $line" >> "$log"; done ;;
esac
"#;

struct Server {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    seen: Vec<Value>,
    next_id: u64,
    dir: TempDir,
}

impl Server {
    fn start(client: &str, capabilities: Value) -> (Self, Value) {
        Self::start_with(client, capabilities, json!({}))
    }

    fn start_with(client: &str, capabilities: Value, mut options: Value) -> (Self, Value) {
        let dir = tempfile::tempdir().expect("temp dir");
        let command = dir.path().join("ctrmml-cmd");
        std::fs::write(&command, FAKE_CTRMML_CMD).expect("write script");
        std::fs::set_permissions(&command, PermissionsExt::from_mode(0o755)).expect("chmod");
        options["command_path"] = json!(command);
        let mut child = Command::new(env!("CARGO_BIN_EXE_ctrmml-lsp"))
            .env("HOME", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start server");
        let stdin = child.stdin.take().expect("stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let (sender, messages) = channel();
        std::thread::spawn(move || {
            while let Some(message) = read_message(&mut stdout) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        let mut server = Self {
            child,
            stdin,
            messages,
            seen: Vec::new(),
            next_id: 0,
            dir,
        };
        let result = server.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": server.uri(""),
                "clientInfo": { "name": client },
                "capabilities": capabilities,
                "initializationOptions": options,
            }),
        );
        server.notify("initialized", json!({}));
        (server, result)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn uri(&self, name: &str) -> String {
        format!("file://{}", self.path(name).display())
    }

    fn send(&mut self, message: Value) {
        let body = message.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).expect("send");
        self.stdin.flush().expect("flush");
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.start_request(method, params);
        self.response(id)
    }

    /// Sends a request without waiting for its response.
    fn start_request(&mut self, method: &str, params: Value) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    fn response(&mut self, id: u64) -> Value {
        let response = self.wait(|message| message["id"] == id && message.get("method").is_none());
        assert!(response.get("error").is_none(), "{response}");
        response["result"].clone()
    }

    /// The first message not yet returned that matches, waiting for it.
    fn wait(&mut self, matches: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + TIMEOUT;
        loop {
            if let Some(index) = self.seen.iter().position(&matches) {
                return self.seen.remove(index);
            }
            let left = end.saturating_duration_since(Instant::now());
            match self.messages.recv_timeout(left) {
                Ok(message) => self.seen.push(message),
                Err(error) => panic!("{error}; seen: {:?}", self.seen),
            }
        }
    }

    /// Waits until the published diagnostics have exactly these sources.
    fn wait_sources(&mut self, sources: &[&str]) -> Value {
        self.wait(|message| {
            message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["diagnostics"]
                    .as_array()
                    .is_some_and(|all| all.iter().map(|d| &d["source"]).eq(sources))
        })
    }

    fn wait_log(&self, line: &str) {
        let end = Instant::now() + TIMEOUT;
        loop {
            let log = std::fs::read_to_string(self.path("log")).unwrap_or_default();
            if log.lines().any(|logged| logged == line) {
                return;
            }
            assert!(Instant::now() < end, "no `{line}` in:\n{log}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn open(&mut self, name: &str, text: &str) -> Value {
        let uri = self.uri(name);
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": {
                "uri": uri, "languageId": "ctrmml", "version": 1, "text": text,
            }}),
        );
        json!({ "uri": uri })
    }

    fn change(&mut self, document: &Value, text: &str) {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": document["uri"], "version": 2 },
                "contentChanges": [{ "text": text }],
            }),
        );
    }

    fn command(&mut self, command: &str, arguments: Value) -> Value {
        self.request(
            "workspace/executeCommand",
            json!({ "command": command, "arguments": arguments }),
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match line.trim_end().split_once(": ") {
            Some(("Content-Length", value)) => length = value.parse().ok()?,
            Some(_) => {}
            None => break,
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

#[test]
fn a_session_answers_requests_and_shuts_down() {
    let (mut server, init) = Server::start("Visual Studio Code", json!({}));
    let capabilities = &init["capabilities"];
    assert_eq!(capabilities["textDocumentSync"]["change"], 1);
    let commands = capabilities["executeCommandProvider"]["commands"]
        .as_array()
        .expect("commands");
    assert!(commands.contains(&json!("ctrmml.play")));
    assert!(!commands.contains(&json!("mml.previewPatch")));

    let document = server.open("song.mml", "A o4 cdef\n@1 fm\n");
    let published = server.wait_sources(&["ctrmml-check"]);
    assert_eq!(published["params"]["uri"], document["uri"]);
    assert_eq!(
        published["params"]["diagnostics"][0]["range"]["start"],
        json!({ "line": 0, "character": 2 })
    );

    let at = |line, character| json!({ "textDocument": document, "position": { "line": line, "character": character } });
    let hover = server.request("textDocument/hover", at(0, 2));
    assert_eq!(hover["contents"]["kind"], "markdown");
    let symbols = server.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": document }),
    );
    assert_eq!(symbols.as_array().map(Vec::len), Some(2));

    server.notify("textDocument/didClose", json!({ "textDocument": document }));
    server.wait_sources(&[]);

    server.request("shutdown", Value::Null);
}

#[test]
fn playback_marks_the_document_until_stopped() {
    let (mut server, _) = Server::start("Zed", json!({}));
    let document = server.open("song.mml", "A c\n");
    server.wait_sources(&["ctrmml-check"]);

    server.command("ctrmml.playFromCursor", json!([document["uri"], 0, 2]));
    server.wait_sources(&["ctrmml-check", "ctrmml-playback"]);
    let path = server.path("song.mml");
    server.wait_log(&format!(
        "play --stdin --path {} --follow --hot-reload --start 1:3",
        path.display()
    ));
    server.wait_log("stdin UPDATE 4");

    server.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": document["uri"], "version": 2 },
            "contentChanges": [{ "text": "A cd\n" }],
        }),
    );
    server.wait_log("stdin UPDATE 5");

    server.command("ctrmml.stop", json!([]));
    server.wait_sources(&["ctrmml-check"]);
    let ticks = |message: &Value| message["method"] == "ctrmml/playback";
    assert!(!server.seen.iter().any(ticks), "{:?}", server.seen);
}

#[test]
fn playback_notifications_follow_songs_to_their_end() {
    let options = json!({ "playbackNotifications": true });
    let (mut server, _) = Server::start_with("Zed", json!({}), options);
    let [song, other, ends, broken] = ["song", "other", "ends", "broken"].map(|name| {
        let document = server.open(&format!("{name}.mml"), "@1 fm\nA c\n");
        document["uri"].clone()
    });
    let expect = |server: &mut Server, uri: &Value, ticks: Value| {
        let message = server.wait(|message| message["method"] == "ctrmml/playback");
        assert_eq!(message["params"], json!({ "uri": uri, "ticks": ticks }));
    };
    // A notification too many would be taken for the next expected one.
    server.command("ctrmml.play", json!([ends]));
    expect(&mut server, &ends, json!(0));
    expect(&mut server, &ends, json!(3));
    expect(&mut server, &ends, Value::Null);
    server.command("ctrmml.play", json!([song]));
    expect(&mut server, &song, json!(0));
    server.command("ctrmml.play", json!([other]));
    expect(&mut server, &song, Value::Null);
    expect(&mut server, &other, json!(0));
    server.command("mml.previewPatch", json!([song, 0, "fm", "A"]));
    expect(&mut server, &other, Value::Null);
    server.wait_log("stdin @1 fm");
    server.command("ctrmml.play", json!([broken]));
    expect(&mut server, &broken, Value::Null);
    server.command("ctrmml.play", json!([song]));
    expect(&mut server, &song, json!(0));
    server.command("ctrmml.stop", json!([]));
    expect(&mut server, &song, Value::Null);
    server.command("ctrmml.stop", json!([]));
    server.command("ctrmml.playFromCursor", json!([other, 1, 2]));
    expect(&mut server, &other, json!(0));
    server.request("shutdown", Value::Null);
    expect(&mut server, &other, Value::Null);
}

#[test]
fn mutes_reach_the_playing_song_and_later_ones() {
    let (mut server, _) = Server::start("Zed", json!({}));
    let document = server.open("song.mml", "@1 fm\nA c\n");
    let of_song = json!([document["uri"]]);
    let mute = |server: &mut Server, masks: Value| {
        assert_eq!(server.command("ctrmml.setMutes", masks), Value::Null);
    };
    // Each wait ends at the line before the first frame of the next step.
    mute(&mut server, json!([[0, 0], [2, 0]]));
    server.command("ctrmml.play", of_song.clone());
    server.wait_log("stdin UPDATE 10");
    mute(&mut server, json!([[2, 5]]));
    server.wait_log("stdin MUTE 2 5");
    for ignored in [json!([[2, 5]]), json!([[2, -1]]), json!([2, 1])] {
        mute(&mut server, ignored);
    }
    server.change(&document, "@1 fm\nA cd\n");
    server.wait_log("stdin UPDATE 11");

    server.command("mml.previewPatch", json!([document["uri"], 0, "fm", "A"]));
    server.wait_log("stdin @1 fm");
    mute(&mut server, json!([[0, 8]]));
    server.change(&document, "@1 fm\nA cde\n");
    server.command("ctrmml.play", of_song.clone());
    server.wait_log("stdin UPDATE 12");
    mute(&mut server, json!([[0, 0], [2, 0]]));
    server.wait_log("stdin MUTE 2 0");
    server.change(&document, "@1 fm\nA cdef\n");
    server.command("ctrmml.play", of_song);
    server.wait_log("stdin UPDATE 13");

    let log = std::fs::read_to_string(server.path("log")).expect("log");
    let frames: Vec<_> = log
        .lines()
        .filter_map(|line| line.strip_prefix("stdin "))
        .filter(|line| line.starts_with("UPDATE") || line.starts_with("MUTE"))
        .collect();
    assert_eq!(
        frames,
        [
            "UPDATE 10",
            "MUTE 2 5",
            "UPDATE 11",
            "MUTE 0 8",
            "MUTE 2 5",
            "UPDATE 12",
            "MUTE 0 0",
            "MUTE 2 0",
            "UPDATE 13",
        ]
    );
}

#[test]
fn a_failed_playback_reports_what_the_command_printed() {
    let (mut server, _) = Server::start("Zed", json!({}));
    // More than a pipe holds, so writing the song fails.
    let text = format!("@1 fm\n{}", "; comment\n".repeat(20_000));
    let document = server.open("broken.mml", &text);
    server.wait_sources(&["ctrmml-check"]);

    server.command("ctrmml.play", json!([document["uri"]]));
    let published = server.wait_sources(&["ctrmml-check", "ctrmml-playback"]);
    assert_eq!(
        published["params"]["diagnostics"][1]["message"],
        "audio output failed"
    );

    server.command("mml.previewPatch", json!([document["uri"], 0, "fm", "A"]));
    let shown = server.wait(|message| message["method"] == "window/showMessage");
    assert_eq!(shown["params"]["message"], "audio output failed");
}

#[test]
fn commands_report_to_the_user() {
    let (mut server, _) = Server::start("Zed", json!({}));
    let document = server.open("song.mml", "A c\n");

    server.command("ctrmml.exportVgm", json!([document["uri"]]));
    let message = server.wait(|message| message["method"] == "window/showMessage");
    assert_eq!(
        message["params"],
        json!({ "type": 3, "message": "exported song.vgm" })
    );
    assert!(server.path("song.vgm").is_file());

    server.command("mml.savePatch", json!([document["uri"], 0, "fm", "/x.dmp"]));
    let message = server.wait(|message| message["method"] == "window/showMessage");
    assert_eq!(message["params"]["type"], 1);

    let formats = server.command("ctrmml.patchFormats", json!([]));
    assert!(formats.as_array().is_some_and(|all| !all.is_empty()));

    let formats = server.command("ctrmml.patchFormats", json!([]));
    let format = &formats[0];
    for field in ["format", "name", "extension"] {
        assert!(format[field].is_string(), "{field} in {format}");
    }
    for field in ["can_read", "can_write", "is_text"] {
        assert!(format[field].is_boolean(), "{field} in {format}");
    }
}

#[test]
fn tracks_and_cursor_ticks_are_of_the_open_text() {
    let (mut server, _) = Server::start("Zed", json!({}));
    let document = server.open("song.mml", "A c\n");
    let tracks =
        |length| json!({ "ppqn": 24, "tracks": [{ "id": 0, "length": length, "events": [] }] });
    let of_song = json!([document["uri"]]);
    assert_eq!(server.command("ctrmml.tracks", of_song.clone()), tracks(3));
    server.change(&document, "A 'あ' cd\n");
    assert_ne!(server.command("ctrmml.tracks", of_song.clone()), tracks(3));
    let path = server.path("song.mml");
    let path = path.display();
    server.wait_log(&format!("tracks --stdin --path {path}"));

    // `あ` is one UTF-16 unit and three bytes.
    let tick = server.command("ctrmml.cursorTick", json!([document["uri"], 0, 6]));
    assert_eq!(tick, json!({ "tick": 72, "ppqn": 24 }));
    server.wait_log(&format!(
        "find-cursor-tick --stdin --path {path} --line 0 --col 8"
    ));

    server.change(&document, "A bad\n");
    assert_eq!(server.command("ctrmml.tracks", of_song), Value::Null);
    for (command, arguments) in [
        ("ctrmml.tracks", json!(["not a uri"])),
        ("ctrmml.tracks", json!([server.uri("missing.mml")])),
        ("ctrmml.cursorTick", json!([document["uri"]])),
        ("ctrmml.fmPatches", json!(["not a uri"])),
    ] {
        assert_eq!(server.command(command, arguments), Value::Null, "{command}");
    }
    server.request("shutdown", Value::Null);
    let shown = |message: &Value| message["method"] == "window/showMessage";
    assert!(!server.seen.iter().any(shown), "{:?}", server.seen);
}

#[test]
fn newer_tracks_requests_end_the_older_ones() {
    let (mut server, _) = Server::start("Zed", json!({}));
    let document = server.open("song.mml", "A slow\n");
    let params = json!({ "command": "ctrmml.tracks", "arguments": [document["uri"]] });
    let mut older = Vec::new();
    for _ in 0..6 {
        older.push(server.start_request("workspace/executeCommand", params.clone()));
    }
    server.wait_log("tracks runs");

    let other = server.open("other.mml", "A c\n");
    let tracks = server.command("ctrmml.tracks", json!([other["uri"]]));
    assert_eq!(tracks["tracks"][0]["length"], 3);
    server.change(&document, "A cd\n");
    let tracks = server.command("ctrmml.tracks", json!([document["uri"]]));
    assert_eq!(tracks["tracks"][0]["length"], 4);
    for id in older {
        assert_eq!(server.response(id), Value::Null);
    }
}

#[test]
fn fm_patches_are_those_of_the_completion() {
    let (mut server, _) = Server::start("Zed", json!({}));
    let rows = " 0 5\n 25 8 6 3 5 32 0 7 1 0\n 30 16 8 4 3 28 0 5 2 0\n";
    let rows = format!("{rows} 29 6 7 4 4 34 0 3 5 0\n 30 8 5 3 7 7 0 1 0 0\n");
    let document = server.open("songs/song.mml", &format!("@1 fm\n{rows}"));
    std::fs::create_dir(server.path("bank")).expect("create folder");
    for file in ["piano.dmp", "bank/organ.tfi", "bank/bell.dmp"] {
        let path = server.path(file);
        server.command("mml.savePatch", json!([document["uri"], 0, "fm", path]));
        let message = server.wait(|message| message["method"] == "window/showMessage");
        assert_eq!(message["params"]["type"], 3, "{message}");
    }

    let patches = server.command("ctrmml.fmPatches", json!([document["uri"]]));
    let patches = patches.as_array().expect("patches");
    let piano = patches.iter().find(|patch| patch["name"] == "piano");
    let piano = piano.expect("piano").as_object().expect("object");
    assert_eq!(piano.keys().collect::<Vec<_>>(), ["mml", "name", "path"]);
    assert_eq!(piano["path"], "../piano.dmp");
    let mml = piano["mml"].as_str().expect("mml");
    assert!(mml.starts_with("@1 fm") && mml.contains("OP4"), "{mml}");

    let list = server.request(
        "textDocument/completion",
        json!({ "textDocument": document, "position": { "line": 0, "character": 5 } }),
    );
    let mut items = list["items"].as_array().expect("items").clone();
    items.retain(|item| item["label"] != "Default FM template");
    items.sort_by_key(|item| item["sortText"].to_string());
    let labels: Vec<_> = items
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    let text = |patch: &Value, key| patch[key].as_str().expect("text").to_string();
    let expected = patches
        .iter()
        .map(|patch| format!("{} — {}", text(patch, "path"), text(patch, "name")));
    assert_eq!(labels, expected.collect::<Vec<_>>());
    assert_eq!(labels.len(), 3);
}

#[test]
fn open_menus_leave_the_server_answering() {
    let (mut server, _) = Server::start("Zed", json!({}));
    std::fs::write(server.path("song.mml"), "A c\n").expect("write song");
    let document = server.open("song.mml", "A c\n");
    for _ in 0..6 {
        server.command("ctrmml.mdslinkMenu", json!([document["uri"]]));
    }
    let position = json!({ "line": 0, "character": 2 });
    server.request(
        "textDocument/hover",
        json!({ "textDocument": document, "position": position }),
    );

    let menu = server.wait(|message| message["method"] == "window/showMessageRequest");
    let choice = &menu["params"]["actions"][0];
    server.send(json!({ "jsonrpc": "2.0", "id": menu["id"], "result": choice }));
    let message = server.wait(|message| message["method"] == "window/showMessage");
    assert_eq!(message["params"]["type"], 3, "{message}");
}

#[test]
fn linking_asks_to_save_edited_songs() {
    let (mut server, _) = Server::start("Zed", json!({}));
    std::fs::write(server.path("song.mml"), "A c\n").expect("write song");
    let document = server.open("song.mml", "A c\n");
    server.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": document["uri"], "version": 2 },
            "contentChanges": [{ "text": "A cd\n" }],
        }),
    );
    for command in ["ctrmml.mdslinkDirectory", "ctrmml.quickromFile"] {
        server.command(command, json!([document["uri"]]));
        let message = server.wait(|message| message["method"] == "window/showMessage");
        let text = message["params"]["message"].as_str().expect("message");
        assert!(text.ends_with("save first: song.mml"), "{text}");
    }

    std::fs::write(server.path("song.mml"), "A cd\n").expect("save song");
    server.notify("textDocument/didSave", json!({ "textDocument": document }));
    server.command("ctrmml.quickromFile", json!([document["uri"]]));
    let message = server.wait(|message| message["method"] == "window/showMessage");
    assert_eq!(message["params"]["type"], 3, "{message}");
}

#[test]
fn chosen_songs_are_measured_and_exported() {
    let (mut server, _) = Server::start("Zed", json!({}));
    let open = server.open("open.mml", "A cde\n")["uri"].clone();
    std::fs::write(server.path("closed.mml"), "A c\n").expect("write song");
    std::fs::write(server.path("bad.mml"), "A c\n").expect("write song");
    let [closed, bad] = ["closed.mml", "bad.mml"].map(|name| server.uri(name));
    let [rom, wav] = ["game.bin", "take%201.wav"].map(|name| server.uri(name));
    let mut run = |command: &str, args: Value| server.command(command, args);

    let info = run("ctrmml.exportInfo", json!(["vgm", [open]]));
    assert_eq!(info, json!({ "info": { "size": 5 } }));
    let info = run("ctrmml.exportInfo", json!(["vgm", [closed]]));
    assert_eq!(info, json!({ "info": { "size": 3 } }));
    let info = run("ctrmml.exportInfo", json!(["quickrom", [closed]]));
    assert_eq!(info, json!({ "info": { "size": 0 } }));
    let bad = run("ctrmml.exportInfo", json!(["vgm", [bad]]));
    assert_eq!(bad, json!({ "error": "bad note" }));
    let gone = run("ctrmml.exportInfo", json!(["vgm", ["file:///gone.mml"]]));
    assert_eq!(gone, json!({ "error": "failed to read mml text" }));

    let written = run("ctrmml.exportSongs", json!(["wav", [closed], wav]));
    let linked = run("ctrmml.exportSongs", json!(["quickrom", [closed], rom]));
    let nowhere = run("ctrmml.exportSongs", json!(["quickrom", [closed]]));
    assert_eq!(nowhere, json!({ "error": "no output to write to" }));
    let several = run("ctrmml.exportSongs", json!(["wav", [open, closed], wav]));
    assert_eq!(several, json!({ "error": "more than one song for a file" }));
    let paths = ["take 1.wav", "game.bin"].map(|name| server.path(name));
    assert_eq!(written, json!({ "outputs": paths[..1] }));
    assert_eq!(linked, json!({ "outputs": paths[1..] }));
    for path in paths {
        assert_eq!(std::fs::read(path).expect("exported file"), b"data\n");
    }
}

#[test]
fn linked_songs_are_measured_with_their_unsaved_text() {
    let (mut server, _) = Server::start("Zed", json!({}));
    std::fs::write(server.path("song.mml"), "A c\n").expect("write song");
    let document = server.open("song.mml", "A c\n");
    let args = json!(["quickrom", [document["uri"]]]);
    let info = server.command("ctrmml.exportInfo", args.clone());
    assert_eq!(info, json!({ "info": { "size": 0 } }));
    server.change(&document, "A cde\n");
    let info = server.command("ctrmml.exportInfo", args);
    assert_eq!(info, json!({ "info": { "size": 5 } }));
}

#[test]
fn a_fill_measure_action_gets_its_edit_on_resolve() {
    let resolve = json!({ "textDocument": { "codeAction": {
        "dataSupport": true, "resolveSupport": { "properties": ["edit"] },
    }}});
    let (mut server, _) = Server::start("Zed", resolve);
    let document = server.open("song.mml", "A o4 cde\n");
    let cursor = json!({ "line": 0, "character": 8 });
    let actions = server.request(
        "textDocument/codeAction",
        json!({
            "textDocument": document,
            "range": { "start": cursor, "end": cursor },
            "context": { "diagnostics": [] },
        }),
    );
    let fill = actions
        .as_array()
        .and_then(|all| all.iter().find(|action| action.get("data").is_some()))
        .expect("fill-measure action")
        .clone();
    assert!(fill.get("edit").is_none());
    let resolved = server.request("codeAction/resolve", fill);
    let uri = document["uri"].as_str().expect("uri");
    assert_eq!(resolved["edit"]["changes"][uri][0]["newText"], "r4 |");
}

#[test]
fn changed_configuration_is_pulled_and_applied() {
    let capabilities = json!({ "workspace": { "configuration": true } });
    let (mut server, _) = Server::start("Zed", capabilities);
    let document = server.open("song.mml", "A o4 \n");
    server.notify(
        "workspace/didChangeConfiguration",
        json!({ "settings": null }),
    );
    let request = server.wait(|message| message["method"] == "workspace/configuration");
    assert_eq!(request["params"]["items"], json!([{ "section": "ctrmml" }]));
    server.send(json!({
        "jsonrpc": "2.0", "id": request["id"], "result": [{ "arpeggio_enabled": true }],
    }));

    let end = Instant::now() + TIMEOUT;
    loop {
        server.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": document["uri"], "version": 2 },
                "contentChanges": [{ "text": "A o4 c\n" }],
            }),
        );
        let list = server.request(
            "textDocument/completion",
            json!({ "textDocument": document, "position": { "line": 0, "character": 6 } }),
        );
        if list.to_string().contains("rpeggio") {
            break;
        }
        assert!(Instant::now() < end, "no arpeggio completions: {list}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

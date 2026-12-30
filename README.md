# language-server-ctrmml

Language Server for ctrmml.

## Build

```sh
cargo build
```

Building requires a C++20 compiler; the `ym2612_format` sources are compiled by the crate's build script.

## Run (stdio)

```sh
cargo run
```

## Options

`initializationOptions` keys, snake_case or camelCase. Keys a client leaves out are guessed from its name (VS Code or other).

| Key | Value | Meaning |
| --- | --- | --- |
| `code_lens_icons` | `"codicon"` \| `"text"` | Icon syntax in lens titles |
| `code_lens_file_actions` | bool | Load and Save lenses |
| `code_lens_edit` | bool | Edit (`mml.editInstrument`) and Preview lenses instead of all others |
| `command_code_actions` | bool | Play, stop, export, quickrom and mdslink as code actions |
| `client_commands` | string[] | Commands the client registers itself; not advertised |
| `playback_notifications` | bool | `ctrmml/playback` notifications |
| `command_path` | string | The `ctrmml-cmd` to run; an error if it cannot be run |
| `arpeggio_enabled` | bool | Arpeggio completions |
| `arpeggio_pattern` | `"up"` \| `"down"` \| `"updown"` \| `"downup"` \| `"alberti"` | Arpeggio order |
| `chord_stack_mode` | `"stack_up"` \| `"plain"` | Chord voicing |
| `fm_picker_hierarchy` | bool | Pick an instrument file, then a patch |

`command_path` and the completion keys are read again from the `ctrmml` configuration section on `workspace/didChangeConfiguration`: pulled with `workspace/configuration` when the client answers with an object, else taken from the notification's settings.

## ctrmml-cmd

Checks, playback, exports, linking, track data and the tick at the cursor come from [ctrmml-cmd](https://github.com/ulalume/ctrmml-cmd). The server uses the first of:

1. the `command_path` option
2. the `CTRMML_CMD_PATH` environment variable
3. `ctrmml-cmd` on PATH
4. the release named by `CTRMML_CMD_VERSION` in `src/ctrmml_cmd.rs`, downloaded once into `ctrmml-cmd` under the user's cache directory (`~/.cache`, `~/Library/Caches` or `%LOCALAPPDATA%`)

## FM instruments

`@N fm` completes with the patches of the instrument files in the document's directory and the workspace, in every binary format [ym2612_format](https://github.com/ulalume/ym2612_format) reads.

## Commands for views

`workspace/executeCommand` commands that are not advertised. A failure is a `null` result without a message.

| Command | Arguments | Result |
| --- | --- | --- |
| `ctrmml.tracks` | `[uri]` | The JSON of `ctrmml-cmd tracks`; `null` if a newer request for the document comes first |
| `ctrmml.cursorTick` | `[uri, line, character]` | `{"tick", "ppqn"}` at a position |
| `ctrmml.fmPatches` | `[uri]` | `[{"name", "path", "mml"}]`: the patches that `@N fm` completes with; `name` may be `null` |
| `ctrmml.exportInfo` | `[format, [uri, ...]]` | `{"info"}` with the JSON of `ctrmml-cmd --info`, or `{"error": text}` |
| `ctrmml.exportSongs` | `[format, [uri, ...], output uri]` | `{"outputs": [path, ...]}` or `{"error": text}` |
| `ctrmml.setMutes` | `[[chip, mask], ...]` | `null`. Sets the mute masks of chips, as `ctrmml-cmd play` takes them, for the playing song and later ones |

The formats are `vgm`, `wav`, `quickrom` and `mdslink`. `vgm` and `wav` export every song to a file next to it, and `ctrmml.exportInfo` tells of the VGM file of the first song. `quickrom` and `mdslink` link the songs as they are saved: `quickrom` to the output file, `mdslink` to files in the output folder. `ctrmml.exportInfo` takes their unsaved text.

With `playback_notifications` the server sends `ctrmml/playback`: `{"uri", "ticks"}` for each new tick of a played song, not of a patch preview. `ticks` is `null` once the song stops.

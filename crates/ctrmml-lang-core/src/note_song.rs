//! Songs of one note, for hosts that can only play whole songs.

use crate::doc::{Doc, Pos};
use crate::docs::CHANNEL_DESCRIPTIONS;
use crate::lexer::Command;
use crate::text_scan::strip_keyword;
use crate::tracks::Tracks;

/// The tracks below are channels, the others macros.
const CHANNELS: u32 = CHANNEL_DESCRIPTIONS.len() as u32;
/// How many macros that call each other are followed.
const MAX_CALLS: usize = 8;
const NOTE_NAMES: [&str; 12] = [
    "c", "c+", "d", "d+", "e", "f", "f+", "g", "g+", "a", "a+", "b",
];

/// What a position of a track is played with.
pub(crate) struct Voice<'a> {
    channel: u32,
    /// The commands before the position that stay in effect, as written.
    settings: Vec<&'a str>,
}

impl<'a> Voice<'a> {
    /// The voice of `track` before byte column `column` of line `line`. That
    /// of a macro goes on from its first call; `None` without one.
    pub(crate) fn before(doc: &Doc<'a>, track: u32, line: u32, column: usize) -> Option<Self> {
        let mut channel = track;
        let mut parts = vec![(track, line, column)];
        while channel >= CHANNELS {
            if parts.len() > MAX_CALLS {
                return None;
            }
            let call = first_call(doc, channel)?;
            channel = call.0;
            parts.push(call);
        }
        let mut settings = Vec::new();
        for (track, line, column) in parts.into_iter().rev() {
            let mut tracks = Tracks::new();
            for index in 0..=line {
                let text = doc.line(index);
                let end = if index == line { column } else { text.len() };
                tracks.read(&text[..end], |token, tracks| {
                    if tracks.plays(track) && is_setting(&token.command) {
                        settings.push(&text[token.start..token.end]);
                    }
                });
            }
        }
        Some(Self { channel, settings })
    }

    /// A song with the definitions and macros of `doc` that plays `commands`
    /// with this voice.
    pub(crate) fn song(&self, doc: &Doc, commands: &str) -> String {
        let mut song = String::new();
        // It is for the whole song, whatever track has it.
        let mut pcm_mode = None;
        let mut tracks = Tracks::new();
        for index in 0..doc.line_count() {
            let line = doc.line(index);
            tracks.read(line, |token, _| {
                let is_mode = |text| strip_keyword(text, "pcmmode").is_some();
                if matches!(token.command, Command::Platform(text) if is_mode(text)) {
                    pcm_mode.get_or_insert(&line[token.start..token.end]);
                }
            });
            if tracks.selected.iter().all(|&track| track >= CHANNELS) {
                song += line;
                song.push('\n');
            }
        }
        song.push((b'A' + self.channel as u8) as char);
        // The rest lets the note fade out.
        let settings = pcm_mode.iter().chain(&self.settings);
        for part in settings.chain(&[commands, "r1"]) {
            song.push(' ');
            song += part;
        }
        song
    }
}

/// The track, line and byte column of the first call of the macro `track`.
fn first_call(doc: &Doc, track: u32) -> Option<(u32, u32, usize)> {
    let mut tracks = Tracks::new();
    (0..doc.line_count()).find_map(|line| {
        let mut call = None;
        tracks.read(doc.line(line), |token, tracks| {
            if token.command == Command::Number('*', track as i32) && call.is_none() {
                call = tracks.active().map(|caller| (caller, line, token.start));
            }
        });
        call
    })
}

/// Whether a command changes how the notes after it sound, apart from their
/// pitch, length and tempo.
fn is_setting(command: &Command) -> bool {
    match command {
        Command::Number(name, _) => "@DEKMPV_kpv".contains(*name),
        Command::VolumeShift(_) | Command::Platform(_) => true,
        _ => false,
    }
}

/// A song that plays a quarter note of MIDI pitch `midi` with `instrument`
/// on the channel that `track` sounds on at the position. `None` for a macro
/// that is not called.
pub fn note_song(
    text: &str,
    position: Pos,
    track: u32,
    instrument: u32,
    midi: u32,
) -> Option<String> {
    let doc = Doc::new(text);
    let voice = Voice::before(&doc, track, position.line, doc.column(position))?;
    let (octave, name) = (midi / 12 + 1, NOTE_NAMES[midi as usize % 12]);
    let commands = format!("D0 k0 v15 t200 @{instrument} o{octave}{name}");
    Some(voice.song(&doc, &commands))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONG: &str = "\
#platform mdsdrv
@4 psg 12
*30 @3 o4c
*50 l8 v9 ab
*51 [*50]2
A D30 v15 D0 c ; D99
G @5 D30 v12 (2 V+3 _{+c}
 [a / b]2 D0 c D31a D30
; a comment
  k-5 __2 p1 c D30 a+
H D30 *51 a
AB {@6/@7 v9} c {d/e}
J 'mode 1' D30 a 'D99' b ; end
D c
";

    /// The voice of `track` before the first `mark`: its channel and settings.
    fn voice(text: &str, mark: &str, track: u32) -> Option<(u32, String)> {
        let doc = Doc::new(text);
        let mut lines = 0..doc.line_count();
        let (line, column) = lines
            .find_map(|line| Some((line, doc.line(line).find(mark)?)))
            .unwrap();
        let voice = Voice::before(&doc, track, line, column)?;
        Some((voice.channel, voice.settings.join(" ")))
    }

    #[test]
    fn a_voice_has_the_settings_before_the_position() {
        for (mark, track, channel, settings) in [
            ("a / b", 6, 6, "@5 D30 v12 (2 V+3"),
            ("c D31a", 6, 6, "@5 D30 v12 (2 V+3 D0"),
            ("c D30 a+", 6, 6, "@5 D30 v12 (2 V+3 D0 D31 D30 k-5 __2 p1"),
            ("d/e", 0, 0, "D30 v15 D0 @6"),
            ("e}", 1, 1, "@7 v9"),
            ("b ; end", 9, 9, "'mode 1' D30 'D99'"),
            // Macros go on from the first call.
            ("ab", 50, 7, "D30 v9"),
            ("ab", 9, 9, ""),
        ] {
            let expected = (channel, settings.to_string());
            assert_eq!(voice(SONG, mark, track), Some(expected), "{mark}");
        }
    }

    #[test]
    fn a_macro_without_a_channel_has_no_voice() {
        assert_eq!(voice(SONG, "o4c", 30), None);
        for text in [
            "*20 D30 a\n*21 *22\n*22 *21",
            "*20 D30 a\n*21 *22 *20\n*22 *21",
        ] {
            assert_eq!(voice(text, "a", 20), None);
        }
    }

    #[test]
    fn a_song_has_the_definitions_and_macros() {
        let text = "@1 fm\n 1\nA c\n d\n*20 e\r\n\n f\nB 'pcmmode 3' ; x\nJ 'mode 1' v9 c";
        let position = Pos {
            line: 8,
            character: 14,
        };
        assert_eq!(
            note_song(text, position, 9, 1, 61).unwrap(),
            "@1 fm\n 1\n*20 e\n\n f\n\
             J 'pcmmode 3' 'mode 1' v9 D0 k0 v15 t200 @1 o6c+ r1"
        );
        assert_eq!(note_song(text, position, 20, 1, 61), None);
    }
}

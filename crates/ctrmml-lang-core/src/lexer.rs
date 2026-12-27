//! The commands of one line of track MML, split where ctrmml splits them.

use crate::doc::Doc;
use crate::text_scan::indent;
use crate::track_selector::track_at;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token<'a> {
    pub(crate) command: Command<'a>,
    /// Byte columns. The end is past the arguments.
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command<'a> {
    Note {
        /// `a`..=`h`.
        letter: char,
        /// `+`, `-` or `=`.
        accidental: Option<char>,
    },
    /// `{`, `/` and `}` of a block with one branch for each track.
    Open,
    NextBranch,
    Close,
    /// `>` and `<`.
    OctaveShift(i32),
    /// `~`, before a note.
    Grace,
    /// `l`; [`read_length`] reads the argument.
    Length(&'a str),
    /// The text of `_{...}`.
    KeySig(&'a str),
    /// `(`, `)` and `V` with a sign.
    VolumeShift(i32),
    /// The text of `'...'`.
    Platform(&'a str),
    /// Any other command with a number.
    Number(char, i32),
    Other,
}

pub(crate) struct Lexer<'a> {
    line: &'a str,
    at: usize,
    in_block: bool,
}

impl<'a> Lexer<'a> {
    /// The commands of `line` from byte column `start` up to a comment.
    pub(crate) fn new(line: &'a str, start: usize) -> Self {
        Self {
            line,
            at: start,
            in_block: false,
        }
    }

    /// The command `first` whose arguments `after` starts with, and their
    /// length.
    fn command(&mut self, first: char, after: &'a str) -> (Command<'a>, usize) {
        let with_number = |blanks: usize, command: fn(char, i32) -> Command<'a>| match read_number(
            &after[blanks..],
        ) {
            Some((value, length)) => (command(first, value), blanks + length),
            None => (Command::Other, blanks),
        };
        let length = |from: usize| from + read_length(&after[from..], 0, 0).1;
        let argument = after.trim_start();
        let blanks = after.len() - argument.len();
        match first {
            'a'..='h' => {
                let accidental = after.chars().next();
                let accidental = accidental.filter(|ch| matches!(ch, '+' | '-' | '='));
                let note = Command::Note {
                    letter: first,
                    accidental,
                };
                (note, length(accidental.is_some() as usize))
            }
            'r' | 'R' | '^' => (Command::Other, length(0)),
            'l' => (Command::Length(&after[..length(0)]), length(0)),
            '>' => (Command::OctaveShift(1), 0),
            '<' => (Command::OctaveShift(-1), 0),
            '{' if !self.in_block => {
                self.in_block = true;
                (Command::Open, 0)
            }
            '/' if self.in_block => (Command::NextBranch, 0),
            '}' if self.in_block => {
                self.in_block = false;
                (Command::Close, 0)
            }
            '(' | ')' => {
                let (steps, length) = read_number(after).unwrap_or((1, 0));
                let sign = if first == '(' { -1 } else { 1 };
                (Command::VolumeShift(sign * steps), length)
            }
            'V' if argument.starts_with(['+', '-']) => {
                with_number(blanks, |_, value| Command::VolumeShift(value))
            }
            '_' | 'k' if argument.starts_with('{') => {
                let content = &argument[1..];
                let end = content.find('}');
                let content = &content[..end.unwrap_or(content.len())];
                let length = blanks + 1 + content.len() + end.is_some() as usize;
                (Command::KeySig(content), length)
            }
            '_' | 'k' if argument.starts_with('_') => with_number(blanks + 1, Command::Number),
            '\'' => {
                let end = after.find('\'');
                let content = &after[..end.unwrap_or(after.len())];
                let length = content.len() + end.is_some() as usize;
                (Command::Platform(content), length)
            }
            '\\' if argument.starts_with('=') => {
                let (_, delay) = with_number(blanks + 1, Command::Number);
                let comma = after[delay..].starts_with(',') as usize;
                let (_, volume) = with_number(delay + comma, Command::Number);
                (Command::Other, volume)
            }
            '\\' => (Command::Other, length(0)),
            '~' => (Command::Grace, 0),
            '&' | '[' | 'L' => (Command::Other, 0),
            _ if first.is_ascii() => with_number(0, Command::Number),
            _ => (Command::Other, 0),
        }
    }
}

impl<'a> Iterator for Lexer<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        let rest = &self.line[self.at..];
        let start = self.at + rest.find(|ch: char| !is_blank(ch) && ch != '|')?;
        let first = self.line[start..].chars().next().filter(|&ch| ch != ';')?;
        let arguments = start + first.len_utf8();
        let (command, length) = self.command(first, &self.line[arguments..]);
        self.at = arguments + length;
        Some(Token {
            command,
            start,
            end: self.at,
        })
    }
}

/// The command at byte `column` of a track line.
pub(crate) fn command_at<'a>(doc: &Doc<'a>, line: u32, column: usize) -> Option<Token<'a>> {
    let (selector, track_line) = track_at(doc, line)?;
    let start = if line == track_line { selector.end } else { 0 };
    Lexer::new(doc.line(line), start)
        .find(|token| token.end > column)
        .filter(|token| token.start <= column)
}

fn is_blank(ch: char) -> bool {
    matches!(ch, ' ' | '\t')
}

/// The number `text` starts with and its length: blanks, then decimal, or
/// hexadecimal after `$` or `x`.
pub(crate) fn read_number(text: &str) -> Option<(i32, usize)> {
    let body = text.trim_start_matches(is_blank);
    let (digits, radix) = match body.strip_prefix(['$', 'x']) {
        Some(digits) => (digits, 16),
        None => (body, 10),
    };
    let signed = &digits[indent(digits)..];
    let unsigned = signed.strip_prefix(['+', '-']).unwrap_or(signed);
    let rest = unsigned.trim_start_matches(|ch: char| ch.is_digit(radix));
    if rest.len() == unsigned.len() {
        return None;
    }
    let number = &signed[..signed.len() - rest.len()];
    let value = i32::from_str_radix(number, radix).unwrap_or(i32::MAX);
    Some((value, text.len() - rest.len()))
}

/// The ticks of the length `text` starts with, and how much of it that is:
/// `4` is a part of `whole_note`, `:12` are ticks, and each dot adds half of
/// what was added before. Without a number it is `default`.
pub(crate) fn read_length(text: &str, whole_note: u32, default: u32) -> (u32, usize) {
    let in_ticks = text.starts_with(':');
    let start = in_ticks as usize;
    let (mut ticks, end) = match read_number(&text[start..]) {
        Some((value, length)) if in_ticks => (value.max(0) as u32, start + length),
        Some((value, length)) => (whole_note / value.max(1) as u32, length),
        None => (default, start),
    };
    let dots = text[end..].bytes().take_while(|&byte| byte == b'.').count();
    let mut half = ticks / 2;
    for _ in 0..dots {
        ticks = ticks.saturating_add(half);
        half /= 2;
    }
    (ticks, end + dots)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tokens of `line`, separated by blanks, without `|`.
    fn split(line: &str) -> String {
        let tokens = Lexer::new(line, 0).map(|token| &line[token.start..token.end]);
        tokens.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn arguments_belong_to_their_command() {
        for (line, expected) in [
            ("c4d+8..e:12|f=", "c4 d+8.. e:12 f="),
            ("r4.^8&R16~c32", "r4. ^8 & R16 ~ c32"),
            ("o4c>d<", "o4 c > d <"),
            ("l8.c$10d", "l8. c$10d"),
            ("k-3K+2_-1__4_{+f c}k{C}c", "k-3 K+2 _-1 __4 _{+f c} k{C} c"),
            ("@30v12(2)V-3V+4p3", "@30 v12 (2 ) V-3 V+4 p3"),
            ("[c/d]3[e]f", "[ c / d ]3 [ e ] f"),
            ("{c/d>/e}4", "{ c / d > / e } 4"),
            ("'fm3 0001'c", "'fm3 0001' c"),
            ("\\=2,5c\\8", "\\=2,5 c \\8"),
            ("c ; d", "c"),
            ("あc", "あ c"),
        ] {
            assert_eq!(split(line), expected);
        }
        assert_eq!(split("o 4 c"), "o 4 c");
        assert_eq!(Lexer::new("o 4 c", 0).count(), 2);
    }

    #[test]
    fn commands_have_their_values() {
        let commands = |line| Lexer::new(line, 0).map(|token| token.command);
        let expected = [
            Command::Number('o', 4),
            Command::Number('D', 32),
            Command::VolumeShift(-1),
            Command::VolumeShift(3),
            Command::Number('V', 3),
            Command::KeySig("+f"),
        ];
        assert!(commands("o4D$20(V+3V3k{+f}").eq(expected));
    }

    #[test]
    fn lengths_are_in_ticks() {
        for (text, ticks) in [
            ("4", 24),
            ("4.", 36),
            ("4..", 42),
            (":7", 7),
            ("$10", 6),
            ("", 24),
            (".", 36),
        ] {
            assert_eq!(read_length(text, 96, 24), (ticks, text.len()), "{text}");
        }
    }
}

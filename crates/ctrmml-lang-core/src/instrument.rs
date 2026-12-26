//! `@N <type>` instrument definitions: headers, blocks and previews.
//!
//! A header is `@N` at the very start of a line. The definition goes on
//! until the next line that starts with `@`, `#` or a track selector, and
//! its first word is the type keyword, compared case-insensitively. An
//! indented `@N` is a command or a value of the line above.

use serde::{Deserialize, Serialize};

use crate::doc::Doc;
use crate::text_scan::{ends_name, indent, leading_number, strip_keyword, tag_words, Word};
use crate::track_selector::parse_leading_track_selector;

/// Instrument type of an `@N` definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "lowercase")]
pub enum InstrumentType {
    Fm,
    /// Two pairs of operators of an FM instrument.
    #[serde(rename = "2op")]
    TwoOp,
    Psg,
    Pcm,
}

impl InstrumentType {
    pub const ALL: [Self; 4] = [Self::Fm, Self::TwoOp, Self::Psg, Self::Pcm];

    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Fm => "fm",
            Self::TwoOp => "2op",
            Self::Psg => "psg",
            Self::Pcm => "pcm",
        }
    }

    pub fn parse(keyword: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|ty| keyword.eq_ignore_ascii_case(ty.keyword()))
    }
}

/// A parsed `@N <type>` header. Columns are byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstrumentHeader<'a> {
    pub number: u32,
    /// Just past the digits of `@N`.
    pub number_end: usize,
    /// The type keyword as written; empty when there is none.
    pub keyword: &'a str,
    /// The line that holds the keyword (the `@N` line when there is none).
    pub keyword_line: u32,
    /// The keyword's column in `keyword_line`.
    pub keyword_start: usize,
}

impl InstrumentHeader<'_> {
    pub fn instrument_type(&self) -> Option<InstrumentType> {
        InstrumentType::parse(self.keyword)
    }

    pub fn is(&self, keyword: &str) -> bool {
        self.keyword.eq_ignore_ascii_case(keyword)
    }

    pub fn keyword_end(&self) -> usize {
        self.keyword_start + self.keyword.len()
    }
}

/// The lines of an instrument definition, both inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstrumentBlock {
    /// The line of the `@N` header.
    pub start_line: u32,
    /// The last line that is neither blank nor a comment.
    pub end_line: u32,
    pub instrument_number: u32,
}

/// An instrument that a text defines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Instrument {
    pub instrument_number: u32,
    pub instrument_type: InstrumentType,
    /// The comment on the `@N` line, or the file of a `pcm` instrument.
    pub name: String,
    pub start_line: u32,
    /// The last line that is neither blank nor a comment.
    pub end_line: u32,
}

/// The text of an instrument definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ExtractedBlock {
    pub instrument_number: u32,
    pub instrument_type: InstrumentType,
    pub mml_text: String,
    pub start_line: u32,
    pub end_line: u32,
}

/// Parses `@N` at the start of `line` into the number and the column just
/// past it.
pub fn parse_at_number(line: &str) -> Option<(u32, usize)> {
    let rest = line.strip_prefix('@')?;
    let (number, digits) = leading_number(rest)?;
    ends_name(&rest[digits..]).then_some((number, 1 + digits))
}

/// The comment on an `@N` line, trimmed: the name ym2612_format gives the
/// patch. `None` when it is empty.
pub fn instrument_name(line: &str) -> Option<&str> {
    let (_, comment) = line.split_once(';')?;
    Some(comment.trim()).filter(|name| !name.is_empty())
}

/// The header whose `@N` sits on `line`.
pub fn instrument_header_at<'a>(doc: &Doc<'a>, line: u32) -> Option<InstrumentHeader<'a>> {
    let text = doc.line(line);
    let (number, number_end) = parse_at_number(text)?;
    let header = |keyword_line, (keyword_start, keyword)| InstrumentHeader {
        number,
        number_end,
        keyword,
        keyword_line,
        keyword_start,
    };
    let token = first_token(text, number_end);
    if !token.1.is_empty() {
        return Some(header(line, token));
    }
    let next = continuation(doc, line).find(|&next| !is_blank_or_comment(doc.line(next)));
    Some(match next {
        Some(next) => header(next, first_token(doc.line(next), 0)),
        None => header(line, (text.len(), "")),
    })
}

/// The header whose type keyword sits alone on `line`, below a bare `@N`
/// line.
pub fn instrument_header_for_keyword_line<'a>(
    doc: &Doc<'a>,
    line: u32,
) -> Option<InstrumentHeader<'a>> {
    let previous = (0..line)
        .rev()
        .find(|&previous| !is_blank_or_comment(doc.line(previous)))?;
    instrument_header_at(doc, previous)
        .filter(|header| header.keyword_line == line && !header.keyword.is_empty())
}

/// The lines below `line` that go on with its definition.
fn continuation<'a>(doc: &'a Doc<'a>, line: u32) -> impl Iterator<Item = u32> + 'a {
    (line + 1..doc.line_count()).take_while(|&index| !starts_section(doc.line(index)))
}

/// The definition that covers `line`: the line of its `@N` and its header.
pub(crate) fn definition_around<'a>(
    doc: &Doc<'a>,
    line: u32,
) -> Option<(u32, InstrumentHeader<'a>)> {
    let start_line = (0..=line.min(doc.line_count()))
        .rev()
        .find(|&index| starts_section(doc.line(index)))?;
    Some((start_line, instrument_header_at(doc, start_line)?))
}

/// The last line of the definition whose `@N` is on `start_line`.
pub(crate) fn definition_end(doc: &Doc, start_line: u32) -> u32 {
    continuation(doc, start_line)
        .filter(|&index| !is_blank_or_comment(doc.line(index)))
        .last()
        .unwrap_or(start_line)
}

/// The block of type `ty` that covers `line`.
pub fn find_block_at(doc: &Doc, line: u32, ty: InstrumentType) -> Option<InstrumentBlock> {
    let (start_line, header) =
        definition_around(doc, line).filter(|(_, header)| header.instrument_type() == Some(ty))?;
    let end_line = definition_end(doc, start_line);
    (line <= end_line).then_some(InstrumentBlock {
        start_line,
        end_line,
        instrument_number: header.number,
    })
}

/// The instruments of `text` in its order.
pub fn instruments(text: &str) -> Vec<Instrument> {
    let doc = Doc::new(text);
    (0..doc.line_count())
        .filter_map(|line| {
            let header = instrument_header_at(&doc, line)?;
            let instrument_type = header.instrument_type()?;
            let is_pcm = instrument_type == InstrumentType::Pcm;
            let file = definition_words(&doc, line).nth(1).filter(|_| is_pcm);
            let comment = || instrument_name(doc.line(line)).unwrap_or("").to_string();
            Some(Instrument {
                instrument_number: header.number,
                instrument_type,
                name: file.map_or_else(comment, |word| word.text),
                start_line: line,
                end_line: definition_end(&doc, line),
            })
        })
        .collect()
}

/// The text of the definition whose `@N` is on `start_line`.
fn definition_text(doc: &Doc, start_line: u32) -> String {
    let lines: Vec<&str> = (start_line..=definition_end(doc, start_line))
        .map(|index| doc.line(index))
        .collect();
    lines.join("\n")
}

/// The block of type `ty` that covers `line`, with its text.
pub fn extract_instrument_block(
    text: &str,
    line: u32,
    ty: InstrumentType,
) -> Option<ExtractedBlock> {
    let doc = Doc::new(text);
    let block = find_block_at(&doc, line, ty)?;
    Some(ExtractedBlock {
        instrument_number: block.instrument_number,
        instrument_type: ty,
        mml_text: definition_text(&doc, block.start_line),
        start_line: block.start_line,
        end_line: block.end_line,
    })
}

/// A song with the platform of `text` that plays `block` on `channel`. A
/// `2op` block brings the instruments it is made from.
pub fn build_preview_mml(text: &str, block: &ExtractedBlock, channel: &str) -> String {
    let doc = Doc::new(text);
    // The last one that ctrmml knows counts.
    let mut platform: Vec<&str> = text
        .lines()
        .filter(|line| strip_keyword(line, "#platform").is_some_and(ends_name))
        .collect();
    if platform.is_empty() {
        platform.push("#platform megadrive");
    }
    let mut parts = vec![block.mml_text.clone()];
    let mut line = block.start_line;
    while let Some(source) = two_op_source(&doc, line) {
        parts.push(definition_text(&doc, source));
        line = source;
    }
    parts.push(platform.join("\n"));
    parts.reverse();
    let notes = match block.instrument_type {
        // A note-off stops the sample, so hold the note long enough for it to play out.
        InstrumentType::Pcm => "o4 l1 c^1^1^1",
        _ => "o4 l8 c r d r e r f r g r a r b r >c r",
    };
    format!(
        "{}\n\n{channel} @{} {notes}\n",
        parts.join("\n\n"),
        block.instrument_number
    )
}

/// The line of the instrument that a `2op` definition on `line` is made
/// from. It is above the definition.
fn two_op_source(doc: &Doc, line: u32) -> Option<u32> {
    let block = find_block_at(doc, line, InstrumentType::TwoOp)?;
    let number: u32 = definition_words(doc, block.start_line)
        .nth(1)?
        .text
        .parse()
        .ok()?;
    (0..block.start_line)
        .find(|&index| parse_at_number(doc.line(index)).is_some_and(|(n, _)| n == number))
}

/// The first number from `from` on that no line of `text` defines.
pub fn free_instrument_number(text: &str, from: u32) -> u32 {
    let numbers = text.lines().filter_map(parse_at_number);
    let used: Vec<u32> = numbers.map(|(number, _)| number).collect();
    (from..)
        .find(|number| !used.contains(number))
        .unwrap_or(from)
}

/// The definition that `definition` starts with as the instrument `number`.
pub fn renumber_instrument(definition: &str, number: u32) -> String {
    match parse_at_number(definition) {
        Some((_, end)) => format!("@{number}{}", &definition[end..]),
        None => definition.to_string(),
    }
}

/// The files of the `pcm` instruments as written, each once.
pub fn pcm_paths(text: &str) -> Vec<String> {
    let doc = Doc::new(text);
    let mut paths = Vec::new();
    for line in 0..doc.line_count() {
        if instrument_header_at(&doc, line).is_some_and(|header| header.is("pcm")) {
            let path = definition_words(&doc, line).nth(1).map(|word| word.text);
            paths.extend(path.filter(|path| !paths.contains(path)));
        }
    }
    paths
}

/// The words of the definition of type `ty` that `text` starts with, from
/// its type on.
pub(crate) fn words_from_type(text: &str, ty: InstrumentType) -> Option<Vec<Word>> {
    let doc = Doc::new(text);
    let header = instrument_header_at(&doc, 0)?;
    (header.instrument_type() == Some(ty)).then(|| definition_words(&doc, 0).collect())
}

/// The words of the definition whose `@N` is on `line`, from its type on.
fn definition_words<'a>(doc: &'a Doc<'a>, line: u32) -> impl Iterator<Item = Word> + 'a {
    let text = doc.line(line);
    let number_end = parse_at_number(text).map_or(text.len(), |(_, end)| end);
    let words = tag_words(&text[number_end..], doc.offset(line, number_end));
    let rest =
        continuation(doc, line).flat_map(|index| tag_words(doc.line(index), doc.offset(index, 0)));
    words.into_iter().chain(rest)
}

/// Whether `line` starts a definition, a meta command or a track.
fn starts_section(line: &str) -> bool {
    line.starts_with(['@', '#']) || parse_leading_track_selector(line).is_some()
}

fn is_blank_or_comment(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.is_empty() || trimmed.starts_with(';')
}

/// The first tag token at or after `from`, delimited as ctrmml splits tag
/// values: whitespace, `"`, `,` and `;` (which also ends the line).
fn first_token(line: &str, from: usize) -> (usize, &str) {
    let start = from + indent(&line[from..]);
    let token = &line[start..];
    let end = token.find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | ',' | ';'));
    (start, &token[..end.unwrap_or(token.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(text: &str, line: u32) -> Option<(u32, &str, u32, usize)> {
        instrument_header_at(&Doc::new(text), line)
            .map(|h| (h.number, h.keyword, h.keyword_line, h.keyword_start))
    }

    fn block(text: &str, line: u32, ty: InstrumentType) -> Option<(u32, u32)> {
        find_block_at(&Doc::new(text), line, ty).map(|b| (b.start_line, b.end_line))
    }

    #[test]
    fn at_number_starts_the_line_and_needs_a_boundary_after_the_digits() {
        assert_eq!(parse_at_number("@12 fm"), Some((12, 3)));
        assert_eq!(parse_at_number("@3; lead"), Some((3, 2)));
        for line in ["@1fm", "@fm", "  @3", "A @1 fm", "@99999999999 fm"] {
            assert_eq!(parse_at_number(line), None, "{line}");
        }
    }

    #[test]
    fn headers_hold_the_keyword_or_find_it_below() {
        assert_eq!(header("@5 fm 1 1", 0), Some((5, "fm", 0, 3)));
        assert_eq!(header("@5\tPSG,15", 0), Some((5, "PSG", 0, 3)));
        assert_eq!(header("@5 pcm\"a.wav\"", 0), Some((5, "pcm", 0, 3)));
        assert_eq!(header("@5 fmt", 0), Some((5, "fmt", 0, 3)));
        assert_eq!(
            header("@1\n; comment\n\n\n\n  fm ; type\n\t1 2", 0),
            Some((1, "fm", 5, 2))
        );
        assert_eq!(header("@1\n\nFM c", 0), Some((1, "", 0, 2)));
    }

    #[test]
    fn keyword_lines_map_back_to_their_header() {
        let doc = Doc::new("@1 ; lead\n; comment\n\n\n FM\n\t1 2");
        let found = instrument_header_for_keyword_line(&doc, 4).expect("header");
        assert_eq!(found.number, 1);
        assert_eq!(found.instrument_type(), Some(InstrumentType::Fm));
        assert!(instrument_header_for_keyword_line(&doc, 5).is_none());
    }

    #[test]
    fn blocks_end_before_the_next_section() {
        use InstrumentType::{Fm, Psg, TwoOp};
        for (text, line, ty, expected) in [
            ("@1 fm\n\t1\n\t2\n\nA c", 1, Fm, Some((0, 2))),
            ("@1 FM\n\t1", 0, Fm, Some((0, 1))),
            ("@2\n; c\n fm\n\t1\n\nA c", 3, Fm, Some((0, 3))),
            ("@9 psg\n\t15>10:5\n\t1", 2, Fm, None),
            ("@9 psg\n\t15>10:5\n\nA c", 1, Psg, Some((0, 1))),
            ("@2 2OP 1\n 1 1 1 1 0", 1, TwoOp, Some((0, 1))),
            ("A c\n\t1", 1, Fm, None),
            ("@1 fmt\n\t1", 1, Fm, None),
            ("@1 fm\n\t1\n\n\n; c\n\n\t2", 3, Fm, Some((0, 6))),
            ("@1 fm\n\t1\n\n\n; c", 4, Fm, None),
            ("@1 fm\n\t1\n; c\n; d", 0, Fm, Some((0, 1))),
            ("@1 psg\n 15\n @2 fm", 2, Psg, Some((0, 2))),
        ] {
            assert_eq!(block(text, line, ty), expected, "{text:?}");
        }
    }

    fn preview(text: &str, line: u32, ty: InstrumentType, channel: &str) -> String {
        let block = extract_instrument_block(text, line, ty).expect("block");
        build_preview_mml(text, &block, channel)
    }

    #[test]
    fn previews_play_the_block_on_the_platform_of_the_song() {
        let fm = "#platform mdsdrv\n@1\r\n fm\r\n\t1 1\n\nA c\n";
        assert_eq!(
            preview(fm, 1, InstrumentType::Fm, "J 'mode 1'"),
            "#platform mdsdrv\n\n@1\n fm\n\t1 1\n\n\
             J 'mode 1' @1 o4 l8 c r d r e r f r g r a r b r >c r\n"
        );
        assert_eq!(
            preview("@4 pcm \"snare.wav\"\n", 0, InstrumentType::Pcm, "F"),
            "#platform megadrive\n\n@4 pcm \"snare.wav\"\n\nF @4 o4 l1 c^1^1^1\n"
        );
    }

    #[test]
    fn previews_keep_every_platform_line() {
        let text = "#platform megadrive\n  #platform x\n#platforms\n@1 psg 15\n#PLATFORM MDSDRV\n";
        let song = preview(text, 3, InstrumentType::Psg, "G");
        assert!(
            song.starts_with("#platform megadrive\n#PLATFORM MDSDRV\n\n@1 psg 15\n\nG @1 "),
            "{song}"
        );
    }

    #[test]
    fn previews_of_2op_bring_the_instruments_it_is_made_from() {
        let text = "@1 fm\n 4 0\n@1 psg\n@5 2op 1 1 1 1 1 0\n@6\n 2op ; x\n 5,2,2,2,2,0\n";
        let song = preview(text, 4, InstrumentType::TwoOp, "A");
        assert!(
            song.starts_with(
                "#platform megadrive\n\n@1 fm\n 4 0\n\n@5 2op 1 1 1 1 1 0\n\n\
                 @6\n 2op ; x\n 5,2,2,2,2,0\n\nA @6 "
            ),
            "{song}"
        );
        let song = preview("@2 2op 1 1 1 1 1 0\n@1 fm\n", 0, InstrumentType::TwoOp, "A");
        assert!(!song.contains("@1 fm"), "{song}");
    }

    #[test]
    fn instruments_have_a_name_and_their_lines() {
        let text = concat!(
            "#title x\n",
            "@1 fm ; Bass\n 4 0 ; 5\n\n",
            "@2 ; Kick\r\n PCM \"a/kick.wav\"\r\n",
            "@3 pcm ; Snare\n",
            "@4 psg 15\n",
            "@5 fmt\n@6\n@M1 0\nA @1 c\n",
            "@1 2op 1 1 1 1 1 0 ;\n",
        );
        let found: Vec<String> = instruments(text)
            .iter()
            .map(|it| {
                let (number, ty) = (it.instrument_number, it.instrument_type.keyword());
                format!(
                    "@{number} {ty} {:?} {}-{}",
                    it.name, it.start_line, it.end_line
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                r#"@1 fm "Bass" 1-2"#,
                r#"@2 pcm "a/kick.wav" 4-5"#,
                r#"@3 pcm "Snare" 6-6"#,
                r#"@4 psg "" 7-7"#,
                r#"@1 2op "" 12-12"#,
            ]
        );
    }

    #[test]
    fn free_numbers_are_those_without_a_definition() {
        let text = "@20 pcm \"a.wav\"\n@21\r\n@22x fm\n @22 fm\nA @22 c\n@23 psg";
        for (from, number) in [(1, 1), (20, 22), (22, 22), (23, 24)] {
            assert_eq!(free_instrument_number(text, from), number);
        }
    }

    #[test]
    fn renumbering_changes_the_first_number() {
        for (definition, expected) in [
            ("@1 fm ; @1\n 1\n", "@12 fm ; @1\n 1\n"),
            ("@1\n fm", "@12\n fm"),
            ("; @1 fm", "; @1 fm"),
        ] {
            assert_eq!(renumber_instrument(definition, 12), expected);
        }
    }

    #[test]
    fn pcm_paths_are_the_first_values_after_the_type() {
        let text = concat!(
            "@1 pcm \"a b.wav\" rate=8000 ; \"no.wav\"\n",
            "@2 PCM c.wav,offset=1\n",
            "@3 ; no.wav\n",
            "\n",
            " pcm ; no.wav\n",
            " \"ドラム/d\\\\e.wav\"\n",
            "@4 pcm c.wav\n",
            "@5 pcm\n",
            "; @6 pcm no.wav\n",
            "@7 psg 15\n",
            "  @8 pcm no.wav\n",
        );
        assert_eq!(pcm_paths(text), ["a b.wav", "c.wav", "ドラム/d\\e.wav"]);
    }
}

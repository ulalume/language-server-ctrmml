//! Scans of one line. Columns are byte offsets.

/// Whether column `col` is inside a `_{...}` key signature.
pub fn is_in_key_sig(line: &str, col: usize) -> bool {
    let before = &line[..line.floor_char_boundary(col)];
    before.rfind("_{") > before.rfind('}')
}

/// Whether column `col` is after a `;` that starts a comment.
pub fn is_in_comment(line: &str, col: usize) -> bool {
    comment_start(line).is_some_and(|start| start < col)
}

/// The first `;` outside `"..."` and `'...'`.
pub(crate) fn comment_start(line: &str) -> Option<usize> {
    let mut quote = None;
    line.bytes().position(|byte| {
        match quote {
            Some(open) if open == byte => quote = None,
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            _ => {}
        }
        quote.is_none() && byte == b';'
    })
}

/// The token touching column `col` and its byte span: the cursor walks left
/// over whitespace to the nearest character, then takes the run of
/// [`is_token_byte`] bytes around it. `^` and `&` are tokens of their own.
pub fn token_at(line: &str, col: usize) -> Option<(&str, usize, usize)> {
    let bytes = line.as_bytes();
    let mut at = col.min(line.len().checked_sub(1)?);
    while at > 0 && bytes[at].is_ascii_whitespace() {
        at -= 1;
    }
    at = line.floor_char_boundary(at);

    let ch = line[at..].chars().next()?;
    let (mut start, mut end) = (at, at + ch.len_utf8());
    if !matches!(ch, '^' | '&') {
        while start > 0 && is_token_byte(bytes[start - 1]) {
            start -= 1;
        }
        while end < line.len() && is_token_byte(bytes[end]) {
            end += 1;
        }
    }
    Some((&line[start..end], start, end))
}

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"#@_=*-+{}".contains(&byte)
}

/// The whitespace-delimited run around column `col` and its byte span.
pub(crate) fn whitespace_token_at(line: &str, col: usize) -> Option<(&str, usize, usize)> {
    let bytes = line.as_bytes();
    let before = bytes.get(..col)?.iter().rposition(|&byte| is_ws(byte));
    let after = bytes[col..].iter().position(|&byte| is_ws(byte));
    let start = before.map_or(0, |space| space + 1);
    let end = after.map_or(line.len(), |space| col + space);
    (start < end).then(|| (&line[start..end], start, end))
}

/// ASCII whitespace including the vertical tab.
pub(crate) fn is_ws(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte == 0x0b
}

/// The runs of `input` between whitespace outside `"..."`. The quotes stay
/// part of their run.
pub(crate) fn split_outside_double_quotes(input: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    input
        .split(move |ch: char| {
            quoted ^= ch == '"';
            !quoted && ch.is_whitespace()
        })
        .filter(|token| !token.is_empty())
}

/// A word of a definition and the byte offsets of what is written for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Word {
    pub(crate) text: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// The words of a line of a definition: the runs between whitespace and
/// `,`, and the text in `"..."` with its escapes, up to the comment. The
/// line is at byte `offset` of its text.
pub(crate) fn tag_words(line: &str, offset: usize) -> Vec<Word> {
    let mut words = Vec::new();
    let mut rest = line;
    loop {
        rest = rest.trim_start_matches(|ch: char| ch == ',' || ch.is_whitespace());
        let (text, after) = if rest.is_empty() || rest.starts_with(';') {
            return words;
        } else if let Some(quoted) = rest.strip_prefix('"') {
            unquote(quoted)
        } else {
            let ends_word = |ch: char| matches!(ch, '"' | ',' | ';') || ch.is_whitespace();
            let (word, after) = rest.split_at(rest.find(ends_word).unwrap_or(rest.len()));
            (word.to_string(), after)
        };
        words.push(Word {
            text,
            start: offset + line.len() - rest.len(),
            end: offset + line.len() - after.len(),
        });
        rest = after;
    }
}

/// The text up to the closing quote and what follows the quote.
fn unquote(quoted: &str) -> (String, &str) {
    let mut text = String::new();
    let mut chars = quoted.chars();
    while let Some(ch) = chars.next().filter(|ch| *ch != '"') {
        text.extend(match ch {
            '\\' => chars.next().map(|ch| match ch {
                'n' => '\n',
                't' => '\t',
                _ => ch,
            }),
            _ => Some(ch),
        });
    }
    (text, chars.as_str())
}

/// The columns of the pair of `quote` bytes around `col`. Quotes pair up
/// from the start of the line.
pub(crate) fn quote_bounds(line: &str, col: usize, quote: char) -> Option<(usize, usize)> {
    let mut quotes = line.match_indices(quote).map(|(column, _)| column);
    while let (Some(left), Some(right)) = (quotes.next(), quotes.next()) {
        if (left..=right).contains(&col) {
            return Some((left, right));
        }
    }
    None
}

/// Whether `token` is an `@<digits>` instrument reference.
pub(crate) fn is_at_number(token: &str) -> bool {
    token
        .strip_prefix('@')
        .is_some_and(|rest| !rest.is_empty() && digits_len(rest) == rest.len())
}

/// Whether a name may end before `rest`: at whitespace, `;` or the end of
/// the line.
pub(crate) fn ends_name(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with(|ch: char| ch.is_whitespace() || ch == ';')
}

/// Strips a case-insensitive `keyword` from the start of `text`.
pub(crate) fn strip_keyword<'a>(text: &'a str, keyword: &str) -> Option<&'a str> {
    let (head, rest) = text.split_at_checked(keyword.len())?;
    head.eq_ignore_ascii_case(keyword).then_some(rest)
}

/// The width of the whitespace `text` starts with.
pub(crate) fn indent(text: &str) -> usize {
    text.len() - text.trim_start().len()
}

/// The number of digits `text` starts with.
pub(crate) fn digits_len(text: &str) -> usize {
    text.bytes().take_while(u8::is_ascii_digit).count()
}

/// The number `text` starts with and its width.
pub(crate) fn leading_number(text: &str) -> Option<(u32, usize)> {
    let digits = digits_len(text);
    Some((text[..digits].parse().ok()?, digits))
}

/// The number `text` starts with, which may have a sign.
pub(crate) fn leading_integer(text: &str) -> Option<i32> {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let end = text.len() - unsigned.len() + digits_len(unsigned);
    text[..end].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The columns of `line` where `test` holds.
    fn columns(line: &str, test: fn(&str, usize) -> bool) -> Vec<usize> {
        (0..=line.len() + 1).filter(|&c| test(line, c)).collect()
    }

    #[test]
    fn key_signatures_run_from_the_opener_to_the_brace() {
        assert_eq!(columns("A _{+c} c", is_in_key_sig), [4, 5, 6]);
        assert_eq!(columns("_{+c", is_in_key_sig), [2, 3, 4, 5]);
        assert!(columns("A {c/e}", is_in_key_sig).is_empty());
        assert_eq!(columns("あ_{c", is_in_key_sig), [5, 6, 7]);
    }

    #[test]
    fn comments_start_outside_quotes() {
        assert_eq!(columns("c ; d", is_in_comment), [3, 4, 5, 6]);
        assert_eq!(columns("'; a' ;", is_in_comment), [7, 8]);
        assert_eq!(columns("\"a'b\" ;", is_in_comment), [7, 8]);
        assert_eq!(columns("'a\"b' ;", is_in_comment), [7, 8]);
        assert!(columns("'open ; c", is_in_comment).is_empty());
    }

    #[test]
    fn tokens_take_command_characters_and_skip_left_over_whitespace() {
        assert_eq!(token_at("@12 cde", 1), Some(("@12", 0, 3)));
        assert_eq!(token_at("c^d", 1), Some(("^", 1, 2)));
        assert_eq!(token_at("c&d", 1), Some(("&", 1, 2)));
        assert_eq!(token_at("cde  fgh", 4), Some(("cde", 0, 3)));
        assert_eq!(token_at("A 𝄞 ", 7), Some(("𝄞", 2, 6)));
        assert_eq!(token_at("", 0), None);
    }

    #[test]
    fn whitespace_token_spans_the_run_around_the_cursor() {
        let line = "A cde@2fg r";
        assert_eq!(whitespace_token_at(line, 4), Some(("cde@2fg", 2, 9)));
        assert_eq!(whitespace_token_at("A  c", 2), None);
        assert_eq!(whitespace_token_at("A", 5), None);
    }

    #[test]
    fn splitting_keeps_whitespace_inside_double_quotes() {
        let split = |line| split_outside_double_quotes(line).collect::<Vec<_>>();
        assert_eq!(
            split("@1 pcm\t\"drums and bass.wav\"  rate=8000"),
            ["@1", "pcm", "\"drums and bass.wav\"", "rate=8000"]
        );
        assert_eq!(split("@1 \"ドラム kick"), ["@1", "\"ドラム kick"]);
    }

    #[test]
    fn tag_words_end_at_the_comment() {
        let words = |line| {
            let words = tag_words(line, 10).into_iter();
            words
                .map(|word| (word.text, word.start - 10, word.end - 10))
                .collect::<Vec<_>>()
        };
        let word = |text: &str, start, end| (text.to_string(), start, end);
        assert_eq!(
            words(r#" pcm,"ド;\"b\n"x "" rate=1;y"#),
            [
                word("pcm", 1, 4),
                word("ド;\"b\n", 5, 16),
                word("x", 16, 17),
                word("", 18, 20),
                word("rate=1", 21, 27),
            ]
        );
        assert_eq!(words("\"open a"), [word("open a", 0, 7)]);
        assert!(words(" ; c").is_empty());
    }

    #[test]
    fn integers_end_at_the_first_other_character() {
        let cases = [("12", Some(12)), ("-4x", Some(-4)), ("+1", Some(1))];
        for (text, expected) in cases.into_iter().chain([("-", None), ("x1", None)]) {
            assert_eq!(leading_integer(text), expected, "{text}");
        }
    }

    #[test]
    fn quotes_pair_up_from_the_line_start() {
        let line = "'a' x 'b'";
        assert_eq!(quote_bounds(line, 1, '\''), Some((0, 2)));
        assert_eq!(quote_bounds(line, 4, '\''), None);
        assert_eq!(quote_bounds(line, 7, '\''), Some((6, 8)));
        assert_eq!(quote_bounds("'open", 2, '\''), None);
    }

    #[test]
    fn at_numbers_are_digits_only() {
        assert!(is_at_number("@12"));
        for token in ["@", "@1a", "12"] {
            assert!(!is_at_number(token), "{token}");
        }
    }
}

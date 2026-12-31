use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use encoding_rs::SHIFT_JIS;

pub(crate) fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let url = url::Url::parse(uri).ok()?;
    url.to_file_path().ok()
}

pub(crate) fn uri_to_dir(uri: &str) -> Option<PathBuf> {
    Some(uri_to_path(uri)?.parent()?.to_path_buf())
}

pub(crate) fn has_extension(path: &Path, extensions: &[impl AsRef<str>]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extensions
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known.as_ref()))
        })
}

pub(crate) fn is_mml_uri(uri: &str) -> bool {
    uri_to_path(uri).is_some_and(|path| has_extension(&path, &["mml"]))
}

pub(crate) fn read_file_text(uri: &str) -> Option<String> {
    let path = uri_to_path(uri)?;
    std::fs::read(path).ok().map(decode_text)
}

/// UTF-8 text, or Shift_JIS. UTF-8 with a few broken bytes stays UTF-8,
/// with U+FFFD for them.
fn decode_text(bytes: Vec<u8>) -> String {
    let bytes = match String::from_utf8(bytes) {
        Ok(text) => return text,
        Err(error) => error.into_bytes(),
    };
    let text = String::from_utf8_lossy(&bytes);
    let is_broken = |c: &char| *c == char::REPLACEMENT_CHARACTER;
    let broken = text.chars().filter(is_broken).count();
    let intact = text.chars().filter(|c| !c.is_ascii()).count() - broken;
    if broken > intact {
        SHIFT_JIS.decode_without_bom_handling(&bytes).0.into_owned()
    } else {
        text.into_owned()
    }
}

/// Line `line_index` of `text` without its line ending; empty past the end.
pub(crate) fn line_at(text: &str, line_index: u32) -> &str {
    text.split('\n')
        .nth(line_index as usize)
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .unwrap_or("")
}

/// Whether `path` is named like a binary instrument file that can be read.
pub(crate) fn is_fm_instrument(path: &Path) -> bool {
    static EXTENSIONS: LazyLock<Vec<String>> = LazyLock::new(|| {
        ym2612_format::formats()
            .into_iter()
            .filter(|format| format.can_read && !format.is_text)
            .flat_map(|format| format.extensions)
            .collect()
    });
    has_extension(path, &EXTENSIONS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_utf_8_or_shift_jis() {
        let title = "#title \u{30c6}\u{30b9}\u{30c8}\n";
        assert_eq!(decode_text(title.into()), title);
        let shift_jis = b"#title \x83\x65\x83\x58\x83\x67\n";
        assert_eq!(decode_text(shift_jis.to_vec()), title);
        let mut broken = title.as_bytes().to_vec();
        broken.push(b'\xff');
        assert_eq!(decode_text(broken), format!("{title}\u{fffd}"));
    }

    #[test]
    fn fm_instrument_extensions_come_from_the_format_list() {
        assert!(is_fm_instrument(Path::new("lead.dmp")));
        assert!(is_fm_instrument(Path::new("song.vgz")));
        assert!(is_fm_instrument(Path::new("strings.TFI")));
        assert!(!is_fm_instrument(Path::new("demo.mml")));
        assert!(!is_fm_instrument(Path::new("notes.txt")));
    }
}

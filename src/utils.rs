use std::path::{Path, PathBuf};
use std::sync::LazyLock;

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
    std::fs::read_to_string(path).ok()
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
    fn fm_instrument_extensions_come_from_the_format_list() {
        assert!(is_fm_instrument(Path::new("lead.dmp")));
        assert!(is_fm_instrument(Path::new("song.vgz")));
        assert!(is_fm_instrument(Path::new("strings.TFI")));
        assert!(!is_fm_instrument(Path::new("demo.mml")));
        assert!(!is_fm_instrument(Path::new("notes.txt")));
    }
}

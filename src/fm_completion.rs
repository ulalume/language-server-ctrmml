//! Patches read from instrument files, for `@N fm` completion.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use ctrmml_lang_core::completion::FmPatchData;

use crate::backend::Backend;
use crate::workspace_files::{relative_path, ListedFile};

/// Patches parsed from each instrument file, reused while the file keeps
/// its size and modification time.
#[derive(Default)]
pub(crate) struct FmPatchCache {
    files: Mutex<HashMap<PathBuf, ParsedFile>>,
}

struct ParsedFile {
    modified: Option<SystemTime>,
    len: u64,
    /// `rel_path` is left empty: it depends on the document.
    patches: Arc<[FmPatchData]>,
}

impl FmPatchCache {
    /// The patches of `files` as seen from `base`.
    fn patches_for(&self, files: &[ListedFile], base: &Path) -> Vec<FmPatchData> {
        let mut out = Vec::new();
        for file in files {
            let Some(rel_path) = relative_path(&file.path, base).filter(|path| !path.is_empty())
            else {
                continue;
            };
            let patches = self.patches(file);
            out.extend(patches.iter().map(|patch| FmPatchData {
                rel_path: rel_path.clone(),
                ..patch.clone()
            }));
        }
        out
    }

    /// The patches of `file`, parsed again only if it is new or changed.
    fn patches(&self, file: &ListedFile) -> Arc<[FmPatchData]> {
        if let Some(parsed) = self.files.lock().expect("patch cache lock").get(&file.path) {
            if parsed.modified == file.modified && parsed.len == file.len {
                return Arc::clone(&parsed.patches);
            }
        }
        let parsed = ParsedFile {
            modified: file.modified,
            len: file.len,
            patches: parse_instrument_file(&file.path).into(),
        };
        let patches = Arc::clone(&parsed.patches);
        self.files
            .lock()
            .expect("patch cache lock")
            .insert(file.path.clone(), parsed);
        patches
    }
}

fn parse_instrument_file(file: &Path) -> Vec<FmPatchData> {
    let text = |part: Option<&OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    // The file stem is the fallback patch name for formats that carry none.
    let (stem, extension) = (text(file.file_stem()), text(file.extension()));
    let parsed = std::fs::read(file)
        .ok()
        .and_then(|data| ym2612_format::parse(&data, &stem, Some(&extension)).ok());
    parsed
        .into_iter()
        .flat_map(|parsed| parsed.patches)
        .filter_map(|patch| {
            Some(FmPatchData {
                rel_path: String::new(),
                name: Some(patch.name).filter(|name| !name.trim().is_empty()),
                mml: patch.mml.filter(|mml| !mml.trim().is_empty())?.into(),
                has_macros: patch.has_macros,
            })
        })
        .collect()
}

impl Backend {
    pub(crate) async fn fm_patches(&self, uri: &str) -> Vec<FmPatchData> {
        let Some(base) = self.base_dir(uri) else {
            return Vec::new();
        };
        let files = self.files_near(uri, |files| &files.instruments).await;
        let cache = Arc::clone(&self.fm_patches);
        tokio::task::spawn_blocking(move || cache.patches_for(&files, &base))
            .await
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_files::scan;

    const SAMPLE_MML: &str = "@1 fm ; sample\n\
; ALG  FB\n\
    0   5\n\
;  AR  DR  SR  RR  SL  TL  KS  ML  DT SSG\n\
   25   8   6   3   5  32   0   7   1   0 ; OP1\n\
   30  16   8   4   3  28   0   5   2   0 ; OP2\n\
   29   6   7   4   4  34   0   3   5   0 ; OP3\n\
   30   8   5   3   7   7   0   1   0   0 ; OP4\n";

    fn sample_dmp() -> Vec<u8> {
        ym2612_format::convert(SAMPLE_MML.as_bytes(), "input.mml", Some("mml"), 0, "dmp")
            .expect("convert mml to dmp")
    }

    #[test]
    fn scanned_instrument_files_parse_into_core_patches() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_path_buf();
        std::fs::write(root.join("piano.dmp"), sample_dmp()).expect("write dmp");

        let files = scan(&root).instruments;
        let core = FmPatchCache::default().patches_for(&files, &root.join("songs"));

        assert_eq!(core.len(), 1);
        assert_eq!(core[0].rel_path, "../piano.dmp");
        assert_eq!(core[0].name.as_deref(), Some("piano"));
        assert!(core[0].mml.starts_with("@1 fm"));
        assert!(core[0].mml.contains("OP4"));
        assert!(!core[0].has_macros);

        // Core drops the header when it inserts the patch.
        let list = ctrmml_lang_core::completion_resolve(
            "@1 fm ",
            ctrmml_lang_core::Pos {
                line: 0,
                character: 6,
            },
            &ctrmml_lang_core::CompletionSettings::default(),
            ctrmml_lang_core::DataPayload::FmPatches(core),
        );
        let insert = &list.items[0].insert.text;
        assert!(!insert.contains("@1") && insert.contains("OP4"), "{insert}");
    }

    #[test]
    fn unchanged_files_reuse_their_parsed_patches() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_path_buf();
        std::fs::write(root.join("piano.dmp"), sample_dmp()).expect("write dmp");
        let cache = FmPatchCache::default();

        let mut file = scan(&root).instruments.remove(0);
        let first = cache.patches(&file);
        assert!(Arc::ptr_eq(&first, &cache.patches(&file)));
        file.len += 1;
        assert!(!Arc::ptr_eq(&first, &cache.patches(&file)));
    }

    #[test]
    fn lfo_comment_carries_no_rate_when_the_patch_has_none() {
        let mut dmp = sample_dmp();
        dmp[3] = 2; // FMS
        dmp[6] = 1; // AMS
        let parsed = ym2612_format::parse(&dmp, "lfo", Some("dmp")).expect("parse dmp");
        let mml = parsed.patches[0].mml.as_deref().expect("mml text");
        assert!(mml.contains("; 'lfo 1 2' ; LFO"), "{mml}");
        assert!(!mml.contains("lforate"), "{mml}");
    }
}

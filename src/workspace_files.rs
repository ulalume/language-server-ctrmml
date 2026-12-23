//! The WAV and FM instrument files a document can use, for path and patch
//! completion. Listings are cached per search root.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use walkdir::{DirEntry, WalkDir};

use crate::backend::Backend;
use crate::utils::{has_extension, is_fm_instrument, uri_to_dir};

/// A listing older than this is refreshed in the background on next use.
const RESCAN_AFTER: Duration = Duration::from_secs(5);

/// `modified` and `len` are read for instrument files only.
#[derive(Debug, Clone)]
pub(crate) struct ListedFile {
    pub(crate) path: PathBuf,
    pub(crate) modified: Option<SystemTime>,
    pub(crate) len: u64,
}

#[derive(Debug, Default)]
pub(crate) struct RootFiles {
    pub(crate) wav: Vec<ListedFile>,
    pub(crate) instruments: Vec<ListedFile>,
}

struct Listing {
    files: Arc<RootFiles>,
    scanned: Instant,
    refreshing: bool,
}

#[derive(Default)]
pub(crate) struct WorkspaceFiles {
    listings: Mutex<HashMap<PathBuf, Listing>>,
}

impl WorkspaceFiles {
    /// The files under `root`. The first call waits for a scan; later calls
    /// return the last listing at once and refresh it in the background
    /// once it is stale.
    pub(crate) async fn under(self: &Arc<Self>, root: &Path) -> Arc<RootFiles> {
        {
            let mut listings = self.listings.lock().expect("listing lock");
            if let Some(listing) = listings.get_mut(root) {
                if !listing.refreshing && listing.scanned.elapsed() >= RESCAN_AFTER {
                    listing.refreshing = true;
                    let files = Arc::clone(self);
                    let root = root.to_path_buf();
                    tokio::spawn(async move { files.rescan(root).await });
                }
                return Arc::clone(&listing.files);
            }
        }
        self.rescan(root.to_path_buf()).await
    }

    /// Scan `root` and store the listing. The scan finishes and is stored
    /// even if the caller stops waiting.
    async fn rescan(self: &Arc<Self>, root: PathBuf) -> Arc<RootFiles> {
        let this = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let files = Arc::new(scan(&root));
            this.listings.lock().expect("listing lock").insert(
                root,
                Listing {
                    files: Arc::clone(&files),
                    scanned: Instant::now(),
                    refreshing: false,
                },
            );
            files
        })
        .await
        .unwrap_or_default()
    }
}

/// Walk `root`, skipping hidden entries, `node_modules` and `target`.
/// File symlinks count as the files they point at.
pub(crate) fn scan(root: &Path) -> RootFiles {
    let mut files = RootFiles::default();
    let entries = WalkDir::new(root)
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || !is_skipped(entry))
        .filter_map(Result::ok);
    for entry in entries {
        let file_type = entry.file_type();
        let path = entry.path();
        if !(file_type.is_file() || (file_type.is_symlink() && path.is_file())) {
            continue;
        }
        let mut file = ListedFile {
            path: path.to_path_buf(),
            modified: None,
            len: 0,
        };
        if has_extension(path, &["wav"]) {
            files.wav.push(file);
        } else if is_fm_instrument(path) {
            if let Ok(metadata) = std::fs::metadata(path) {
                file.modified = metadata.modified().ok();
                file.len = metadata.len();
            }
            files.instruments.push(file);
        }
    }
    files
}

fn is_skipped(entry: &DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();
    name.starts_with('.')
        || (entry.file_type().is_dir() && matches!(name.as_ref(), "node_modules" | "target"))
}

impl Backend {
    /// What completed paths are relative to: the document's directory, else
    /// the first workspace root.
    pub(crate) fn base_dir(&self, uri: &str) -> Option<PathBuf> {
        uri_to_dir(uri).or_else(|| self.session().roots.first().cloned())
    }

    /// The files `pick` selects from the document's directory and the
    /// workspace roots, each once.
    pub(crate) async fn files_near(
        &self,
        uri: &str,
        pick: fn(&RootFiles) -> &[ListedFile],
    ) -> Vec<ListedFile> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        for root in uri_to_dir(uri).iter().chain(&self.session().roots) {
            let files = self.workspace_files.under(root).await;
            let new = pick(&files)
                .iter()
                .filter(|file| seen.insert(file.path.clone()));
            found.extend(new.cloned());
        }
        found
    }

    /// WAV files the document can name.
    pub(crate) async fn pcm_paths(&self, uri: &str) -> Vec<String> {
        let Some(base) = self.base_dir(uri) else {
            return Vec::new();
        };
        self.files_near(uri, |files| &files.wav)
            .await
            .iter()
            .filter_map(|file| relative_path(&file.path, &base))
            .collect()
    }
}

/// `path` as a song in `base` writes it, with `/` on every platform.
pub(crate) fn relative_path(path: &Path, base: &Path) -> Option<String> {
    pathdiff::diff_paths(path, base).map(|relative| relative.to_string_lossy().replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(files: &[ListedFile]) -> Vec<&Path> {
        files.iter().map(|file| file.path.as_path()).collect()
    }

    #[test]
    fn completed_paths_are_relative_to_the_base() {
        let relative = |path| relative_path(Path::new(path), Path::new("/w/songs"));
        assert_eq!(relative("/w/songs/a.wav").as_deref(), Some("a.wav"));
        assert_eq!(
            relative("/w/assets/kick.wav").as_deref(),
            Some("../assets/kick.wav")
        );
    }

    #[test]
    fn scan_lists_wav_and_instrument_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        std::fs::create_dir_all(root.join("samples")).expect("create test directory");
        std::fs::write(root.join("samples/kick.wav"), b"wave").expect("write wav");
        std::fs::write(root.join("samples/lead.dmp"), b"patch").expect("write dmp");
        std::fs::write(root.join("samples/notes.txt"), b"nope").expect("write txt");

        let files = scan(root);
        assert_eq!(paths(&files.wav), [root.join("samples/kick.wav")]);
        assert_eq!(files.instruments.len(), 1);
        assert_eq!(files.instruments[0].path, root.join("samples/lead.dmp"));
        assert_eq!(files.instruments[0].len, 5);
    }

    #[test]
    fn scan_skips_hidden_entries_and_build_folders() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        for dir in [".git", "node_modules/pkg", "target/debug", "songs"] {
            std::fs::create_dir_all(root.join(dir)).expect("create test directory");
        }
        for file in [
            ".git/a.wav",
            "node_modules/pkg/b.wav",
            "target/debug/c.wav",
            "songs/.d.wav",
            "songs/e.wav",
        ] {
            std::fs::write(root.join(file), b"wave").expect("write wav");
        }

        assert_eq!(paths(&scan(root).wav), [root.join("songs/e.wav")]);
    }

    #[cfg(unix)]
    #[test]
    fn scan_follows_file_symlinks() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        std::fs::create_dir_all(root.join("samples")).expect("create test directory");
        std::fs::write(root.join("sample-data"), b"wave").expect("write target");
        symlink(root.join("sample-data"), root.join("samples/kick.wav")).expect("create symlink");
        symlink(root.join("sample-data"), root.join("samples/lead.dmp")).expect("create symlink");

        let files = scan(root);
        assert_eq!(paths(&files.wav), [root.join("samples/kick.wav")]);
        assert_eq!(files.instruments[0].len, 4);
    }

    #[tokio::test]
    async fn listings_are_reused_until_stale() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        std::fs::write(root.join("a.wav"), b"wave").expect("write wav");
        let files = Arc::new(WorkspaceFiles::default());

        assert_eq!(files.under(root).await.wav.len(), 1);
        std::fs::write(root.join("b.wav"), b"wave").expect("write wav");
        assert_eq!(files.under(root).await.wav.len(), 1);
    }
}

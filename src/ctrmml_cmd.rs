use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const CTRMML_CMD_REPO: &str = "ulalume/ctrmml-cmd";
pub(crate) const CTRMML_CMD_NAME: &str = "ctrmml-cmd";
/// The ctrmml-cmd release downloaded when none is configured or on PATH.
pub(crate) const CTRMML_CMD_VERSION: &str = "v0.0.76";
/// A download that makes no progress for this long fails.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);

/// Resolve the command to run: the configured path, and nothing else if
/// there is one. Otherwise, in order: `CTRMML_CMD_PATH`, `ctrmml-cmd` on
/// PATH, then the pinned release (downloaded into the cache on first use).
pub(crate) async fn resolve_command_path(config_path: Option<String>) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let path = match config_path {
            Some(path) => which::which(&path)
                .map_err(|e| format!("cannot run the configured command_path `{path}`: {e}"))?,
            None => env::var("CTRMML_CMD_PATH")
                .ok()
                .into_iter()
                .chain([CTRMML_CMD_NAME.to_string()])
                .find_map(|command| which::which(command).ok())
                .map_or_else(download_ctrmml_cmd, Ok)?,
        };
        Ok(path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("failed to look up {CTRMML_CMD_NAME}: {e}"))?
}

/// Run a subcommand with the arguments `configure` adds and `stdin_text`
/// on its stdin.
pub(crate) async fn run_ctrmml_cmd(
    cmd_path: &str,
    subcommand: &str,
    stdin_text: Option<&str>,
    configure: impl FnOnce(&mut Command),
) -> Result<Output, String> {
    let mut cmd = Command::new(cmd_path);
    cmd.arg(subcommand);
    configure(&mut cmd);
    // The server's own stdin carries its messages.
    cmd.stdin(match stdin_text {
        Some(_) => Stdio::piped(),
        None => Stdio::null(),
    });
    let failed = |e| format!("failed to run {CTRMML_CMD_NAME} {subcommand}: {e}");
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(failed)?;
    if let (Some(text), Some(mut stdin)) = (stdin_text, child.stdin.take()) {
        // A child that exits without reading its input says why itself.
        let _ = stdin.write_all(text.as_bytes()).await;
    }
    child.wait_with_output().await.map_err(failed)
}

/// What the command printed: its stderr, or its stdout if that is empty.
pub(crate) fn output_message(output: &Output) -> Option<String> {
    [&output.stderr, &output.stdout]
        .map(|printed| String::from_utf8_lossy(printed).trim().to_string())
        .into_iter()
        .find(|message| !message.is_empty())
}

/// `Err` with what the command printed if it failed.
pub(crate) fn expect_success(output: &Output, subcommand: &str) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    Err(output_message(output)
        .unwrap_or_else(|| format!("{CTRMML_CMD_NAME} {subcommand} failed: {}", output.status)))
}

/// The pinned release from the cache, downloading it first if needed. A
/// failed download falls back to the newest cached release.
fn download_ctrmml_cmd() -> Result<PathBuf, String> {
    let base = dirs::cache_dir()
        .unwrap_or_else(env::temp_dir)
        .join(CTRMML_CMD_NAME);
    let bin_name = format!("{CTRMML_CMD_NAME}{}", env::consts::EXE_SUFFIX);
    let bin_path = base
        .join(format!("{CTRMML_CMD_NAME}-{CTRMML_CMD_VERSION}"))
        .join(&bin_name);
    if bin_path.is_file() {
        return Ok(bin_path);
    }

    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    let asset_name = format!(
        "{CTRMML_CMD_NAME}-{}-{}-{arch}.{}",
        CTRMML_CMD_VERSION.trim_start_matches('v'),
        env::consts::OS,
        if cfg!(windows) { "zip" } else { "tar.gz" }
    );
    let result = fetch(&asset_name)
        .map_err(|e| format!("failed to download {asset_name}: {e}"))
        .and_then(|archive| {
            install(&archive, &bin_path).map_err(|e| format!("failed to install {asset_name}: {e}"))
        });
    match result {
        Ok(()) => Ok(bin_path),
        Err(err) => newest_cached_binary(&base, &bin_name).ok_or(err),
    }
}

#[allow(deprecated)] // `ring` builds for every release target without extra tools.
fn fetch(asset_name: &str) -> Result<Vec<u8>, ureq::Error> {
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .user_agent("ctrmml-lsp")
        .tls_config(tls)
        .timeout_connect(Some(DOWNLOAD_TIMEOUT))
        .timeout_per_read(Some(DOWNLOAD_TIMEOUT))
        .build()
        .new_agent()
        .get(format!(
            "https://github.com/{CTRMML_CMD_REPO}/releases/download/{CTRMML_CMD_VERSION}/{asset_name}"
        ))
        .call()?
        .body_mut()
        .with_config()
        .read_to_vec()
}

/// Unpack the binary of a release archive to `bin_path`. It appears there
/// complete, so other runs never see a partial install.
fn install(archive: &[u8], bin_path: &Path) -> io::Result<()> {
    let dir = bin_path.parent().unwrap_or(Path::new(""));
    let bin_name = bin_path.file_name().unwrap_or_default();
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    unpack(archive, bin_name.as_ref(), file.as_file_mut())?;
    #[cfg(unix)]
    file.as_file()
        .set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    file.persist(bin_path)?;
    Ok(())
}

#[cfg(windows)]
fn unpack(archive: &[u8], bin_name: &Path, out: &mut fs::File) -> io::Result<u64> {
    let mut archive = zip::ZipArchive::new(io::Cursor::new(archive))?;
    let mut entry = archive.by_name(&bin_name.to_string_lossy())?;
    io::copy(&mut entry, out)
}

#[cfg(not(windows))]
fn unpack(archive: &[u8], bin_name: &Path, out: &mut fs::File) -> io::Result<u64> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.path()? == bin_name {
            return io::copy(&mut entry, out);
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

/// The most recently installed cached release, any version.
fn newest_cached_binary(base: &Path, bin_name: &str) -> Option<PathBuf> {
    fs::read_dir(base)
        .ok()?
        .flatten()
        // v0.9.0 and older leave `.install-*` when interrupted.
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path().join(bin_name))
        .filter(|candidate| candidate.is_file())
        .max_by_key(|candidate| {
            fs::metadata(candidate)
                .and_then(|meta| meta.modified())
                .unwrap_or(UNIX_EPOCH)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn archive(name: &str) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .expect("start zip entry");
        writer.write_all(b"bin").expect("write zip entry");
        writer.finish().expect("finish zip").into_inner()
    }

    #[cfg(not(windows))]
    fn archive(name: &str) -> Vec<u8> {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut writer = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        writer
            .append_data(&mut header, name, &b"bin"[..])
            .expect("write tar entry");
        let gzip = writer.into_inner().expect("finish tar");
        gzip.finish().expect("finish gzip")
    }

    #[test]
    fn install_puts_only_a_complete_binary_into_place() {
        let base = tempfile::tempdir().expect("temp dir");
        let bin_path = base.path().join("ctrmml-cmd-v0").join("ctrmml-cmd");

        let unfinished = base.path().join(".install-1");
        fs::create_dir(&unfinished).expect("staging dir");
        fs::write(unfinished.join("ctrmml-cmd"), b"b").expect("partial binary");
        assert!(install(&archive("README"), &bin_path).is_err());
        assert_eq!(newest_cached_binary(base.path(), "ctrmml-cmd"), None);

        install(&archive("ctrmml-cmd"), &bin_path).expect("install");
        assert_eq!(fs::read(&bin_path).expect("installed file"), b"bin");
        assert_eq!(
            newest_cached_binary(base.path(), "ctrmml-cmd"),
            Some(bin_path.clone())
        );
        let files = fs::read_dir(bin_path.parent().expect("parent")).expect("read dir");
        assert_eq!(files.count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&bin_path)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }
    }

    #[tokio::test]
    async fn a_configured_path_is_the_only_one_tried() {
        let dir = tempfile::tempdir().expect("temp dir");
        let missing = dir.path().join("ctrmml-cmd").to_string_lossy().into_owned();
        let error = resolve_command_path(Some(missing.clone()))
            .await
            .expect_err("nothing is there");
        assert!(error.contains(&missing), "{error}");
    }
}

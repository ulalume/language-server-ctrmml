use std::path::PathBuf;

use crate::backend::Backend;
use crate::ctrmml_cmd::{expect_success, run_ctrmml_cmd};
use crate::utils::uri_to_path;

impl Backend {
    /// Export the document next to its file as `format`, `vgm` or `wav`.
    pub(crate) async fn run_export(&self, uri: &str, format: &str) -> Result<PathBuf, String> {
        let path = uri_to_path(uri).ok_or("invalid file uri")?;
        let out_path = path.with_extension(format);
        let cmd_path = self.command_path().await?;
        let text = self.require_text(uri).await?;
        let output = run_ctrmml_cmd(&cmd_path, "export", Some(&text), |cmd| {
            cmd.args(["--stdin", "--path"]).arg(&path);
            cmd.arg(format!("--{format}")).arg("--out").arg(&out_path);
        })
        .await?;
        expect_success(&output, "export")?;
        Ok(out_path)
    }
}

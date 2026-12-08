use std::{fs, io::Write, path::Path, process::Command};

use super::{Plugin, cache_file, error, verify};
use bumpthis_core::Diagnostic;

impl Plugin {
    /// Install this platform's download atomically, or check a repository plugin in place.
    pub fn install(&self, name: &str, root: &Path) -> Result<(), Diagnostic> {
        self.validate(name)?;
        let Some(download) = self.download(name)? else {
            return self.verified_bytes(name, root, None).map(drop);
        };
        let file = cache_file(name, &download.sha256)?;
        if let Ok(bytes) = fs::read(&file)
            && verify(name, &download.sha256, &bytes).is_ok()
        {
            return Ok(());
        }
        let output = Command::new("curl")
            .args([
                "--disable",
                "--silent",
                "--fail",
                "--globoff",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-time",
                "120",
                "--max-filesize",
                "67108864",
                "--url",
                &download.url,
            ])
            .output()
            .map_err(|e| error(name, format!("cannot start curl: {e}")))?;
        if !output.status.success() {
            return Err(error(
                name,
                format!("HTTPS download failed ({})", output.status),
            ));
        }
        verify(name, &download.sha256, &output.stdout)?;
        let directory = file.parent().expect("cache file has parent");
        fs::create_dir_all(directory).map_err(|e| error(name, e))?;
        let mut staging = tempfile::NamedTempFile::new_in(directory).map_err(|e| error(name, e))?;
        staging
            .write_all(&output.stdout)
            .map_err(|e| error(name, e))?;
        staging.persist(file).map_err(|e| error(name, e))?;
        Ok(())
    }
}

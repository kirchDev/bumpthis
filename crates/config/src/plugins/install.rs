use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
};

use super::{Plugin, error, files, verify};
use bumpthis_core::Diagnostic;

impl Plugin {
    /// Install this platform's download atomically, or check a repository plugin in place.
    pub fn install(&self, name: &str, root: &Path) -> Result<(), Diagnostic> {
        self.validate(name)?;
        let Some(download) = self.download(name)? else {
            return self.verified_bytes(name, root, None).map(drop);
        };
        let limit = self.kind.size_limit();
        match files::read_cached(&download.sha256, limit) {
            Ok(bytes) if verify(name, &download.sha256, &bytes).is_ok() => return Ok(()),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(error(name, e)),
        }
        let mut curl = Command::new("curl")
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
                &limit.to_string(),
                "--url",
                &download.url,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| error(name, format!("cannot start curl: {e}")))?;
        let stream = curl.stdout.take().expect("piped curl output");
        let bytes = files::read_bounded(stream, limit);
        if bytes.is_err() {
            let _ = curl.kill();
        }
        let status = curl.wait().map_err(|e| error(name, e))?;
        let bytes = bytes.map_err(|e| error(name, e))?;
        if !status.success() {
            return Err(error(name, format!("HTTPS download failed ({status})")));
        }
        verify(name, &download.sha256, &bytes)?;
        let directory = files::cache_dir(true).map_err(|e| error(name, e))?;
        let mut staging = cap_tempfile::TempFile::new(&directory).map_err(|e| error(name, e))?;
        #[cfg(unix)]
        {
            use cap_std::fs::{Permissions, PermissionsExt};
            staging
                .as_file()
                .set_permissions(Permissions::from_mode(0o600))
                .map_err(|e| error(name, e))?;
        }
        staging.write_all(&bytes).map_err(|e| error(name, e))?;
        staging
            .replace(download.sha256.to_ascii_lowercase())
            .map_err(|e| error(name, e))?;
        Ok(())
    }
}

use super::{Diagnostic, Package, invalid};
use bumpthis_config::plugins::Plugin;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type Files = BTreeMap<String, String>;

pub(super) struct Program {
    pub name: String,
    config: Plugin,
    root: PathBuf,
    revision: String,
}

#[derive(Deserialize)]
struct Answer<T> {
    protocol: u32,
    output: T,
}

impl Program {
    pub fn new(name: &str, config: &Plugin, root: &Path, revision: &str) -> Self {
        Self {
            name: name.into(),
            config: config.clone(),
            root: root.into(),
            revision: revision.into(),
        }
    }

    fn error(&self, detail: &str) -> Diagnostic {
        invalid(format!("Registry plugin '{}': {detail}", self.name))
    }

    fn call<T: DeserializeOwned>(
        &self,
        pkg: &Package,
        action: &str,
        fields: Value,
    ) -> Result<T, Diagnostic> {
        let bytes = self
            .config
            .verified_bytes(&self.name, &self.root, Some(&self.revision))?;
        let private =
            private_dir().map_err(|_| self.error("cannot create private program directory"))?;
        let executable = private.path().join(if cfg!(windows) {
            "program.exe"
        } else {
            "program"
        });
        fs::write(&executable, bytes).map_err(|_| self.error("cannot stage verified program"))?;
        let path = env::var_os("PATH").unwrap_or_default();
        let mut command = if let Some(interpreter) = &self.config.interpreter {
            let interpreter = resolve_interpreter(interpreter, &path)
                .ok_or_else(|| self.error("cannot locate configured interpreter on PATH"))?;
            let mut command = Command::new(interpreter);
            command.arg(&executable);
            command
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))
                    .map_err(|_| self.error("cannot make verified program executable"))?;
            }
            Command::new(&executable)
        };
        let mut input = fields;
        input["action"] = json!(action);
        input["name"] = json!(pkg.name);
        input["version"] = json!(pkg.main_version.as_str());
        if let Some(version) = &pkg.target_version {
            input["targetVersion"] = json!(version);
        }
        let mut stdin = tempfile::tempfile_in(private.path())
            .map_err(|_| self.error("cannot stage request"))?;
        stdin
            .write_all(&serde_json::to_vec(&json!({"protocol":1, "input":input})).unwrap())
            .and_then(|_| stdin.rewind())
            .map_err(|_| self.error("cannot write request"))?;
        let failed = || self.error(&format!("{action} failed"));
        let mut child = command
            .current_dir(private.path())
            .env_clear()
            .env("PATH", path)
            .envs(
                self.config
                    .env
                    .iter()
                    .filter_map(|k| env::var_os(k).map(|v| (k, v))),
            )
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| failed())?;
        let mut response = Vec::new();
        const LIMIT: usize = 1024 * 1024;
        let read = child
            .stdout
            .take()
            .unwrap()
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut response);
        if read.is_err() || response.len() > LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(self.error("cannot read response within 1 MiB"));
        }
        if !child.wait().map_err(|_| failed())?.success() {
            return Err(failed());
        }
        let answer: Answer<T> =
            serde_json::from_slice(&response).map_err(|_| self.error("invalid JSON response"))?;
        if answer.protocol != 1 {
            return Err(self.error("unsupported protocol version"));
        }
        Ok(answer.output)
    }

    fn files(&self, pkg: &Package, action: &str, fields: Value) -> Result<Files, Diagnostic> {
        let mut files: Files = self.call(pkg, action, fields)?;
        for (name, hash) in &mut files {
            if name.is_empty()
                || name.starts_with(['.', '-'])
                || name.contains(['/', '\\', ':'])
                || name.chars().any(char::is_control)
                || hash.len() != 64
                || !hash.bytes().all(|c| c.is_ascii_hexdigit())
            {
                return Err(self.error("invalid artifact name or SHA-256"));
            }
            hash.make_ascii_lowercase();
        }
        Ok(files)
    }

    pub fn lookup(&self, pkg: &Package) -> Result<Files, Diagnostic> {
        self.files(pkg, "lookup", json!({}))
    }

    pub fn publish(&self, pkg: &Package, dir: &Path, create: bool) -> Result<(), Diagnostic> {
        let artifacts =
            private_dir().map_err(|_| self.error("cannot create private artifact directory"))?;
        let expected = self.files(
            pkg,
            "build",
            json!({"project":dir, "artifacts": artifacts.path()}),
        )?;
        if expected.is_empty() {
            return Err(self.error("build returned no files"));
        }
        for (name, hash) in &expected {
            let file = artifacts.path().join(name);
            if !fs::symlink_metadata(&file).is_ok_and(|meta| meta.is_file()) {
                return Err(self.error("build manifest must name staged regular files"));
            }
            let actual = bumpthis_forge::artifact_sha256(&file)
                .map_err(|_| self.error("cannot hash staged file"))?;
            if actual != *hash {
                return Err(self.error("staged file differs from build checksum"));
            }
        }
        let checked_lookup = || {
            let stored = self.lookup(pkg)?;
            if expected
                .iter()
                .any(|(name, hash)| stored.get(name).is_some_and(|existing| existing != hash))
            {
                return Err(
                    self.error("registry artifact checksum conflicts with the release package")
                );
            }
            Ok(stored)
        };
        let mut stored = checked_lookup()?;
        for name in expected.keys() {
            if stored.contains_key(name) {
                continue;
            }
            if !create {
                return Err(self.error("published file missing"));
            }
            let reply: Value =
                self.call(pkg, "upload", json!({"file":artifacts.path().join(name)}))?;
            let failed = match &reply {
                Value::Null => false,
                Value::String(status) if status == "failed" => true,
                _ => return Err(self.error("invalid upload response")),
            };
            stored = checked_lookup()?;
            if !stored.contains_key(name) {
                if failed {
                    return Err(self.error("upload failed"));
                }
                return Err(self.error("uploaded file missing"));
            }
        }
        if !expected.keys().all(|name| stored.contains_key(name)) {
            return Err(self.error("published file missing"));
        }
        Ok(())
    }
}

fn private_dir() -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("bumpthis-registry-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}

// Resolve a bare interpreter only against absolute PATH entries, including on Windows.
fn resolve_interpreter(name: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    let file = Path::new(name);
    if file.is_absolute() {
        return file.is_file().then(|| file.to_owned());
    }
    if file.file_name()? != name {
        return None;
    }
    env::split_paths(path)
        .filter(|p| p.is_absolute())
        .find_map(|dir| {
            let mut file = dir.join(name);
            if cfg!(windows) && file.extension().is_none() {
                file.set_extension("exe");
            }
            file.is_file().then_some(file)
        })
}

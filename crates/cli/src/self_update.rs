//! Only the signed standalone installer grants ownership to the shared updater.
use std::{
    env, fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use bumpthis_core::Diagnostic;
use serde_json::json;
use zunder::update::{
    BuildIdentity, Client, Error, Installation, Notice, Ownership, Product, Response, Transport,
    Update, Version,
};

const PUBLIC_KEY: &str = "RWSD3KKqqDkXY5xlHAwSmqpbb2i6uz4SViHFV8F7APM9pUofES0KaFmq";
const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(clap::Args)]
pub struct Args {
    /// Compare versions without installing. Exit 1 if a newer release exists.
    #[arg(long)]
    check: bool,
}

fn product() -> Result<Product, Error> {
    let target = match (env::consts::OS, env::consts::ARCH) {
        ("linux", "x86_64") => "x86_64-unknown-linux-musl",
        ("linux", "aarch64") => "aarch64-unknown-linux-musl",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        _ => return Err(Error::Unsupported),
    };
    Product::new("kirchDev/bumpthis", "bumpthis", target, "bumpthis-v")
}

/// Use a single credential-free request. Zunder owns all redirect decisions.
struct Curl;
impl Transport for Curl {
    type Body = fs::File;
    fn get(&mut self, url: &str, deadline: Instant) -> Result<Response<Self::Body>, Error> {
        let file = tempfile::NamedTempFile::new().map_err(|_| Error::NotStarted)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.as_millis() == 0 {
            return Err(Error::NotStarted);
        }
        let result = Command::new("curl")
            .args([
                "-q",
                "--proto",
                "=https",
                "--globoff",
                "--silent",
                "--max-filesize",
                "67108864",
                "--max-time",
            ])
            .arg(format!("{:.3}", remaining.as_secs_f64()))
            .arg("--output")
            .arg(file.path())
            .args(["--write-out", "%{http_code}:%{redirect_url}", "--url", url])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| Error::NotStarted)?;
        if Instant::now() >= deadline || result.status.code() == Some(28) {
            return Err(Error::Timeout);
        }
        if !result.status.success() {
            return Err(Error::Transport);
        }
        let (status, next) = std::str::from_utf8(&result.stdout)
            .ok()
            .and_then(|s| s.split_once(':'))
            .ok_or(Error::Transport)?;
        match status {
            "200" => {
                let body = file.reopen()?;
                let length = Some(body.metadata()?.len());
                Ok(Response::Ok { body, length })
            }
            "301" | "302" | "303" | "307" | "308" => Ok(Response::Redirect(next.to_owned())),
            _ => Err(Error::Transport),
        }
    }
}

/// The installer already downloaded the selected files. Reuse exactly the
/// same signature, checksum and archive checks as a later network update.
struct LocalAssets<'a>(&'a Path);
impl Transport for LocalAssets<'_> {
    type Body = fs::File;
    fn get(&mut self, url: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
        let name = url.rsplit('/').next().ok_or(Error::InvalidIdentity)?;
        if !matches!(
            Path::new(name).components().collect::<Vec<_>>().as_slice(),
            [std::path::Component::Normal(_)]
        ) {
            return Err(Error::InvalidIdentity);
        }
        let path = self.0.join(name);
        if !path.symlink_metadata()?.is_file() {
            return Err(Error::Untrusted);
        }
        let body = fs::File::open(path)?;
        let length = Some(body.metadata()?.len());
        Ok(Response::Ok { body, length })
    }
}

fn verified_receipt(assets: &Path, dir: &Path) -> Result<Vec<u8>, Error> {
    let product = product()?;
    let build = BuildIdentity::release(CURRENT, option_env!("BUMPTHIS_RELEASE_VERSION"))
        .map_err(|_| Error::InvalidIdentity)?;
    let verified =
        Client::new(&product, LocalAssets(assets)).download(build.version(), PUBLIC_KEY)?;
    if verified.executable() != fs::read(env::current_exe()?)? {
        return Err(Error::Untrusted);
    }
    verified.receipt(dir)
}

pub fn receipt(assets: &Path, dir: &Path) -> Result<(), Diagnostic> {
    use std::io::Write;
    let bytes = verified_receipt(assets, dir).map_err(diagnostic)?;
    io::stdout()
        .write_all(&bytes)
        .map_err(|e| diagnostic(Error::Io(e)))
}

fn ownership(dir: &Path) -> Ownership {
    if dir.components().any(|c| {
        let name = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        matches!(
            name.as_str(),
            "cellar"
                | ".cargo"
                | "node_modules"
                | ".pnpm"
                | "_npx"
                | "shims"
                | "scoop"
                | "mise"
                | "nix"
        )
    }) {
        return Ownership::Managed;
    }
    for key in [
        "CARGO_HOME",
        "CARGO_INSTALL_ROOT",
        "HOMEBREW_PREFIX",
        "npm_config_prefix",
        "MISE_DATA_DIR",
        "SCOOP",
    ] {
        if let Some(prefix) = env::var_os(key).filter(|s| !s.is_empty()) {
            let prefix = PathBuf::from(prefix);
            if dir.starts_with(&prefix) {
                return Ownership::Managed;
            }
            match prefix.canonicalize() {
                Ok(root) if dir.starts_with(&root) => return Ownership::Managed,
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Ownership::Unknown,
                _ => {}
            }
        }
    }
    if let Some(root) = dir.parent() {
        for marker in [".crates.toml", ".crates2.json"] {
            match root.join(marker).try_exists() {
                Ok(false) => {}
                Ok(true) => return Ownership::Managed,
                Err(_) => return Ownership::Unknown,
            }
        }
    }
    Ownership::Unmanaged
}

fn install(client: &mut Client<'_, impl Transport>) -> Result<Update, Error> {
    let exe = env::current_exe()?.canonicalize()?;
    let dir = exe.parent().ok_or(Error::Ownership)?;
    if ownership(dir) != Ownership::Unmanaged {
        return Err(Error::Ownership);
    }
    let build = BuildIdentity::release(CURRENT, option_env!("BUMPTHIS_RELEASE_VERSION"))
        .map_err(|_| Error::Ownership)?;
    let installation = Installation::new(dir, build, &fs::read(&exe)?)?;
    client.self_update(&installation, PUBLIC_KEY, || ownership(dir))
}

fn diagnostic(error: Error) -> Diagnostic {
    let (code, hint) = match &error {
        Error::Ownership | Error::Untrusted | Error::InvalidIdentity => (
            "update.ownership",
            "Use the package manager that installed bumpthis or reinstall with the verified standalone installer.",
        ),
        Error::Busy => (
            "update.busy",
            "Wait for the other update to finish and retry.",
        ),
        Error::RepairRequired(_) => (
            "update.repair",
            "Preserve the recovery files and inspect the installation before retrying.",
        ),
        Error::Signature(_) | Error::Checksum | Error::Archive => (
            "update.verification",
            "Use an official signed release and retry.",
        ),
        _ => (
            "update.failed",
            "Check curl, your connection and the installation directory, then retry.",
        ),
    };
    Diagnostic::new(code, error.to_string(), hint)
}

fn perform(check: bool, json: bool) -> Result<ExitCode, Error> {
    let product = product()?;
    let mut client = Client::new(&product, Curl);
    let mut exit = ExitCode::SUCCESS;
    let mut data = json!({"currentVersion":CURRENT});
    let message = if check {
        let latest = client.latest()?;
        let current: Version = CURRENT.parse().map_err(|_| Error::InvalidIdentity)?;
        let newer = latest > current;
        data["latestVersion"] = json!(latest.to_string());
        data["updateAvailable"] = json!(newer);
        if newer {
            exit = ExitCode::from(1);
            format!("bumpthis {latest} is available")
        } else {
            format!("bumpthis {CURRENT} is up to date")
        }
    } else {
        let (state, message) = match install(&mut client)? {
            Update::Current => ("current", "bumpthis is up to date"),
            Update::Updated => (
                "updated",
                "Updated bumpthis. Restart to use the new version.",
            ),
            Update::Restored => (
                "restored",
                "Restored bumpthis. Restart before retrying the update.",
            ),
            Update::Completed => ("completed", "Finished the previous bumpthis update."),
        };
        data["status"] = json!(state);
        message.to_owned()
    };
    if json {
        crate::output::success("self-update", data);
    } else {
        println!("{message}");
    }
    Ok(exit)
}

pub fn run(args: Args, json: bool) -> Result<ExitCode, Diagnostic> {
    perform(args.check, json).map_err(diagnostic)
}

fn enabled(key: &str) -> bool {
    env::var_os(key).is_some_and(|v| !v.is_empty() && v != "0" && v != "false")
}

fn cache_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| env::var_os("HOME").map(|v| PathBuf::from(v).join(".cache")))
    }?;
    if !base.is_absolute() {
        return None;
    }
    let path = base.join("bumpthis");
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(&path).ok()?;
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_dir() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return None;
        }
    }
    Some(path)
}

/// Called after successful, interactive online operations only.
pub fn notice() {
    let context = Notice {
        human: true,
        offline: false,
        stdout_tty: io::stdout().is_terminal(),
        stderr_tty: io::stderr().is_terminal(),
        ci: ["CI", "GITHUB_ACTIONS", "GITLAB_CI", "BUILDKITE", "TF_BUILD"]
            .into_iter()
            .any(enabled),
        opt_out: enabled("BUMPTHIS_NO_UPDATE_CHECK"),
    };
    if context.ci || context.opt_out || !context.stdout_tty || !context.stderr_tty {
        return;
    }
    let (Ok(product), Ok(version), Some(cache), Ok(now)) = (
        product(),
        CURRENT.parse::<Version>(),
        cache_dir(),
        SystemTime::now().duration_since(UNIX_EPOCH),
    ) else {
        return;
    };
    Client::new(&product, Curl).notice(&cache, now.as_secs(), context, &version, io::stderr());
}

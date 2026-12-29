use super::Repo;
#[cfg(unix)]
use super::support::executable as script;
use std::fs;

pub fn executable(repo: &Repo, name: &str, body: &str) {
    let bin = repo.0.join("bin");
    #[cfg(windows)]
    let name = if matches!(name, "npm" | "pnpm") {
        let launcher = format!("@\"%~dp0{name}-fixture.exe\" %*\r\n");
        fs::write(bin.join(format!("{name}.cmd")), launcher).unwrap();
        &format!("{name}-fixture")
    } else {
        name
    };
    let path = bin.join(name);
    #[cfg(windows)]
    {
        fs::write(&path, body).unwrap();
        install_launcher(&path);
    }
    #[cfg(unix)]
    script::write(&path, body);
}

pub fn release_api(repo: &Repo) {
    // The worker switches fixtures on the next call. Notification tests also
    // run this file directly after replacing the curl launcher.
    let script = repo.0.join("bin/forge-curl");
    if !script.is_file() {
        fs::write(script, include_str!("../fixtures/release-curl.py")).unwrap();
    }
}

// Keep one interpreter per repository across preparation and publication,
// with fresh script globals and streams per call.
fn start_worker(repo: &Repo) {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    let bin = repo.0.join("bin");
    let mut child = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .args([
            "-c",
            include_str!("../fixtures/forge-worker.py"),
            include_str!("../fixtures/release-pr-curl.py"),
        ])
        .current_dir(&repo.0)
        .env("PYTHONUTF8", "1")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let output = child.stdout.take().unwrap();
    repo.1.set(child).unwrap();
    let address = BufReader::new(output)
        .lines()
        .next()
        .expect("forge worker failed to start")
        .unwrap();
    fs::write(bin.join("curl.ipc"), address).unwrap();
    install_launcher(&bin.join("curl"));
}

fn install_launcher(script: &std::path::Path) {
    use std::{process::Command, sync::OnceLock};
    static LAUNCHER: OnceLock<std::path::PathBuf> = OnceLock::new();
    let launcher = LAUNCHER.get_or_init(|| {
        let exe = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "{}-launcher{}",
            env!("CARGO_CRATE_NAME"),
            std::env::consts::EXE_SUFFIX
        ));
        let source = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/forge-launcher.rs"
        );
        let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join(format!("git{}", std::env::consts::EXE_SUFFIX)))
            .find(|exe| exe.is_file())
            .expect("Git on PATH");
        assert!(
            Command::new("rustc")
                .env("FIXTURE_REAL_GIT", real_git)
                .arg(source)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        exe
    });
    let exe = script.with_extension(std::env::consts::EXE_EXTENSION);
    // Another test may fork while this process has the copy open for writing. The child then
    // holds it open and Linux refuses to run it (ETXTBSY), so a separate process writes it.
    #[cfg(unix)]
    assert!(
        Command::new("cp")
            .arg(launcher)
            .arg(exe)
            .status()
            .unwrap()
            .success()
    );
    #[cfg(windows)]
    fs::copy(launcher, exe).unwrap();
}

pub fn cli(_repo: &Repo) -> std::process::Command {
    #[cfg(windows)]
    {
        // Windows searches the application's directory before System32 (which ships curl).
        std::process::Command::new(_repo.0.join("bin/bumpthis.exe"))
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new(env!("CARGO_BIN_EXE_bumpthis"))
    }
}

pub fn mock_forge(repo: &Repo) -> std::ffi::OsString {
    fs::create_dir(repo.0.join("bin")).unwrap();
    #[cfg(windows)]
    fs::copy(
        env!("CARGO_BIN_EXE_bumpthis"),
        repo.0.join("bin/bumpthis.exe"),
    )
    .unwrap();
    install_launcher(&repo.0.join("bin/git"));
    start_worker(repo);
    let mut paths = vec![repo.0.join("bin")];
    let path = std::env::var_os("PATH").unwrap();
    #[cfg(windows)]
    {
        // Release hooks in these fixtures use the shell shipped with Git for Windows.
        let shell_dir = std::env::split_paths(&path)
            .filter(|dir| dir.join("git.exe").is_file())
            .map(|dir| dir.join("../usr/bin"))
            .find(|dir| dir.join("sh.exe").is_file())
            .expect("Git for Windows shell");
        paths.push(shell_dir);
    }
    paths.extend(std::env::split_paths(&path));
    std::env::join_paths(paths).unwrap()
}

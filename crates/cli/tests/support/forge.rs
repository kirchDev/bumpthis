use super::Repo;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub fn executable(repo: &Repo, name: &str, body: &str) {
    let bin = repo.0.join("bin");
    #[cfg(windows)]
    let name = if name == "npm" {
        fs::write(bin.join("npm.cmd"), "@\"%~dp0npm-fixture.exe\" %*\r\n").unwrap();
        "npm-fixture"
    } else {
        name
    };
    let path = bin.join(name);
    fs::write(&path, body).unwrap();
    #[cfg(windows)]
    install_launcher(&path);
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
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
    executable(repo, "curl", include_str!("../fixtures/release-pr-curl.sh"));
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

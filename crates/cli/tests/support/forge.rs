use super::Repo;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub fn executable(repo: &Repo, name: &str, body: &str) {
    let path = repo.0.join("bin").join(name);
    fs::write(&path, body).unwrap();
    #[cfg(windows)]
    if name == "npm" {
        fs::write(
            path.with_extension("cmd"),
            "@echo off\r\npython \"%~dp0npm\" %*\r\n",
        )
        .unwrap();
    } else {
        install_launcher(&path);
    }
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(windows)]
fn install_launcher(script: &std::path::Path) {
    use std::{process::Command, sync::OnceLock};
    static LAUNCHER: OnceLock<Vec<u8>> = OnceLock::new();
    let bytes = LAUNCHER.get_or_init(|| {
        let exe = script.with_file_name("launcher.exe");
        let source = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/windows-launcher.rs"
        );
        assert!(
            Command::new("rustc")
                .arg(source)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        fs::read(exe).unwrap()
    });
    fs::write(script.with_extension("exe"), bytes).unwrap();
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
    executable(
        repo,
        "git",
        r#"#!/bin/sh
root=${0%/bin/git}
export GIT_ALLOW_PROTOCOL=file
if command -v cygpath >/dev/null 2>&1; then
  root=$(cygpath -au "$root")
  export PATH=${PATH#*"$root/bin":}
  root=$(cygpath -am "$root")
  export MSYS2_ARG_CONV_EXCL='*'
else
  export PATH=${PATH#*:}
fi
case " $* " in
  *" fetch "*) echo fetch >> "$root/fetches" ;;
  *" push "*)
    if [ -f "$root/racing-head" ]; then
      git -C "$root" update-ref refs/heads/bumpthis/release/main "$(cat "$root/racing-head")"
      mv "$root/racing-head" "$root/raced"
      git -C "$root" -c user.name=Tester -c user.email=test@example.invalid commit --allow-empty -qm "feat: racing change"
    fi ;;
esac
exec git -c "url.$root.insteadOf=https://github.com/org/repo.git" -c "url.$root.insteadOf=https://bitbucket.org/org/repo.git" -c "url.$root.insteadOf=https://gitlab.com/org/repo.git" -c "url.$root.insteadOf=https://codeberg.org/org/repo.git" "$@"
"#,
    );
    executable(repo, "curl", include_str!("../fixtures/release-pr-curl.sh"));
    std::env::join_paths(
        std::iter::once(repo.0.join("bin"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap()
}

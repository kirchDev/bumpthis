use super::Repo;
use std::{fs, os::unix::fs::PermissionsExt};

pub fn executable(repo: &Repo, name: &str, body: &str) {
    let path = repo.0.join("bin").join(name);
    fs::write(&path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn mock_forge(repo: &Repo) -> std::ffi::OsString {
    fs::create_dir(repo.0.join("bin")).unwrap();
    executable(
        repo,
        "git",
        r#"#!/bin/sh
root=${0%/bin/git}
export GIT_ALLOW_PROTOCOL=file
export PATH=${PATH#*:}
case " $* " in
  *" fetch "*) echo fetch >> "$root/fetches" ;;
  *" push "*)
    if [ -f "$root/racing-head" ]; then
      git -C "$root" update-ref refs/heads/bumpthis/release/main "$(cat "$root/racing-head")"
      mv "$root/racing-head" "$root/raced"
      git -C "$root" -c user.name=Tester -c user.email=test@example.invalid commit --allow-empty -qm "feat: racing change"
    fi ;;
esac
exec git -c "url.file://$root.insteadOf=https://github.com/org/repo.git" -c "url.file://$root.insteadOf=https://bitbucket.org/org/repo.git" -c "url.file://$root.insteadOf=https://gitlab.com/org/repo.git" -c "url.file://$root.insteadOf=https://codeberg.org/org/repo.git" "$@"
"#,
    );
    executable(repo, "curl", include_str!("../fixtures/release-pr-curl.sh"));
    std::env::join_paths(
        std::iter::once(repo.0.join("bin"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap()
}

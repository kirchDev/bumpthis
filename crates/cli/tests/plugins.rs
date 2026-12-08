mod support;

use std::fs;
use support::Repo;

const PIN: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

#[test]
fn offline_inspection_reports_missing_and_changed_local_files() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        format!("[plugins.rules]\nkind='commit-rules'\npath='rules.wasm'\nsha256='{PIN}'"),
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("feat: start");
    let missing = repo.run("plugin", &["list"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stdout).contains("bumpthis plugin install"));
    fs::write(repo.0.join("rules.wasm"), "changed").unwrap();
    let doctor = repo.run("doctor", &["--json"]);
    assert!(
        String::from_utf8_lossy(&doctor.stdout).contains("SHA-256 mismatch"),
        "{doctor:?}"
    );
    fs::write(repo.0.join("rules.wasm"), "abc").unwrap();
    assert!(repo.run("plugin", &["list"]).status.success());
}

#[cfg(target_os = "linux")]
#[test]
fn install_publishes_only_verified_downloads_and_list_stays_offline() {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"),format!("[plugins.packages]\nkind='registry'\ninterpreter='python3'\nurl='https://example.invalid/program'\nsha256='{PIN}'")).unwrap();
    let bin = repo.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let fake = bin.join("curl");
    fs::write(&fake, "#!/bin/sh\ncase \" $* \" in *' --proto =https --proto-redir =https '*) cat \"$DOWNLOAD\";; *) exit 1;; esac\n").unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let cache = repo.0.join("cache");
    let content = repo.0.join("download");
    let cmd = |action| {
        Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .env("XDG_CACHE_HOME", &cache)
            .env("DOWNLOAD", &content)
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .args(["plugin", action])
            .output()
            .unwrap()
    };
    fs::File::create(&content)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    let oversized = cmd("install");
    assert!(
        String::from_utf8_lossy(&oversized.stderr).contains("size limit"),
        "{oversized:?}"
    );
    assert!(!cache.exists());
    fs::write(&content, "changed").unwrap();
    assert!(!cmd("install").status.success());
    assert!(!cache.exists());
    fs::write(&content, "abc").unwrap();
    assert_eq!(cmd("list").status.code(), Some(1));
    assert!(cmd("install").status.success());
    let file = cache.join("bumpthis/plugins").join(PIN);
    assert_eq!(fs::read(&file).unwrap(), b"abc");
    fs::write(file, b"tampered").unwrap();
    assert_eq!(cmd("list").status.code(), Some(1));
}

#[cfg(target_os = "linux")]
#[test]
fn offline_and_install_reject_a_linked_cache_entry() {
    use std::{os::unix::fs::symlink, process::Command};
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"),format!("[plugins.packages]\nkind='registry'\nurl='https://example.invalid/program'\nsha256='{PIN}'")).unwrap();
    let cache = repo.0.join("cache");
    let directory = cache.join("bumpthis/plugins");
    fs::create_dir_all(&directory).unwrap();
    let outside = repo.0.join("program");
    fs::write(&outside, b"abc").unwrap();
    symlink(outside, directory.join(PIN)).unwrap();
    for action in ["list", "install"] {
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .env("XDG_CACHE_HOME", &cache)
            .args(["plugin", action])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{action} accepted a cache link");
    }
}

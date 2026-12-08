mod support;
use support::Repo;

#[test]
fn no_pending_release_succeeds_without_registry_or_remote() {
    let repo = Repo::new();
    repo.commit("chore: initialize");
    repo.git(&["tag", "v1.0.0"]);
    let out = repo.run("publish-preview", &["nightly"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("No release pending."));
}

#[cfg(unix)]
#[test]
fn preview_packages_use_channel_tags_and_retry_in_dependency_order() {
    use serde_json::{Value, json};
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};
    let repo = Repo::new();
    let remote = Repo::new();
    repo.git(&["remote", "add", "origin", remote.0.to_str().unwrap()]);
    fs::write(repo.0.join("bumpthis.toml"), "publish = { app = 'npm', lib = 'npm' }\ncomponents.app.path = 'app'\ncomponents.lib.path = 'lib'\n").unwrap();
    for name in ["app", "lib"] {
        fs::create_dir(repo.0.join(name)).unwrap();
        let mut package = json!({"name":name,"version":"0.0.0","publishConfig":{"registry":"https://registry.invalid/"}});
        if name == "app" {
            package["dependencies"] = json!({"lib":"workspace:*"});
        }
        fs::write(repo.0.join(name).join("package.json"), package.to_string()).unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("feat: introduce app and library");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let bin = repo.0.join("bin");
    fs::create_dir(&bin).unwrap();
    fs::write(bin.join("npm"), include_str!("fixtures/registry-npm.py")).unwrap();
    fs::set_permissions(bin.join("npm"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(repo.0.join("preview-source"), &head).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let run = |channel| {
        Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .env("PATH", &path)
            .args(["publish-preview", channel, "--date", "2026-03-08"])
            .output()
            .unwrap()
    };
    let stable = || {
        ["next", "changelog"].map(|command| {
            let out = repo.run(command, &["--component", "lib"]);
            assert!(out.status.success(), "{out:?}");
            out.stdout
        })
    };
    let before = stable();
    for (channel, version) in [
        ("snapshot", format!("0.1.0-snapshot.g{head}")),
        ("nightly", "0.1.0-nightly.20260308.1".into()),
    ] {
        let out = run(channel);
        assert!(out.status.success(), "{out:?}");
        let record: Value =
            serde_json::from_slice(&fs::read(repo.0.join(format!("npm-app-{version}"))).unwrap())
                .unwrap();
        assert_eq!(record["dependencies"]["lib"], version);
        assert!(run(channel).status.success());
        if channel == "snapshot" {
            assert!(remote.git(&["tag"]).is_empty());
        } else {
            assert_eq!(remote.git(&["rev-parse", &format!("lib-v{version}")]), head);
        }
    }
    assert_eq!(
        fs::read_to_string(repo.0.join("uploads")).unwrap(),
        "lib\napp\nlib\napp\n"
    );
    repo.git(&["fetch", "--tags", "origin"]);
    assert_eq!(stable(), before);
    fs::write(repo.0.join("lib/change"), "fix").unwrap();
    repo.git(&["add", "lib/change"]);
    repo.commit("fix: another change");
    let later = repo.git(&["rev-parse", "HEAD"]);
    fs::write(repo.0.join("preview-source"), &later).unwrap();
    // Simulate a delayed job whose npm upload is still missing after a later job finished.
    fs::write(
        repo.0.join("tag-lib-snapshot"),
        format!("0.1.0-snapshot.g{}", "a".repeat(40)),
    )
    .unwrap();
    let stale = run("snapshot");
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("newer or unrelated"));
    // The local checkout has not fetched the competing reservation.
    remote.git(&["tag", "lib-v0.1.0-nightly.20260308.2", &head]);
    let conflict = run("nightly");
    assert!(!conflict.status.success());
    assert!(
        String::from_utf8_lossy(&conflict.stderr).contains("reserve nightly tags"),
        "{conflict:?}"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("uploads")).unwrap(),
        "lib\napp\nlib\napp\n"
    );
    assert_eq!(repo.git(&["diff", "HEAD"]), "");
}

#[test]
#[cfg(unix)]
fn cargo_snapshot_rebuilds_the_same_crate_on_retry() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};
    let repo = Repo::new();
    fs::create_dir(repo.0.join("src")).unwrap();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "publish = { '.' = 'crates-io' }\n",
    )
    .unwrap();
    fs::write(
        repo.0.join("Cargo.toml"),
        "[package]\nname='fixture-crate'\nversion='0.0.0'\nedition='2024'\n",
    )
    .unwrap();
    fs::write(repo.0.join("src/lib.rs"), "pub const VALUE: u8 = 44;\n").unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: introduce fixture");
    let version = format!("0.1.0-snapshot.g{}", repo.git(&["rev-parse", "HEAD"]));
    fs::write(repo.0.join("preview-version"), &version).unwrap();
    let bin = repo.0.join("bin");
    fs::create_dir(&bin).unwrap();
    for (name, script) in [
        ("cargo", include_str!("fixtures/registry-cargo.py")),
        ("curl", include_str!("fixtures/release-curl.py")),
    ] {
        let path = bin.join(name);
        fs::write(&path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    for _ in 0..2 {
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .env("PATH", &path)
            .args(["publish-preview", "snapshot"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    assert_eq!(
        fs::read_to_string(repo.0.join("crate-uploads")).unwrap(),
        format!("fixture-crate-{version}.crate\n")
    );
}

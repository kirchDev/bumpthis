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
    use std::{fs, process::Command};
    let repo = Repo::new();
    let remote = Repo::new();
    repo.git(&["remote", "add", "origin", remote.0.to_str().unwrap()]);
    fs::write(repo.0.join("bumpthis.toml"), "npm-pack = 'npm'\npublish = { app = 'npm', lib = 'npm' }\ncomponents.app.path = 'app'\ncomponents.lib.path = 'lib'\n").unwrap();
    fs::write(repo.0.join("package.json"), r#"{"private":true}"#).unwrap();
    fs::write(
        repo.0.join(".npmrc"),
        "@example:registry=https://registry.invalid/\n",
    )
    .unwrap();
    fs::write(
        repo.0.join("pnpm-workspace.yaml"),
        "packages: [app, lib, build-config]\n",
    )
    .unwrap();
    fs::create_dir(repo.0.join("build-config")).unwrap();
    fs::write(
        repo.0.join("build-config/package.json"),
        r#"{"name":"@example/build-config","private":true,"version":"0.0.0"}"#,
    )
    .unwrap();
    for name in ["app", "lib"] {
        fs::create_dir(repo.0.join(name)).unwrap();
        let mut package = json!({"name":name,"version":"0.0.0","publishConfig":{"registry":"https://registry.invalid/"}});
        if name == "app" {
            package.as_object_mut().unwrap().remove("publishConfig");
            package["name"] = json!("@example/app");
            package["dependencies"] = json!({"lib":"workspace:*"});
            package["devDependencies"] = json!({"@example/build-config":"workspace:*"});
        }
        fs::write(repo.0.join(name).join("package.json"), package.to_string()).unwrap();
    }
    fs::write(
        repo.0.join("pnpm-lock.yaml"),
        include_str!("fixtures/preview/pnpm-lock.yaml"),
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: introduce app and library");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let bin = repo.0.join("bin");
    fs::create_dir(&bin).unwrap();
    support::executable::write(&bin.join("npm"), include_str!("fixtures/registry-npm.py"));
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
        let record: Value = serde_json::from_slice(
            &fs::read(repo.0.join(format!("npm-@example-app-{version}"))).unwrap(),
        )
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
        "lib\n@example/app\nlib\n@example/app\n"
    );
    repo.git(&["fetch", "--tags", "origin"]);
    assert_eq!(stable(), before);
    fs::write(repo.0.join("lib/change"), "fix").unwrap();
    repo.git(&["add", "lib/change"]);
    repo.commit("fix: another change");
    let later = repo.git(&["rev-parse", "HEAD"]);
    fs::write(repo.0.join("preview-source"), &later).unwrap();
    fs::write(repo.0.join("npm-12"), "").unwrap();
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
        "lib\n@example/app\nlib\n@example/app\n"
    );
    assert_eq!(repo.git(&["diff", "HEAD"]), "");

    for name in ["lib", "app"] {
        let path = repo.0.join(name).join("package.json");
        let mut package: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        package["version"] = json!("1.0.0");
        fs::write(path, package.to_string()).unwrap();
    }
    repo.git(&["add", "app/package.json", "lib/package.json"]);
    repo.commit("chore: release 1.0.0");
    for name in ["lib", "app"] {
        repo.git(&["tag", &format!("{name}-v1.0.0")]);
    }
    fs::write(repo.0.join("app/feature"), "fix").unwrap();
    repo.git(&["add", "app/feature"]);
    repo.commit("fix: change app only");
    let app_head = repo.git(&["rev-parse", "HEAD"]);
    fs::write(repo.0.join("preview-source"), &app_head).unwrap();
    let out = run("snapshot");
    assert!(out.status.success(), "{out:?}");
    let record: Value = serde_json::from_slice(
        &fs::read(
            repo.0
                .join(format!("npm-@example-app-1.0.1-snapshot.g{app_head}")),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(record["dependencies"]["lib"], "1.0.0");
    assert_eq!(
        record["devDependencies"]["@example/build-config"],
        "workspace:*"
    );
    let consumer = Repo::new();
    fs::write(consumer.0.join("package.json"), r#"{"private":true}"#).unwrap();
    let npm = |dir: &std::path::Path, args: &[&str]| {
        let out = Command::new("npm")
            .current_dir(dir)
            .env("npm_config_cache", consumer.0.join(".git/cache"))
            // Keep npm from hanging on exit (nodejs/node#64274).
            .env("NODE_OPTIONS", "--jitless")
            .args(args)
            .args([
                "--offline",
                "--ignore-scripts",
                "--no-audit",
                "--workspaces=false",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    npm(
        &repo.0.join("lib"),
        &[
            "pack",
            ".",
            "--pack-destination",
            consumer.0.to_str().unwrap(),
        ],
    );
    let archive = repo
        .0
        .join(format!("example-app-1.0.1-snapshot.g{app_head}.tgz"));
    npm(
        &consumer.0,
        &["install", "./lib-1.0.0.tgz", archive.to_str().unwrap()],
    );
    assert!(
        consumer
            .0
            .join("node_modules/@example/app/package.json")
            .is_file()
    );
    assert!(
        !consumer
            .0
            .join("node_modules/@example/build-config")
            .exists()
    );
}

#[cfg(unix)]
#[test]
fn pnpm_snapshot_runs_the_command_and_publishes_the_built_package() {
    use serde_json::{Value, json};
    use std::{fs, process::Command};
    let repo = Repo::new();
    let remote = Repo::new();
    repo.git(&["remote", "add", "origin", remote.0.to_str().unwrap()]);
    fs::write(
        repo.0.join("bumpthis.toml"),
        r#"publish = { app = "npm", lib = "npm" }
components.app.path = "app"
components.lib.path = "lib"
[release-commands.before-publication]
argv = ["sh", "prepare.sh"]
env = ["HOME", "STATE"]
"#,
    )
    .unwrap();
    fs::write(
        repo.0.join("prepare.sh"),
        r#"set -eu
printf '%s\n' "$BUMPTHIS_RELEASE_VERSIONS" >> "$STATE/prepared"
pnpm install --frozen-lockfile --offline
"#,
    )
    .unwrap();
    fs::write(
        repo.0.join("pnpm-workspace.yaml"),
        "packages: [app, lib, tools]\n",
    )
    .unwrap();
    let publish = json!({"registry":"https://registry.invalid/"});
    for manifest in [
        json!({"name":"lib","version":"0.0.0","publishConfig":publish}),
        json!({"name":"tools","version":"0.0.0","private":true}),
        json!({
            "name":"app","version":"0.0.0","publishConfig":publish,"files":["dist"],
            "scripts":{"prepack":"mkdir -p dist && echo built > dist/index.js"},
            "dependencies":{"lib":"workspace:^"},
            "devDependencies":{"tools":"workspace:*"}
        }),
    ] {
        let dir = repo.0.join(manifest["name"].as_str().unwrap());
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    }
    let lock = Command::new("pnpm")
        .current_dir(&repo.0)
        .args(["install", "--lockfile-only", "--offline"])
        .output()
        .unwrap();
    assert!(lock.status.success(), "{lock:?}");
    repo.git(&["add", "."]);
    repo.commit("feat: introduce app and library");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let bin = repo.0.join("bin");
    fs::create_dir(&bin).unwrap();
    support::executable::write(&bin.join("npm"), include_str!("fixtures/registry-npm.py"));
    fs::write(repo.0.join("preview-source"), &head).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let version = format!("0.1.0-snapshot.g{head}");
    for _ in 0..2 {
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .env("PATH", &path)
            .env("STATE", &repo.0)
            .args(["publish-preview", "snapshot"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    assert_eq!(
        fs::read_to_string(repo.0.join("uploads")).unwrap(),
        "lib\napp\n"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("tag-app-snapshot")).unwrap(),
        version
    );
    let prepared = fs::read_to_string(repo.0.join("prepared")).unwrap();
    assert_eq!(prepared.lines().count(), 2);
    for line in prepared.lines() {
        assert_eq!(
            serde_json::from_str::<Value>(line).unwrap(),
            json!({"app":version,"lib":version})
        );
    }
    let record: Value =
        serde_json::from_slice(&fs::read(repo.0.join(format!("npm-app-{version}"))).unwrap())
            .unwrap();
    assert_eq!(record["dependencies"]["lib"], version);
    let built = Command::new("tar")
        .args([
            "-xzOf",
            &format!("app-{version}.tgz"),
            "package/dist/index.js",
        ])
        .current_dir(&repo.0)
        .output()
        .unwrap();
    assert_eq!(built.stdout, b"built\n", "{built:?}");
}

#[test]
#[cfg(unix)]
fn cargo_snapshot_rebuilds_the_same_crate_on_retry() {
    use std::{fs, process::Command};
    let repo = Repo::new();
    fs::create_dir_all(repo.0.join("lib/src")).unwrap();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "components.lib.path = 'lib'\npublish.lib = 'crates-io'\n",
    )
    .unwrap();
    fs::write(
        repo.0.join("Cargo.toml"),
        "[workspace]\nmembers=['lib']\nresolver='3'\n[workspace.package]\nversion='0.0.0'\n",
    )
    .unwrap();
    fs::write(
        repo.0.join("lib/Cargo.toml"),
        "[package]\nname='fixture-crate'\nversion.workspace=true\nedition='2024'\n",
    )
    .unwrap();
    fs::write(repo.0.join("lib/src/lib.rs"), "pub const VALUE: u8 = 44;\n").unwrap();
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
        support::executable::write(&path, script);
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

#[test]
fn preview_enforces_the_source_maintenance_line_before_reserving_tags() {
    let repo = Repo::init(&["-b", "main"]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[maintenance-branches]\nmain = '[1.0.0, 2.0.0)'\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.0.0"]);
    repo.commit("feat!: replace api");
    for extra in [vec![], vec!["--branch", "main"]] {
        if !extra.is_empty() {
            repo.git(&["checkout", "--detach"]);
        }
        let mut args = vec!["nightly", "--json"];
        args.extend(extra);
        let out = repo.run("publish-preview", &args);
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["error"]["code"], "release.out_of_line", "{out:?}");
    }
}

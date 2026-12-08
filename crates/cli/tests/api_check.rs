mod support;

use serde_json::Value;
use support::Repo;

#[test]
fn first_release_reports_the_missing_baseline_only_on_request() {
    let repo = Repo::new();
    repo.commit("fix: first change");
    for (args, checked) in [
        (vec!["--json"], false),
        (vec!["--check-api", "--json"], true),
    ] {
        let out = repo.run("next", &args);
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let data = &doc["data"];
        assert_eq!(data["nextVersion"], "0.1.0");
        if checked {
            assert_eq!(data["apiCheck"]["status"], "unavailable");
            assert!(
                data["apiCheck"]["diagnostic"]["suggestion"]
                    .as_str()
                    .unwrap()
                    .contains("tag")
            );
        } else {
            assert!(data.get("apiCheck").is_none());
        }
    }
}

#[cfg(unix)]
#[test]
fn compares_committed_component_apis_and_only_warns_above_the_claim() {
    use std::{env, fs, os::unix::fs::PermissionsExt, process::Command};

    let removed = "pub fn new() {}";
    let additive = "pub fn old() {}\npub fn new() {}";
    let compatible = "pub fn old() {} // compatible";
    for (tag, message, config, api, warning) in [
        (
            "v1.2.3",
            "fix: change API",
            "",
            removed,
            Some(("patch", "major")),
        ),
        (
            "v0.2.3",
            "fix: change API",
            "",
            removed,
            Some(("patch", "minor")),
        ),
        (
            "v0.2.3",
            "fix: change API",
            "breaking-as-minor-before-one = false",
            removed,
            Some(("patch", "major")),
        ),
        ("v0.2.3", "feat: change API", "", removed, None),
        (
            "v1.2.3",
            "chore: change API",
            "",
            removed,
            Some(("none", "major")),
        ),
        (
            "v1.2.3",
            "fix: add API",
            "",
            additive,
            Some(("patch", "minor")),
        ),
        (
            "v0.2.3",
            "fix: add API",
            "feature-as-patch-before-one = true",
            additive,
            None,
        ),
        ("v1.2.3", "fix: internals", "", compatible, None),
    ] {
        let repo = Repo::new();
        let package = repo.0.join("crates/lib");
        fs::create_dir_all(package.join("src")).unwrap();
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("{config}\n[components.example]\npath='crates/lib'"),
        )
        .unwrap();
        fs::write(
            package.join("Cargo.toml"),
            "[package]\nname='sample'\nversion='1.0.0'\n",
        )
        .unwrap();
        let lib = package.join("src/lib.rs");
        fs::write(&lib, "pub fn old() {}\n").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: first API");
        repo.git(&["tag", &format!("example-{tag}")]);
        fs::write(&lib, api).unwrap();
        repo.git(&["add", "."]);
        repo.commit(message);
        repo.git(&["tag", "v9.0.0"]);
        fs::write(&lib, "pub fn dirty() {}\n").unwrap();

        // Stand in for the optional executable, at its process boundary.
        // Match a removed function in the two selected manifests' source trees.
        let checker = repo.0.join("cargo-semver-checks");
        fs::write(
            &checker,
            r#"#!/bin/sh
set -eu
[ "$1" = semver-checks ]
while [ "$#" -gt 1 ]; do
  shift
  case "$1" in
    --manifest-path) shift; current=${1%/Cargo.toml} ;;
    --baseline-root) shift; baseline=$1 ;;
    --release-type) shift; threshold=$1 ;;
  esac
done
[ "$CARGO_NET_OFFLINE" = true ]
[ -z "${GH_TOKEN:-}" ]
grep -qx 'pub fn old() {}' "$baseline/src/lib.rs"
case "$(cat "$current/src/lib.rs")" in
  'pub fn new() {}') exit 100 ;;
  'pub fn old() {} // compatible') exit 0 ;;
  'pub fn old() {}
pub fn new() {}') [ "$threshold" = minor ] && exit 0; exit 100 ;;
  *) exit 101 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(checker, fs::Permissions::from_mode(0o755)).unwrap();
        let path = env::join_paths(
            std::iter::once(repo.0.clone()).chain(env::split_paths(&env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let plain = repo.run("next", &["--json"]);
        let plain: Value = serde_json::from_slice(&plain.stdout).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&package)
            .args(["next", "--json", "--check-api"])
            .env("PATH", path)
            .env("GH_TOKEN", "test-token")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let mut doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let check = doc["data"]
            .as_object_mut()
            .unwrap()
            .remove("apiCheck")
            .unwrap();
        assert_eq!(doc, plain);
        if let Some((claimed, detected)) = warning {
            assert_eq!(check["status"], "warning", "{check}");
            assert_eq!(check["claimed"], claimed);
            assert_eq!(check["detected"], detected);
        } else {
            assert_eq!(check["status"], "ok", "{check}");
        }
        assert_eq!(fs::read_to_string(lib).unwrap(), "pub fn dirty() {}\n");
    }
}

#[cfg(unix)]
#[test]
fn unavailable_checker_preserves_prediction_and_explains_the_fix() {
    use std::{
        env, fs,
        os::unix::fs::{PermissionsExt, symlink},
        process::Command,
    };
    for (case, expected, cause) in [
        (
            "missing executable",
            "api.checker_unavailable",
            "cargo-semver-checks",
        ),
        ("build error", "api.checker_failed", "cannot build sample"),
        ("new library", "api.missing_manifest", "baseline"),
    ] {
        let repo = Repo::new();
        let manifest = repo.0.join("Cargo.toml");
        if case != "new library" {
            fs::write(&manifest, "[package]\nname='sample'\nversion='1.0.0'").unwrap();
            repo.git(&["add", "."]);
        }
        repo.commit("chore: base");
        repo.git(&["tag", "v1.0.0"]);
        fs::write(&manifest, "[package]\nname='sample'\nversion='1.0.1'").unwrap();
        repo.git(&["add", "."]);
        repo.commit("fix: change");
        let bin = repo.0.join("bin");
        fs::create_dir(&bin).unwrap();
        let git = env::split_paths(&env::var_os("PATH").unwrap())
            .map(|p| p.join("git"))
            .find(|p| p.is_file())
            .unwrap();
        symlink(git, bin.join("git")).unwrap();
        if case == "build error" {
            let checker = bin.join("cargo-semver-checks");
            fs::write(
                &checker,
                "#!/bin/sh\necho 'error: cannot build sample' >&2\nexit 101\n",
            )
            .unwrap();
            fs::set_permissions(checker, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args(["next", "--check-api", "--json"])
            .env("PATH", &bin)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let data = &doc["data"];
        assert_eq!(data["nextVersion"], "1.0.1");
        assert_eq!(data["apiCheck"]["status"], "unavailable");
        let reason = &data["apiCheck"]["diagnostic"];
        assert_eq!(reason["code"], expected, "{reason}");
        assert!(reason["message"].as_str().unwrap().contains(cause));
        assert!(!reason["suggestion"].as_str().unwrap().is_empty());
    }
}

#[cfg(unix)]
#[test]
fn api_check_uses_the_selected_components_release_rules_and_predicted_bump() {
    use serde_json::json;
    use std::{env, fs, os::unix::fs::PermissionsExt, process::Command};

    for (file, config, baseline, bump, expected) in [
        (
            "bumpthis.toml",
            "[linked-groups]\nsuite=['lib','other']\n[components.lib]\n[components.other]",
            "1.2.3",
            "major",
            json!({"status":"ok"}),
        ),
        (
            "release-please-config.json",
            r#"{"release-type":"simple","bump-minor-pre-major":true,"packages":{"lib":{"component":"lib","bump-minor-pre-major":false},"other":{"component":"other"}}}"#,
            "0.2.3",
            "patch",
            json!({"status":"warning","claimed":"patch","detected":"major"}),
        ),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join(file), config).unwrap();
        fs::create_dir_all(repo.0.join("lib/src")).unwrap();
        fs::create_dir(repo.0.join("other")).unwrap();
        fs::write(
            repo.0.join("lib/Cargo.toml"),
            "[package]\nname='lib'\nversion='0.2.3'",
        )
        .unwrap();
        fs::write(repo.0.join("lib/src/lib.rs"), "pub fn old() {}").unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        for name in ["lib", "other"] {
            repo.git(&["tag", &format!("{name}-v{baseline}")]);
        }
        fs::write(repo.0.join("lib/src/lib.rs"), "").unwrap();
        repo.git(&["add", "lib"]);
        repo.commit("fix: adjust API");
        fs::write(repo.0.join("other/change"), "change").unwrap();
        repo.git(&["add", "other"]);
        repo.commit("feat!: replace sibling API");

        let checker = repo.0.join("cargo-semver-checks");
        fs::write(&checker, "#!/bin/sh\nexit 100\n").unwrap();
        fs::set_permissions(checker, fs::Permissions::from_mode(0o755)).unwrap();
        let path = env::join_paths(
            std::iter::once(repo.0.clone()).chain(env::split_paths(&env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args(["next", "--component", "lib", "--json", "--check-api"])
            .env("PATH", path)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["data"]["bump"], bump);
        assert_eq!(doc["data"]["apiCheck"], expected);
    }
}

#[cfg(unix)]
#[test]
fn api_minimum_precedes_dependents_and_shared_versions() {
    use std::{env, fs, os::unix::fs::PermissionsExt, process::Command};

    let repo = Repo::new();
    let config = "bump-dependents=true\n[version-families]\nsuite=['lib','app']\n[components.app]\n[components.lib]\napi-minimum=true\n";
    fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
    fs::create_dir_all(repo.0.join("lib/src")).unwrap();
    fs::create_dir_all(repo.0.join("app/src")).unwrap();
    fs::write(
        repo.0.join("lib/Cargo.toml"),
        "[package]\nname='lib'\nversion='1.0.0'",
    )
    .unwrap();
    fs::write(
        repo.0.join("lib/src/lib.rs"),
        r#"include!("../../api.rs");"#,
    )
    .unwrap();
    fs::write(repo.0.join("api.rs"), "pub fn old() {}\npub fn shared() {}").unwrap();
    fs::write(
        repo.0.join("app/Cargo.toml"),
        "[package]\nname='app'\nversion='1.0.0'\n[dependencies]\nlib={path='../lib',version='1'}",
    )
    .unwrap();
    fs::write(repo.0.join("app/src/main.rs"), "fn main() {}").unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for name in ["app", "lib"] {
        repo.git(&["tag", &format!("{name}-v1.0.0")]);
    }
    fs::write(repo.0.join("api.rs"), "pub fn shared() {}").unwrap();
    repo.git(&["add", "api.rs"]);
    repo.commit("chore: remove function");
    let checker = repo.0.join("cargo-semver-checks");
    fs::write(&checker, "#!/bin/sh\nexit 100\n").unwrap();
    fs::set_permissions(checker, fs::Permissions::from_mode(0o755)).unwrap();
    let path = env::join_paths(
        std::iter::once(repo.0.clone()).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args(args)
            .arg("--json")
            .env("PATH", &path)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    assert_eq!(
        run(&["next", "--component", "lib"])["data"]["pending"],
        false
    );
    let list = run(&["components", "--check-api"]);
    for i in [0, 1] {
        assert_eq!(
            list["data"]["components"][i]["nextVersion"], "2.0.0",
            "{list}"
        );
    }
    let explain = run(&["explain", "--component", "lib", "--check-api"]);
    assert_eq!(explain["data"]["apiCheck"]["required"], "major");
    let candidate = || {
        run(&[
            "next",
            "--component",
            "lib",
            "--check-api",
            "--prerelease",
            "rc",
        ])["data"]["nextVersion"]
            .clone()
    };
    assert_eq!(candidate(), "2.0.0-rc.1");
    repo.git(&["tag", "lib-v2.0.0-rc.1"]);
    assert_eq!(candidate(), "2.0.0-rc.1");
    fs::write(repo.0.join("api.rs"), "").unwrap();
    repo.git(&["add", "api.rs"]);
    repo.commit("chore: remove remaining shared function");
    assert_eq!(candidate(), "2.0.0-rc.2");
    let line = run(&[
        "next",
        "--component",
        "lib",
        "--check-api",
        "--line",
        "[1.0.0, 2.0.0)",
    ]);
    assert_eq!(line["error"]["code"], "release.out_of_line", "{line}");
    fs::write(
        repo.0.join("bumpthis.toml"),
        format!("{config}release-as='1.1.0'\n"),
    )
    .unwrap();
    let forced = run(&["next", "--component", "lib", "--check-api"]);
    assert_eq!(
        forced["error"]["code"], "api.override_below_minimum",
        "{forced}"
    );
    fs::write(
        repo.0.join("bumpthis.toml"),
        format!("{config}version-scheme='calver'\n"),
    )
    .unwrap();
    assert_eq!(
        run(&["next", "--component", "lib"])["error"]["code"],
        "config.invalid_setting"
    );
}

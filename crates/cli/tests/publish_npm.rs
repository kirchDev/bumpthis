#![cfg(unix)]

use serde_json::{Value, json};
use std::{env, fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
use tempfile::tempdir;

fn archive(root: &Path, manifest: Value) {
    fs::create_dir_all(root.join("package")).unwrap();
    fs::write(root.join("package/package.json"), manifest.to_string()).unwrap();
    assert!(
        Command::new("tar")
            .current_dir(root)
            .args(["--format=pax", "-czf", "built package.tgz", "package"])
            .status()
            .unwrap()
            .success()
    );
}

fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bumpthis"));
    cmd.current_dir(root)
        .env_remove("ACTIONS_ID_TOKEN_REQUEST_TOKEN")
        .env(
            "PATH",
            env::join_paths(
                std::iter::once(root.to_owned())
                    .chain(env::split_paths(&env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        )
        .args(["publish", "npm", "--json"]);
    cmd
}

fn npm(root: &Path, script: &str) {
    let file = root.join("npm");
    fs::write(&file, format!("#!/bin/sh\nset -eu\n{script}")).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn archive_preview_is_local_and_needs_no_repository_or_npm() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    archive(
        root,
        json!({"name":"@demo/tool","version":"2.1.0-rc.1","publishConfig":{"tag":"next"}}),
    );
    npm(root, "touch \"$(dirname \"$0\")/called\"; exit 1");
    for extra in [&[][..], &["--dry-run"]] {
        let output = cli(root)
            .arg("built package.tgz")
            .args(extra)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let doc: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(doc["data"]["published"], false);
        assert_eq!(doc["data"]["name"], "@demo/tool");
        assert_eq!(doc["data"]["tag"], "latest");
    }
    assert!(!root.join("called").exists());
}

#[test]
fn archive_listing_accepts_utf8_names_but_rejects_literal_backslashes() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    // Reproduce BSD tar's PAX conversion failure on GNU tar runners too.
    let tar = root.join("tar");
    fs::write(
        &tar,
        r#"#!/bin/sh
test "$LC_ALL" != C || exit 1
PATH=${PATH#*:}
exec tar "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(tar, fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(root.join("package/docs")).unwrap();
    fs::write(root.join("package/docs/Übersicht.md"), "docs").unwrap();
    for valid in [true, false] {
        if !valid {
            fs::write(root.join(r"package/docs/\303.md"), "backslash").unwrap();
        }
        archive(root, json!({"name":"tool","version":"1.0.0"}));
        for locale in ["C", "C.UTF-8"] {
            let out = cli(root)
                .env("LC_ALL", locale)
                .arg("built package.tgz")
                .output()
                .unwrap();
            assert_eq!(out.status.success(), valid, "{locale}: {out:?}");
        }
    }
}

#[test]
fn rejects_bad_inputs_before_publishing() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    npm(root, "touch \"$(dirname \"$0\")/called\"; exit 1");
    fs::write(root.join("broken.tgz"), "bad").unwrap();
    for args in [
        vec!["broken.tgz"],
        vec!["."],
        vec!["https://example.org/a.tgz"],
        vec!["broken.tgz", "--dry-run", "--write"],
    ] {
        assert!(!cli(root).args(args).output().unwrap().status.success());
    }
    for bad in [
        json!({"private":true}),
        json!({"tag":"latest","publishConfig":{"tag":"lts"}}),
        json!({"name":"../tool"}),
        json!({"version":"1.0.0-01"}),
        json!({"publishConfig":{"registry":"https://example.org"}}),
        json!({"publishConfig":{"@demo:registry":"https://example.org"}}),
        json!({"publishConfig":{"access":"restricted"}}),
    ] {
        let mut pkg = json!({"name":"@demo/tool","version":"1.0.0"});
        pkg.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        archive(root, pkg);
        assert!(
            !cli(root)
                .arg("built package.tgz")
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    archive(root, json!({"name":"tool","version":"1.0.0"}));
    for tag in ["v1", "x", "1.2.3", "next tag", "a/b", "--force"] {
        assert!(
            !cli(root)
                .arg("built package.tgz")
                .arg(format!("--tag={tag}"))
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert!(
        !cli(root)
            .args(["built package.tgz", "--write"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!root.join("called").exists());
}

#[test]
fn write_uses_the_staged_archive_and_only_trusted_publishing() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    archive(root, json!({"name":"@demo/tool","version":"1.0.0"}));
    npm(
        root,
        r#"
root=$(dirname "$0")
test -z "${NPM_TOKEN-}${NODE_AUTH_TOKEN-}${GITHUB_TOKEN-}${npm_config_registry-}"
test "$HOME" = "$PWD"
test ! -e "$NPM_CONFIG_USERCONFIG"
case "$1" in
  --version) test -z "${ACTIONS_ID_TOKEN_REQUEST_TOKEN-}"; echo 11.5.1 ;;
  publish)
    test "$ACTIONS_ID_TOKEN_REQUEST_TOKEN" = test-identity
    cmp ./package.tgz "$root/built package.tgz"
    printf '%s\n' "$@" > "$root/args"
    echo "$ACTIONS_ID_TOKEN_REQUEST_TOKEN" >&2
    echo "$ACTIONS_ID_TOKEN_REQUEST_TOKEN"
    if test -e "$root/fail"; then exit 7; fi ;;
  *) exit 1 ;;
esac
"#,
    );
    for success in [true, false] {
        if !success {
            fs::write(root.join("fail"), "").unwrap();
        }
        let output = cli(root)
            .args([
                "built package.tgz",
                "--tag",
                "next",
                "--provenance",
                "--write",
            ])
            .env("NPM_TOKEN", "ignored")
            .env("NODE_AUTH_TOKEN", "ignored")
            .env("GITHUB_TOKEN", "ignored")
            .env("npm_config_registry", "https://example.org")
            .env("GITHUB_ACTIONS", "true")
            .env("ACTIONS_ID_TOKEN_REQUEST_URL", "https://example.org")
            .env("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "test-identity")
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{output:?}");
        assert!(!String::from_utf8_lossy(&output.stdout).contains("test-identity"));
        assert!(output.stderr.is_empty());
        let doc: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(doc["ok"], success);
    }
    let args = fs::read_to_string(root.join("args")).unwrap();
    for arg in [
        "--registry=https://registry.npmjs.org/",
        "--access=public",
        "--tag=next",
        "--provenance",
        "--ignore-scripts",
        "--workspaces=false",
    ] {
        assert!(args.lines().any(|line| line == arg), "{args}");
    }
}

#[test]
fn publish_errors_expose_only_known_stderr_codes_and_safe_hints() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    archive(root, json!({"name":"tool","version":"1.0.0"}));
    npm(
        root,
        r#"
if test "$1" = --version; then echo 11.5.1; exit 0; fi
test "$1" = publish
echo 'npm error code E401'
echo "$ACTIONS_ID_TOKEN_REQUEST_TOKEN"
echo "npm error 403 PUT https://example.org/$ACTIONS_ID_TOKEN_REQUEST_TOKEN" >&2
cat "$(dirname "$0")/stderr" >&2
exit 7
"#,
    );
    for (stderr, code, hint) in [
        ("npm error code E403", "E403", "permissions"),
        ("npm error code E403", "E403", "Allowed actions"),
        (
            "npm ERR! code EPUBLISHCONFLICT",
            "EPUBLISHCONFLICT",
            "new version",
        ),
        ("npm error code ENEEDAUTH", "ENEEDAUTH", "trusted publisher"),
        ("npm error code ETIMEDOUT", "ETIMEDOUT", "network"),
        ("npm error code ESECRET", "", "registry status"),
        ("npm error code E403-secret", "", "registry status"),
        ("npm error code E403 secret", "", "registry status"),
        ("noise npm error code E403", "", "registry status"),
        ("", "", "registry status"),
    ] {
        fs::write(root.join("stderr"), stderr).unwrap();
        let output = cli(root)
            .args(["built package.tgz", "--write"])
            .env("GITHUB_ACTIONS", "true")
            .env("ACTIONS_ID_TOKEN_REQUEST_URL", "https://example.org")
            .env("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "test-identity")
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stderr.is_empty());
        let doc: Value = serde_json::from_slice(&output.stdout).unwrap();
        let error = &doc["error"];
        assert_eq!(error["code"], "publish.npm");
        let suffix = if code.is_empty() {
            String::new()
        } else {
            format!(", {code}")
        };
        assert_eq!(
            error["message"],
            format!("npm publish failed (exit status: 7{suffix}).")
        );
        assert!(
            error["suggestion"].as_str().unwrap().contains(hint),
            "{doc}"
        );
        for hidden in ["test-identity", "https://", "E401", "ESECRET", "secret"] {
            assert!(!doc.to_string().contains(hidden), "{doc}");
        }
    }
}

#[test]
fn directory_preview_packs_offline_without_scripts_or_identity() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    archive(root, json!({"name":"tool","version":"1.0.0"}));
    npm(
        root,
        r#"
test "$1" = pack
test -z "${ACTIONS_ID_TOKEN_REQUEST_TOKEN-}"
for flag in --offline --ignore-scripts --workspaces=false; do
    printf '%s\n' "$@" | grep -Fx -- "$flag"
done
cp "$(dirname "$0")/built package.tgz" tool-1.0.0.tgz
"#,
    );
    let output = cli(root)
        .arg("package")
        .env("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "ignored")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn rejects_a_second_archive_root_and_old_npm() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"tool","version":"1.0.0"});
    archive(root, pkg.clone());
    fs::create_dir(root.join("other")).unwrap();
    fs::write(root.join("other/package.json"), pkg.to_string()).unwrap();
    assert!(
        Command::new("tar")
            .current_dir(root)
            .args(["-czf", "ambiguous.tgz", "package", "other"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        !cli(root)
            .arg("ambiguous.tgz")
            .output()
            .unwrap()
            .status
            .success()
    );

    npm(root, "test \"$1\" = --version; echo 11.5.0");
    let output = cli(root)
        .args(["built package.tgz", "--write"])
        .env("GITHUB_ACTIONS", "true")
        .env("ACTIONS_ID_TOKEN_REQUEST_URL", "https://example.org")
        .env("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "test-identity")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("11.5.1"));
}

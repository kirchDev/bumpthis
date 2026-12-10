mod support;

use serde_json::Value;
use std::fs;
use support::Repo;

#[test]
fn explain_shows_platform_versions_beside_the_main_candidate() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[version-targets.\".\".oci]\n[version-targets.\".\".apple.mapping]\nrc = 'base'\n",
    )
    .unwrap();
    fs::write(
        repo.0.join("pyproject.toml"),
        "[project]\nname = 'demo'\nversion = '1.3.0'\n",
    )
    .unwrap();
    fs::write(
        repo.0.join("package.json"),
        r#"{"name":"demo","version":"1.3.0"}"#,
    )
    .unwrap();
    fs::write(
        repo.0.join("Cargo.toml"),
        "[package]\nname = 'demo'\nversion = '1.3.0'\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.3.0"]);
    repo.commit("feat: add search");
    let out = repo.run("explain", &["--prerelease", "rc", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let targets = doc["data"]["versionTargets"].as_array().unwrap();
    for (name, value) in [
        ("npm", "1.4.0-rc.1"),
        ("crates-io", "1.4.0-rc.1"),
        ("pypi", "1.4.0rc1"),
        ("apple", "1.4.0"),
        ("oci", "1.4.0-rc.1"),
    ] {
        let target = targets.iter().find(|t| t["target"] == name).unwrap();
        assert_eq!(target["mainVersion"], "1.4.0-rc.1");
        assert_eq!(target["version"], value);
    }
    let npm = targets.iter().find(|t| t["target"] == "npm").unwrap();
    assert!(npm["suggestion"].as_str().unwrap().contains("dist-tag"));
}

#[test]
fn doctor_blocks_a_derived_android_code_that_cannot_advance() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[[version-files]]\npath = 'app.gradle'\nupdater = 'android'\nkey = 'semver'\n",
    )
    .unwrap();
    fs::write(
        repo.0.join("app.gradle"),
        "versionName = '1.3.0'\nversionCode = 2000000\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.3.0"]);
    repo.commit("feat: add search");
    let out = repo.run("doctor", &["--json"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let target = &doc["data"]["versionTargets"][0];
    assert_eq!(target["target"], "android");
    assert_eq!(target["mainVersion"], "1.4.0");
    assert!(
        target["blocker"]["message"]
            .as_str()
            .unwrap()
            .contains("1004000")
    );
    assert!(
        doc["data"]["findings"]
            .as_array()
            .unwrap()
            .contains(&target["blocker"])
    );
}

#[test]
fn update_versions_writes_the_escaped_oci_tag() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[[version-files]]\npath='compose.yml'\nupdater='docker-compose'\nkey='example/widget'\n",
    )
    .unwrap();
    fs::write(
        repo.0.join("compose.yml"),
        "services:\n  web:\n    image: example/widget:1.0.0\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    let out = repo.run("update-versions", &["compose.yml=1.4.0+build", "--json"]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        repo.git(&["show", ":compose.yml"])
            .contains("example/widget:1.4.0_build")
    );
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        doc["data"]["versionTargets"][0]["mainVersion"],
        "1.4.0+build"
    );
    assert_eq!(doc["data"]["versionTargets"][0]["version"], "1.4.0_build");
    assert!(
        doc["data"]["versionTargets"][0]["suggestion"]
            .as_str()
            .unwrap()
            .contains("'1'")
    );
}

#[test]
fn preview_checks_its_snapshot_before_preparing_publication() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[version-targets.\".\".apple]\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: add search");
    let before = repo.git(&["show-ref"]);
    let out = repo.run("publish-preview", &["snapshot", "--json"]);
    assert!(!out.status.success(), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["error"]["code"], "release.version_target");
    assert!(
        doc["error"]["message"]
            .as_str()
            .unwrap()
            .contains("0.1.0-snapshot.g")
    );
    assert_eq!(repo.git(&["show-ref"]), before);
}

#[test]
fn targets_validate_versions_from_each_added_scheme() {
    for (scheme, args, expected) in [
        ("pep440", &["--prerelease", "rc"][..], "0.1.0rc1"),
        ("four-part", &[][..], "0.1.0.1"),
        ("sequential", &[][..], "1"),
    ] {
        let repo = Repo::new();
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!(
                "version-scheme = '{scheme}'\n[version-targets.\".\".pypi]\n[version-targets.\".\".oci]\n[version-targets.\".\".apple]\n[version-targets.\".\".npm]\n[version-targets.\".\".crates-io]\n"
            ),
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: first release");
        let out = repo.run("explain", &[args, &["--json"]].concat());
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["data"]["nextVersion"], expected);
        let rows = doc["data"]["versionTargets"].as_array().unwrap();
        for row in rows {
            assert_eq!(row["mainVersion"], expected);
            match row["target"].as_str().unwrap() {
                "oci" | "pypi" => assert_eq!(row["version"], expected),
                _ => assert_eq!(row["blocker"]["code"], "release.version_target", "{row}"),
            }
        }
        assert_eq!(rows.len(), 5);
    }
}

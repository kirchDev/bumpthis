mod support;

use std::fs;
use support::Repo;

#[path = "support/edition.rs"]
mod edition;
use edition::FILE;

fn repository(config: &str) -> Repo {
    let repo = Repo::new();
    edition::install(&repo, config);
    repo
}

#[test]
fn stages_the_example_plugins_updated_content() {
    let repo = repository(FILE);
    let output = repo.run("update-versions", &["EDITION=2.1.0"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(repo.git(&["show", ":EDITION"]), "edition 2.1.0");
}

#[test]
fn doctor_reads_the_working_copy_through_the_plugin() {
    let repo = repository(FILE);
    repo.git(&["tag", "v1.0.0"]);
    fs::write(repo.0.join("EDITION"), "edition 0.9.9\n").unwrap();
    let output = repo.run("doctor", &["--json"]);
    let report = String::from_utf8(output.stdout).unwrap();
    assert!(report.contains("doctor.version_file_drift"), "{report}");
    assert!(
        report.contains("0.9.9") && report.contains("1.0.0"),
        "{report}"
    );
}

#[test]
fn previews_the_component_file_without_changing_the_index_or_checkout() {
    let repo = repository(&format!("[components.app]\n{FILE}\ncomponent='app'"));
    let output = repo.run(
        "update-versions",
        &["--dry-run", "--component", "app", "EDITION=2.1.0"],
    );
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("EDITION"));
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[test]
fn rejects_builtin_and_plugin_ownership_of_one_file() {
    for config in [
        FILE.replace("EDITION", "package.json"),
        format!("{FILE}\n[[version-files]]\npath='EDITION'\nupdater='plain'"),
    ] {
        let repo = repository(&config);
        let output = repo.run("update-versions", &["EDITION=2.0.0"]);
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("only updater"),
            "{output:?}"
        );
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn rejects_plugin_assignment_to_an_opam_lockfile() {
    let path = "widget.opam.locked";
    let repo = repository(&FILE.replace("EDITION", path));
    fs::write(
        repo.0.join(path),
        "opam-version: \"2.0\"\nversion: \"1.0.0\"\n",
    )
    .unwrap();
    repo.git(&["add", path]);
    repo.commit("chore: track opam lockfile");

    let output = repo.run("update-versions", &["widget.opam.locked=2.0.0"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("only updater"),
        "{output:?}"
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[test]
fn reports_drift_and_stages_an_update_from_a_prerelease() {
    let repo = repository(FILE);
    fs::write(repo.0.join("EDITION"), "edition 2.0.0-beta\n").unwrap();
    repo.git(&["add", "EDITION"]);
    repo.commit("chore: track prerelease");
    repo.git(&["tag", "v2.0.0"]);

    let doctor = repo.run("doctor", &["--json"]);
    let report = String::from_utf8(doctor.stdout).unwrap();
    let update = repo.run("update-versions", &["EDITION=2.0.0"]);
    assert!(
        report.contains("doctor.version_file_drift") && report.contains("2.0.0-beta"),
        "{report}"
    );
    assert!(update.status.success(), "{update:?}");
    assert_eq!(repo.git(&["show", ":EDITION"]), "edition 2.0.0");
}

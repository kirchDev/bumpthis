mod support;

use serde_json::Value;
use std::{fs, path::Path};
use support::Repo;

#[test]
fn agent_skill_examples_match_the_cli_and_json_schema() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/bumpthis/SKILL.md");
    let skill = fs::read_to_string(path).expect("the agent skill ships in the release tree");
    assert!(skill.contains(concat!("CLI major ", env!("CARGO_PKG_VERSION_MAJOR"))));

    let repo = Repo::new();
    repo.commit("chore: begin");
    repo.git(&["tag", "v1.0.0"]);
    repo.commit("fix: restore search");

    for (command, message) in [
        ("next", None),
        ("explain", None),
        ("changelog", None),
        ("lint", Some("fix: restore search")),
        ("doctor", None),
        ("components", None),
    ] {
        let mut args = vec!["--json"];
        let mut example = format!("bumpthis {command} --json");
        if let Some(message) = message {
            args.push(message);
            example.push_str(&format!(" \"{message}\""));
        }
        assert!(skill.contains(&format!("`{example}`")), "missing {example}");
        let out = repo.run(command, &args);
        assert!(out.status.success(), "{example}: {out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["ok"], true);
        assert_eq!(doc["command"], command);
        let major = doc["schemaVersion"].as_u64().unwrap();
        assert!(skill.contains(&format!("schema major {major}")));
    }
}

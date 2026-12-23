mod support;

use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use support::Repo;

fn skill() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/bumpthis/SKILL.md");
    fs::read_to_string(path).expect("the agent skill ships in the release tree")
}

fn document(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|error| panic!("{error}: {out:?}"))
}

fn impact(repo: &Repo, proposal: &str) -> Output {
    impact_with(repo, &["--json"], proposal)
}

fn impact_with(repo: &Repo, args: &[&str], proposal: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .current_dir(&repo.0)
        .arg("impact")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(proposal.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// `api` has a pending fix, `web` is quiet and has a staged change.
fn monorepo() -> Repo {
    let repo = Repo::init(&["-b", "main"]);
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\npath='api'\n[components.web]\npath='web'\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    repo.git(&["tag", "api-v1.2.0"]);
    repo.git(&["tag", "web-v1.0.0"]);
    for (name, file) in [("api", "search.rs"), ("web", "menu.ts")] {
        fs::create_dir(repo.0.join(name)).unwrap();
        fs::write(repo.0.join(name).join(file), "change").unwrap();
    }
    repo.git(&["add", "api"]);
    repo.commit("fix: restore search");
    repo.git(&["add", "web"]);
    repo
}

#[test]
fn agent_skill_examples_match_the_cli_and_json_schema() {
    let skill = skill();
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

#[test]
fn agent_skill_handoff_examples_run_without_side_effects() {
    let skill = skill();
    let repo = monorepo();
    let snapshot = || {
        (
            repo.git(&["show-ref"]),
            repo.git(&["status", "--porcelain"]),
        )
    };
    let before = snapshot();
    let documented = |example: &str| {
        assert!(
            skill.lines().any(|line| line == example),
            "missing {example}"
        );
    };

    let head = repo.git(&["rev-parse", "HEAD"]);
    for (example, expected) in [
        ("git rev-parse HEAD", head.as_str()),
        ("git branch --show-current", "main"),
        ("git status --porcelain", "A  web/menu.ts"),
        (
            "git -c core.quotePath=false diff --cached --name-only --no-renames",
            "web/menu.ts",
        ),
    ] {
        documented(example);
        let args: Vec<_> = example.split(' ').skip(1).collect();
        assert_eq!(repo.git(&args), expected, "{example}");
    }

    let run = |example: &str, command: &str, args: &[&str]| {
        documented(example);
        let out = repo.run(command, args);
        assert!(out.status.success(), "{example}: {out:?}");
        document(&out)["data"].clone()
    };
    let components = run("bumpthis components --json", "components", &["--json"]);
    assert_eq!(components["components"][0]["name"], "api");
    assert_eq!(components["components"][1]["name"], "web");
    let next = run(
        "bumpthis next --component api --json",
        "next",
        &["--component", "api", "--json"],
    );
    assert_eq!(next["pending"], true);
    assert_eq!(next["nextVersion"], "1.2.1");
    let explain = run(
        "bumpthis explain --component api --json",
        "explain",
        &["--component", "api", "--json"],
    );
    assert_eq!(explain["decidingCommit"], head);
    assert_eq!(explain["commits"][0]["id"], head);
    let lint = run(
        "bumpthis lint --component web --json 'feat: add a menu'",
        "lint",
        &["--component", "web", "--json", "feat: add a menu"],
    );
    assert_eq!(lint["valid"], true);
    assert_eq!(lint["bump"], "minor");

    let proposal = r#"{"message": "feat: add a menu", "paths": ["web/menu.ts"]}"#;
    let example = format!("bumpthis impact --json <<'JSON'\n{proposal}\nJSON\n");
    assert!(skill.contains(&example), "missing {example}");
    let out = impact(&repo, proposal);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(document(&out)["command"], "impact");

    assert_eq!(snapshot(), before);
}

#[test]
fn agent_skill_finds_the_paths_of_a_committed_pull_request() {
    let skill = skill();
    let repo = monorepo();
    let base_sha = repo.git(&["rev-parse", "HEAD"]);
    let base = Repo::init(&[]);
    let base_dir = base.0.to_str().unwrap();
    base.git(&["fetch", "-q", repo.0.to_str().unwrap(), "main", "--tags"]);
    base.git(&["checkout", "-q", "--detach", "FETCH_HEAD"]);
    repo.git(&["checkout", "-qb", "feature"]);
    repo.commit("feat: add a menu");
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    let filled = |example: &str| {
        assert!(
            skill.lines().any(|line| line == example),
            "missing {example}"
        );
        example
            .split(' ')
            .skip(1)
            .map(|arg| {
                arg.replace("BASE_DIR", base_dir)
                    .replace("BASE_SHA", &base_sha)
            })
            .collect::<Vec<_>>()
    };
    let git = |example: &str| {
        let args = filled(example);
        repo.git(&args.iter().map(String::as_str).collect::<Vec<_>>())
    };

    // The staged listing misses the change, the comparison with the base finds it.
    let staged = "git -c core.quotePath=false diff --cached --name-only --no-renames";
    assert_eq!(git(staged), "");
    assert_eq!(git("git -C BASE_DIR rev-parse HEAD"), base_sha);
    let paths = git("git -c core.quotePath=false diff --name-only --no-renames BASE_SHA...HEAD");
    assert_eq!(paths, "web/menu.ts");

    let proposal = r#"{"message": "feat: add a menu", "paths": ["web/menu.ts"]}"#;
    let command = "bumpthis impact --path BASE_DIR --json <<'JSON'";
    assert!(skill.contains(&format!("{command}\n{proposal}\nJSON\n")));
    let args = filled(command);
    let args: Vec<_> = args[1..4].iter().map(String::as_str).collect();
    let row = |proposal: &str| {
        let out = impact_with(&repo, &args, proposal);
        assert!(out.status.success(), "{out:?}");
        document(&out)["data"]["components"].clone()
    };
    let components = row(proposal);
    assert_eq!(components[0]["name"], "web");
    assert_eq!(components[0]["beforeNextVersion"], Value::Null);
    assert_eq!(components[0]["afterNextVersion"], "1.1.0");

    // Without paths the CLI succeeds with no rows, so the skill must not read that as no impact.
    let empty = row(r#"{"message": "feat: add a menu", "paths": []}"#);
    assert_eq!(empty, serde_json::json!([]));
    assert!(skill.contains("If you cannot get the paths or the list is empty"));
}

#[test]
fn agent_skill_result_table_matches_the_cli() {
    let skill = skill();
    let repo = monorepo();
    let explained = |text: &str| assert!(skill.contains(text), "missing {text}");

    let quiet = document(&repo.run("next", &["--component", "web", "--json"]));
    assert_eq!(quiet["ok"], true);
    assert_eq!(quiet["data"]["pending"], false);
    assert_eq!(quiet["data"]["nextVersion"], Value::Null);
    explained("`ok: true`, `pending: false`, `nextVersion: null`");

    let row = |message: &str| {
        let out = impact(
            &repo,
            &serde_json::json!({"message": message, "paths": ["web/menu.ts"]}).to_string(),
        );
        assert!(out.status.success(), "{out:?}");
        let components = document(&out)["data"]["components"].clone();
        assert_eq!(components.as_array().unwrap().len(), 1);
        components[0].clone()
    };
    let feature = row("feat: add a menu");
    assert_eq!(feature["name"], "web");
    assert_eq!(feature["beforeNextVersion"], Value::Null);
    assert_eq!(feature["afterNextVersion"], "1.1.0");
    explained("`beforeNextVersion: null` and a string `afterNextVersion`");

    let breaking = row("feat!: replace the menu");
    assert_eq!(breaking["bump"], "major");
    assert_eq!(breaking["afterNextVersion"], "2.0.0");
    explained("`bump: \"major\"` from 1.0.0 on, `minor` by default below 1.0.0");
    let early = Repo::new();
    early.commit("chore: begin");
    early.git(&["tag", "v0.3.0"]);
    let lint = document(&early.run("lint", &["--json", "feat!: replace the menu"]));
    assert_eq!(lint["data"]["bump"], "minor");

    for (command, args) in [
        ("next", &["--json"][..]),
        ("lint", &["--json", "feat: add a menu"]),
    ] {
        let out = repo.run(command, args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        let doc = document(&out);
        assert_eq!(doc["ok"], false);
        assert_eq!(doc["error"]["code"], "cli.component_required");
        assert!(doc.get("data").is_none(), "{doc}");
    }
    explained("`ok: false`, `cli.component_required`, exit code 2");

    let out = repo.run("lint", &["--component", "web", "--json", "add a menu"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let doc = document(&out);
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["data"]["valid"], false);
    let doc = document(&impact(
        &repo,
        r#"{"message": "add a menu", "paths": ["web/menu.ts"]}"#,
    ));
    assert_eq!(doc["ok"], false);
    assert!(doc.get("data").is_none(), "{doc}");
    explained("`lint` gives `valid: false` and exit code 1, `impact` gives `ok: false`");
}

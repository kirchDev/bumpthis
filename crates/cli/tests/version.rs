use std::process::Command;

#[test]
fn prints_the_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .arg("--version")
        .output()
        .expect("the bumpthis binary runs");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).expect("the output is UTF-8"),
        format!("bumpthis {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn json_mode_emits_one_document_for_root_and_clap_completions() {
    for (args, field) in [
        (vec!["--json"], None),
        (vec!["--version", "--json"], Some("version")),
        (vec!["--json", "next", "--help"], Some("help")),
        (vec!["help", "next", "--json"], Some("help")),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let doc: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(doc["ok"], true);
        assert!(doc["data"].is_object());
        if let Some(field) = field {
            assert!(doc["data"][field].is_string());
        }
    }
}

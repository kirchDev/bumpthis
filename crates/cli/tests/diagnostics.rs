use std::process::Command;

#[test]
fn invalid_arguments_name_the_command_and_suggest_help() {
    for argument in ["--unknown", "unknown"] {
        let output = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .arg(argument)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let message = String::from_utf8(output.stderr).unwrap();
        for part in [
            "cli.invalid_arguments",
            argument,
            "command: bumpthis",
            "bumpthis --help",
        ] {
            assert!(message.contains(part), "{message}");
        }
    }
}

#[test]
fn json_mode_emits_one_failure_on_stdout_regardless_of_flag_order() {
    for args in [["--json", "--unknown"], ["--unknown", "--json"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(
            output.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let doc: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(doc["schemaVersion"], 1);
        assert_eq!(doc["command"], "bumpthis");
        assert_eq!(doc["ok"], false);
        assert_eq!(doc["error"]["code"], "cli.invalid_arguments");
        assert_eq!(
            doc["error"]["location"],
            serde_json::json!({"kind":"command","value":"bumpthis"})
        );
        assert!(
            doc["error"]["message"]
                .as_str()
                .unwrap()
                .contains("--unknown")
        );
        assert!(
            doc["error"]["suggestion"]
                .as_str()
                .unwrap()
                .contains("bumpthis --help")
        );
    }
}

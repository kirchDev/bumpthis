use std::process::Command;

#[test]
fn piped_version_is_plain_for_both_flags() {
    for flag in ["--version", "-V"] {
        let output = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .arg(flag)
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env_remove("NO_COLOR")
            .env_remove("CLICOLOR")
            .output()
            .expect("the bumpthis binary runs");

        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            output.stdout,
            format!("bumpthis {}\n", env!("CARGO_PKG_VERSION")).as_bytes()
        );
    }
}

#[test]
fn explicit_version_color_never_reaches_machine_output() {
    for json in [true, false] {
        let output = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .args(["--color", "always", "--version"])
            .args(json.then_some("--json"))
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout.contains(&0x1b), !json);
        if json {
            let _: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        }
    }
}

#[cfg(unix)]
#[test]
fn terminal_version_respects_color_opt_outs() {
    // Give only the child's stdout a terminal, with newline translation disabled.
    let pty = r#"
import os, subprocess, sys, tty
master, slave = os.openpty()
tty.setraw(slave)
subprocess.run(sys.argv[1:], stdout=slave, check=True)
os.close(slave)
sys.stdout.buffer.write(os.read(master, 4096))
"#;
    let plain = "bumpthis";
    let branded = "\x1b[1mbumpthis\x1b[38;2;52;211;153m!\x1b[0m";
    for (term, no_color, clicolor, flags, expected) in [
        ("xterm-256color", "", "1", &[][..], branded),
        ("xterm-256color", "0", "1", &[], plain),
        ("dumb", "", "1", &[], plain),
        ("xterm-256color", "", "0", &[], plain),
        ("xterm-256color", "", "1", &["--color", "never"], plain),
        ("dumb", "1", "0", &["--color=always"], branded),
    ] {
        let output = Command::new("python3")
            .args(["-c", pty, env!("CARGO_BIN_EXE_bumpthis")])
            .args(flags)
            .arg("-V")
            .env("TERM", term)
            .env("NO_COLOR", no_color)
            .env("CLICOLOR", clicolor)
            .env("COLORTERM", "truecolor")
            .output()
            .expect("python3 runs the CLI on a pseudo-terminal");

        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            output.stdout,
            format!("{expected} {}\n", env!("CARGO_PKG_VERSION")).as_bytes(),
            "TERM={term}, NO_COLOR={no_color}, CLICOLOR={clicolor}"
        );
    }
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

#[test]
fn shared_output_flags_use_a_single_document_and_keep_the_bare_default() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .args(args)
            .output()
            .unwrap()
    };
    let bare = run(&[]);
    assert!(bare.status.success() && bare.stdout.is_empty() && bare.stderr.is_empty());
    let json = run(&["--json"]);
    for flags in [
        &["--format", "json"][..],
        &["--json", "--output-schema=v1", "--no-input"],
    ] {
        let out = run(flags);
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        assert_eq!(json.stdout, out.stdout);
    }
    let invalid = run(&["--json", "--quiet", "--verbose"]);
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stderr.is_empty());
    let document: serde_json::Value = serde_json::from_slice(&invalid.stdout).unwrap();
    assert_eq!(document["error"]["code"], "cli.invalid_arguments");
}

#[test]
fn completion_emits_raw_script_and_registers_domain_commands_once() {
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let output = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .args(["completion", shell])
            .output()
            .unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(
            text.contains("BUMPTHIS_COMPLETE") && text.contains(shell),
            "{text}"
        );
    }
    let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .env("BUMPTHIS_COMPLETE", "fish")
        .args(["--", "bumpthis", ""])
        .output()
        .unwrap();
    let words = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success());
    for name in ["completion", "next", "impact", "mcp", "self-update"] {
        assert_eq!(
            words
                .lines()
                .filter(|l| l.split_whitespace().next() == Some(name))
                .count(),
            1,
            "{words}"
        );
    }
    assert!(!words.contains("__mcp"));
}

#[test]
fn legacy_json_help_preserves_the_original_flag_and_machine_format() {
    let output = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .args(["help", "next", "--json"])
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let help = value["data"]["help"].as_str().unwrap();
    assert!(help.contains("Print the result as one versioned JSON document"));
    assert!(!help.contains("--output-schema"));
    let current = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .args(["--format=json", "next", "--help"])
        .output()
        .unwrap();
    let current: serde_json::Value = serde_json::from_slice(&current.stdout).unwrap();
    assert!(
        current["data"]["help"]
            .as_str()
            .unwrap()
            .contains("--output-schema")
    );
}

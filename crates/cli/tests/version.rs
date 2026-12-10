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
    for (term, no_color, clicolor, expected) in [
        ("xterm-256color", "", "1", branded),
        ("xterm-256color", "0", "1", plain),
        ("dumb", "", "1", plain),
        ("xterm-256color", "", "0", plain),
    ] {
        let output = Command::new("python3")
            .args(["-c", pty, env!("CARGO_BIN_EXE_bumpthis"), "-V"])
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
